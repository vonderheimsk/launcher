#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod cover;
mod discover;
mod home;
mod tasks;
mod versions;

use gpui::{
    Bounds, Context, Entity, FocusHandle, FontWeight, Window, WindowBounds, WindowOptions, div,
    prelude::*, px, rgb, size,
};
use gpui_component::{
    Disableable, Root, Theme, ThemeMode,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use launcher_core::{
    Instance, Progress,
    config::Configuration,
    coordinator::{Client, Coordinator, Grants, Pending, ProjectContext, Projects},
    i18n,
    library::{Draft, Target},
    metadata,
    queue::{Limits, Priority, Stop},
    tasks::{TaskId, Work},
};
use launcher_platform::{LibraryStore, catalog::PublicCatalogs, versions::MojangVersions};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const BG: u32 = 0x0c0c0f;
const PANEL: u32 = 0x18181b;
const LINE: u32 = 0x2c2c31;
const MUTED: u32 = 0xa1a1aa;
const MINT: u32 = 0x53e4a0;
/// Test limits until P05 is measured.
const LIMITS: Limits = Limits {
    running: 4,
    waiting: 16,
    passes: 4,
};

struct NoProjectReader;

impl Projects for NoProjectReader {
    fn search_context(&self, _: i64) -> Option<ProjectContext> {
        None
    }
}

enum Saving {
    Edit(Pending<Instance>),
    Create(Pending<i64>),
}

enum LibraryState {
    Loading,
    Failed(String),
    Ready,
}

struct Form {
    config: Configuration,
    /// `None` creates an instance.
    target: Option<Target>,
    /// Identifies the creation request, so repeating it cannot create two.
    key: String,
    saving: bool,
    stale: bool,
    name: Entity<InputState>,
    player: Entity<InputState>,
}

struct Launcher {
    client: Client,
    focus: FocusHandle,
    tasks_focus: FocusHandle,
    tasks_open: bool,
    tasks_top: bool,
    versions: versions::Picker,
    discover: discover::Discover,
    search: Entity<InputState>,
    list_view: bool,
    root: PathBuf,
    library: LibraryState,
    forms: usize,
    items: Vec<Instance>,
    form: Option<Form>,
    message: String,
    job: Option<TaskId>,
    playing: Option<i64>,
    running: bool,
    error: bool,
}

impl Launcher {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::SEARCH_INSTANCES));
        cx.subscribe_in(&search, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let data = std::env::current_exe()
            .map(|p| p.with_file_name("data"))
            .map_err(|e| e.to_string());
        let executor = cx.background_executor().clone();
        let coordinator = Coordinator::new(
            PublicCatalogs::default(),
            MojangVersions {
                root: data.clone().unwrap_or_default(),
            },
            NoProjectReader,
            LibraryStore::new(data.clone()),
            LIMITS,
            Box::new(move |job| executor.spawn(async move { job() }).detach()),
        );
        let mut app = Self {
            client: coordinator.client("window", Grants::owner()),
            focus: cx.focus_handle(),
            tasks_focus: cx.focus_handle(),
            tasks_open: false,
            tasks_top: false,
            versions: versions::Picker::new(window, cx),
            discover: discover::Discover::new(window, cx),
            search,
            list_view: false,
            root: data.unwrap_or_default(),
            library: LibraryState::Loading,
            forms: 0,
            items: vec![],
            form: None,
            message: String::new(),
            job: None,
            playing: None,
            running: false,
            error: false,
        };
        app.focus.focus(window, cx);
        // Shortcuts need a focused element on screen.
        cx.on_focus_lost(window, |app, window, cx| {
            let focus = if app.tasks_open {
                &app.tasks_focus
            } else {
                &app.focus
            };
            focus.focus(window, cx);
            window.defer(cx, |window, _| window.refresh());
        })
        .detach();
        let mut changes = app.client.changes();
        cx.spawn(async move |this, cx| {
            loop {
                changes.next().await;
                let shown = this.update(cx, |app, cx| {
                    app.sync();
                    cx.notify()
                });
                if shown.is_err() {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
        })
        .detach();
        app.load_library(window, cx);
        app
    }

    fn fail(&mut self, reason: String) {
        self.error = true;
        self.message = reason;
    }

    fn edit(&mut self, item: Option<&Instance>, window: &mut Window, cx: &mut Context<Self>) {
        let player = item
            .or(self.items.first())
            .map(|i| i.player.clone())
            .unwrap_or_default();
        let name = item.map(|i| i.name.clone()).unwrap_or_else(|| {
            if self.items.is_empty() {
                metadata::instance_label()
            } else {
                String::new()
            }
        });
        self.forms += 1;
        self.form = Some(Form {
            key: format!("form-{}", self.forms),
            saving: false,
            stale: false,
            config: item
                .map(|i| i.config.clone())
                .unwrap_or_else(|| Configuration::reference(false)),
            target: item.map(Instance::target),
            name: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(i18n::NAME_EXAMPLE)
                    .default_value(name)
            }),
            player: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(i18n::NICKNAME)
                    .default_value(player)
            }),
        });
        self.message.clear();
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut().filter(|f| !f.saving && !f.stale) else {
            return;
        };
        let draft = Draft {
            name: form.name.read(cx).value().to_string(),
            player: form.player.read(cx).value().to_string(),
            config: form.config.clone(),
        };
        let request = match form.target {
            Some(target) => self.client.edit_instance(target, draft).map(Saving::Edit),
            None => self
                .client
                .create_instance(&form.key, draft)
                .map(Saving::Create),
        };
        cx.notify();
        let reply = match request {
            Ok(reply) => reply,
            Err(refusal) => return self.fail(refusal.message().into()),
        };
        form.saving = true;
        self.message.clear();
        cx.spawn_in(window, async move |this, cx| {
            let result = match reply {
                Saving::Edit(pending) => pending.reply.await.map(drop),
                Saving::Create(pending) => pending.reply.await.map(drop),
            };
            let _ = this.update_in(cx, |app, window, cx| {
                app.sync();
                match result {
                    Ok(()) => {
                        app.search
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        app.form = None;
                        app.message.clear();
                    }
                    Err(stop) => {
                        if let Some(form) = &mut app.form {
                            form.saving = false;
                            form.stale = stop == Stop::Stale;
                        }
                        app.fail(stop.message());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reload_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync();
        let id = self
            .form
            .as_ref()
            .and_then(|f| f.target)
            .map(|t| t.instance);
        match self.items.iter().find(|i| Some(i.id) == id).cloned() {
            Some(item) => self.edit(Some(&item), window, cx),
            None => self.fail(i18n::INSTANCE_MISSING.into()),
        }
        cx.notify();
    }

    fn select(&mut self, id: i64, cx: &mut Context<Self>) {
        cx.notify();
        let pending = match self.client.select_instance(id) {
            Ok(pending) => pending,
            Err(refusal) => return self.fail(refusal.message().into()),
        };
        cx.spawn(async move |this, cx| {
            let result = pending.reply.await;
            let _ = this.update(cx, |app, cx| {
                app.sync();
                if let Err(stop) = result {
                    app.fail(stop.message());
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_library(&mut self, window: &Window, cx: &mut Context<Self>) {
        cx.notify();
        let pending = match self.client.load_library() {
            Ok(pending) => pending,
            Err(refusal) => {
                self.library = LibraryState::Failed(refusal.message().into());
                return;
            }
        };
        self.library = LibraryState::Loading;
        cx.spawn_in(window, async move |this, cx| {
            let result = pending.reply.await;
            let _ = this.update_in(cx, |app, window, cx| {
                match result {
                    Ok(_) => {
                        app.library = LibraryState::Ready;
                        app.sync();
                        if app.items.is_empty() {
                            app.edit(None, window, cx);
                        }
                    }
                    Err(stop) => app.library = LibraryState::Failed(stop.message()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ready(&self) -> bool {
        matches!(self.library, LibraryState::Ready)
    }

    /// Shows changes made by any client.
    fn sync(&mut self) {
        if let Some(items) = self.client.library() {
            self.items = items;
        }
    }

    fn library_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let body = v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .px_6();
        match &self.library {
            LibraryState::Failed(reason) => body
                .child(heading(i18n::LIBRARY_FAILED))
                .child(div().text_color(rgb(0xff9f92)).child(reason.clone()))
                .child(
                    Button::new("library-retry")
                        .primary()
                        .label(i18n::RETRY)
                        .on_click(cx.listener(|app, _, window, cx| app.load_library(window, cx))),
                ),
            _ => body.child(muted(i18n::LOADING_LIBRARY)),
        }
    }

    fn start(&mut self, item: Instance, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let prepare = Work::Prepare {
            instance: item.id,
            name: item.name.clone(),
        };
        let game = Work::Game {
            instance: item.id,
            name: item.name.clone(),
        };
        let setup = match self.client.track(prepare, Some(cancel.clone())) {
            Ok(setup) => setup,
            Err(refusal) => {
                self.fail(refusal.message().into());
                cx.notify();
                return;
            }
        };
        let root = self.root.clone();
        self.job = Some(setup.id());
        self.playing = Some(item.id);
        let client = self.client.clone();
        self.message = i18n::PREPARING_FILES.into();
        self.error = false;
        cx.notify();
        let (tx, rx) = async_channel::unbounded();
        std::thread::spawn(move || {
            let send = |p| {
                let _ = tx.try_send(p);
            };
            tasks::track_play(&client, game, setup, &cancel, send, |report| {
                let pending = client
                    .resolve_instance(item.target())
                    .map_err(|refusal| refusal.message().to_string())?;
                let item = pending.reply.wait().map_err(Stop::message)?;
                launcher_platform::play(&root, &item, &cancel, report).map_err(|e| format!("{e:#}"))
            });
        });
        cx.spawn(async move |this, cx| {
            loop {
                let mut last = rx
                    .recv()
                    .await
                    .unwrap_or_else(|_| Progress::Failed(i18n::SETUP_INTERRUPTED.into()));
                while let Ok(p) = rx.try_recv() {
                    last = p;
                }
                let active = matches!(last, Progress::Preparing(..) | Progress::Running);
                if this
                    .update(cx, |app, cx| {
                        app.running = matches!(last, Progress::Running);
                        if !active {
                            app.job = None;
                            app.playing = None;
                        }
                        match last {
                            Progress::Preparing(label, n, total) => {
                                app.message = i18n::progress(label, n, total)
                            }
                            Progress::Running => app.message = i18n::GAME_RUNNING.into(),
                            Progress::Finished => app.message = i18n::GAME_CLOSED.into(),
                            Progress::Canceled => app.message = i18n::SETUP_CANCELED_RESUME.into(),
                            Progress::Failed(e) => app.fail(e),
                        }
                        cx.notify()
                    })
                    .is_err()
                    || !active
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
            }
        })
        .detach();
    }

    fn editor(&self, form: &Form, cx: &mut Context<Self>) -> impl IntoElement {
        let editing = form.target.is_some();
        let id = form.target.map_or(1, |t| t.instance);
        let first = self.items.is_empty();
        h_flex().flex_1().min_h_0().justify_center().child(
            h_flex()
                .w_full()
                .max_w(px(840.))
                .h(px(418.))
                .bg(rgb(PANEL))
                .border_1()
                .border_color(rgb(LINE))
                .rounded_xl()
                .overflow_hidden()
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .child(cover::landscape(id as usize - 1)),
                        )
                        .when(!editing && form.config.loader.is_none(), |el| {
                            el.child(
                                v_flex()
                                    .p_4()
                                    .gap_2()
                                    .child(muted(i18n::VANILLA_HINT))
                                    .child(
                                        Button::new("versions")
                                            .label(i18n::CHOOSE_VERSION)
                                            .disabled(form.saving)
                                            .on_click(
                                                cx.listener(|app, _, _, cx| app.open_versions(cx)),
                                            ),
                                    ),
                            )
                        })
                        .when(form.config.preset.is_some(), |el| {
                            el.child(
                                v_flex()
                                    .p_4()
                                    .gap_2()
                                    .child(i18n::PLAN)
                                    .child(muted(i18n::PACK_LOADER))
                                    .child(i18n::PACK_MOD)
                                    .child(muted(i18n::PACK_DEPENDENCY))
                                    .child(muted(i18n::PACK_ORIGIN)),
                            )
                        }),
                )
                .child(
                    v_flex()
                        .w(px(392.))
                        .p_8()
                        .gap_4()
                        .child(
                            v_flex()
                                .gap_1()
                                .child(heading(if editing {
                                    i18n::EDIT_INSTANCE
                                } else if first {
                                    i18n::FIRST_INSTANCE
                                } else {
                                    i18n::NEW_INSTANCE
                                }))
                                .child(muted(i18n::instance_heading(form.config.label()))),
                        )
                        .when(
                            !editing && form.config.minecraft == metadata::GAME_VERSION,
                            |el| {
                                el.child(
                                    Button::new("pack")
                                        .disabled(form.saving)
                                        .label(if form.config.preset.is_some() {
                                            i18n::SWITCH_VANILLA
                                        } else {
                                            i18n::USE_PACK
                                        })
                                        .on_click(cx.listener(|app, _, w, cx| {
                                            if let Some(form) = app.form.as_mut() {
                                                form.config = Configuration::reference(
                                                    form.config.preset.is_none(),
                                                );
                                                let name = form.name.read(cx).value();
                                                if name.is_empty()
                                                    || name == metadata::instance_label()
                                                    || name == i18n::PACK_DEFAULT_NAME
                                                {
                                                    let label = if form.config.preset.is_some() {
                                                        i18n::PACK_DEFAULT_NAME.to_string()
                                                    } else {
                                                        metadata::instance_label()
                                                    };
                                                    form.name.update(cx, |input, cx| {
                                                        input.set_value(label, w, cx)
                                                    });
                                                }
                                                cx.notify();
                                            }
                                        })),
                                )
                            },
                        )
                        .child(
                            v_flex()
                                .gap_1()
                                .child(i18n::INSTANCE_NAME)
                                .child(Input::new(&form.name).disabled(form.saving)),
                        )
                        .child(
                            v_flex()
                                .gap_1()
                                .child(i18n::LOCAL_PROFILE)
                                .child(Input::new(&form.player).disabled(form.saving))
                                .child(muted("3–16 characters (A–Z, a–z, 0–9, _)")),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .mt_2()
                                .when(!first, |row| {
                                    row.child(
                                        Button::new("cancel")
                                            .label(i18n::CANCEL)
                                            .disabled(form.saving)
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.form = None;
                                                app.message.clear();
                                                cx.notify();
                                            })),
                                    )
                                })
                                .when(form.stale, |row| {
                                    row.child(Button::new("reload").label(i18n::RELOAD).on_click(
                                        cx.listener(|app, _, w, cx| app.reload_form(w, cx)),
                                    ))
                                })
                                .child(
                                    Button::new("save")
                                        .primary()
                                        .flex_1()
                                        .disabled(form.saving || form.stale)
                                        .label(if form.saving {
                                            i18n::SAVING
                                        } else if editing {
                                            i18n::SAVE
                                        } else if form.config.preset.is_some() {
                                            i18n::CONFIRM_PACK
                                        } else {
                                            i18n::CREATE
                                        })
                                        .on_click(cx.listener(|app, _, w, cx| app.save(w, cx))),
                                ),
                        ),
                ),
        )
    }
}

fn muted(text: impl Into<String>) -> impl IntoElement {
    div()
        .text_size(px(13.))
        .text_color(rgb(MUTED))
        .child(text.into())
}
fn heading(text: &'static str) -> impl IntoElement {
    div()
        .text_size(px(23.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut screen = v_flex()
            .flex_1()
            .min_h_0()
            .relative()
            .when(self.discover.open, |el| el.child(self.catalog(window, cx)))
            .when(self.versions.open && !self.discover.open, |el| {
                el.child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .px_6()
                        .child(self.version_picker(cx)),
                )
            })
            .when_some(
                self.form
                    .as_ref()
                    .filter(|_| !self.discover.open && !self.versions.open),
                |el, form| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .px_6()
                            .child(self.editor(form, cx)),
                    )
                },
            )
            .when(
                !self.discover.open && self.form.is_none() && !self.items.is_empty(),
                |el| el.child(self.library(window, cx)),
            )
            .when(!self.discover.open && !self.ready(), |el| {
                el.child(self.library_status(cx))
            });
        if self.tasks_open {
            screen = screen.child(self.task_panel(cx));
        }
        v_flex()
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(0xf1f3f5))
            .text_size(px(14.))
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|app, _: &tasks::ToggleTasks, window, cx| app.toggle_tasks(window, cx)),
            )
            .on_action(cx.listener(|app, _: &tasks::CloseTasks, window, cx| {
                if app.tasks_open {
                    app.toggle_tasks(window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .child(self.header(cx))
            .child(screen)
            .when(!self.message.is_empty(), |el| {
                el.child(
                    h_flex()
                        .px_6()
                        .pb_2()
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .min_h(px(48.))
                        .gap_3()
                        .pt_2()
                        .child(
                            div()
                                .flex_1()
                                .text_color(rgb(if self.error { 0xff9f92 } else { MINT }))
                                .child(self.message.clone()),
                        )
                        .when(self.job.is_some() && !self.running, |el| {
                            el.child(
                                Button::new("stop")
                                    .label(i18n::CANCEL)
                                    .on_click(cx.listener(|app, _, _, _| {
                                        if let Some(task) = app.job {
                                            app.client.cancel(task);
                                        }
                                    })),
                            )
                        }),
                )
            })
            .when(!self.tasks_top, |el| el.child(self.task_bar(cx)))
    }
}

fn main() {
    gpui_platform::application().run(|cx| {
        gpui_component::init(cx);
        tasks::bind_keys(cx);
        gpui_component::set_locale(i18n::LOCALE);
        Theme::change(ThemeMode::Dark, None, cx);
        let theme = Theme::global_mut(cx);
        theme.button_primary = rgb(MINT).into();
        theme.button_primary_hover = rgb(0x99f3c8).into();
        theme.button_primary_active = rgb(0x59c79e).into();
        theme.button_primary_foreground = rgb(0x092a21).into();
        theme.ring = rgb(MINT).into();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1060.), px(700.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(660.), px(565.))),
                ..Default::default()
            },
            |window, cx| {
                window.set_window_title(&metadata::window_title());
                let view = cx.new(|cx| Launcher::new(window, cx));
                let guard = view.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    guard
                        .update(cx, |app, cx| {
                            if app.form.as_ref().is_some_and(|f| f.saving) {
                                app.message = i18n::SAVE_BEFORE_QUITTING.into();
                                cx.notify();
                                false
                            } else if app.job.is_some() {
                                app.message = if app.running {
                                    i18n::CLOSE_GAME
                                } else {
                                    i18n::CANCEL_BEFORE_QUITTING
                                }
                                .into();
                                cx.notify();
                                false
                            } else {
                                true
                            }
                        })
                        .unwrap_or(true)
                });
                cx.new(|cx| Root::new(view, window, cx))
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests;
