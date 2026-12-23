#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod actions;
mod closing;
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
    coordinator::{
        Client, ClientId, CloseAnswer, Coordinator, Field, Pending, ProjectContext, Projects,
        Refusal, WindowAction,
    },
    i18n,
    library::{Draft, Target},
    metadata,
    queue::{Limits, Priority, Stop},
    tasks::{Play, TaskId},
};
use launcher_platform::{
    LibraryStore, MinecraftGames,
    catalog::PublicCatalogs,
    signal::{Claim, claim},
    versions::MojangVersions,
};
use std::{path::PathBuf, time::Duration};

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
    play: 3,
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
    /// Why the last save failed, until a field changes.
    refused: Option<String>,
    /// `None` until someone uses the form that opens by itself.
    starter: Option<ClientId>,
    name: Entity<InputState>,
    player: Entity<InputState>,
}

fn coordinator(data: Result<PathBuf, String>, cx: &gpui::App) -> Coordinator {
    let executor = cx.background_executor().clone();
    Coordinator::new(
        PublicCatalogs::default(),
        MojangVersions {
            root: data.clone().unwrap_or_default(),
        },
        NoProjectReader,
        LibraryStore::new(data.clone()),
        MinecraftGames {
            root: data.unwrap_or_default(),
        },
        LIMITS,
        Box::new(move |job| executor.spawn(async move { job() }).detach()),
    )
}

struct Launcher {
    coordinator: Coordinator,
    client: Client,
    closing: Option<closing::Closing>,
    /// Someone opened the launcher again while this window was closing.
    wanted: bool,
    close_focus: FocusHandle,
    focus: FocusHandle,
    tasks_focus: FocusHandle,
    tasks_open: bool,
    tasks_top: bool,
    versions: versions::Picker,
    discover: discover::Discover,
    search: Entity<InputState>,
    list_view: bool,
    library: LibraryState,
    forms: usize,
    items: Vec<Instance>,
    form: Option<Form>,
    message: String,
    /// The last Play shown here.
    play: Option<Play>,
    job: Option<TaskId>,
    playing: Option<i64>,
    running: bool,
    /// Set while the preparation is pausing or paused.
    held: Option<&'static str>,
    error: bool,
    /// Opens a page in the browser.
    browse: fn(&str, &mut gpui::App),
}

impl Launcher {
    /// `seen` is the last Play an earlier window showed.
    fn new(
        coordinator: Coordinator,
        seen: Option<Play>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::SEARCH_INSTANCES));
        cx.subscribe_in(&search, window, |app, input, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                app.act(WindowAction::FilterLibrary(text), window, cx);
            }
        })
        .detach();
        let mut app = Self {
            client: coordinator.owner("window"),
            coordinator,
            closing: None,
            wanted: false,
            close_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            tasks_focus: cx.focus_handle(),
            tasks_open: false,
            tasks_top: false,
            versions: versions::Picker::new(window, cx),
            discover: discover::Discover::new(window, cx),
            search,
            list_view: false,
            library: LibraryState::Loading,
            forms: 0,
            items: vec![],
            form: None,
            message: String::new(),
            play: seen.filter(|play| !play.active()),
            job: None,
            playing: None,
            running: false,
            held: None,
            error: false,
            browse: |url, cx| cx.open_url(url),
        };
        app.focus.focus(window, cx);
        // Shortcuts need a focused element on screen.
        cx.on_focus_lost(window, |app, window, cx| {
            let focus = if app.closing.is_some() {
                &app.close_focus
            } else if app.tasks_open {
                &app.tasks_focus
            } else {
                &app.focus
            };
            focus.focus(window, cx);
            window.defer(cx, |window, _| window.refresh());
        })
        .detach();
        let mut changes = app.client.changes();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                changes.next().await;
                let shown = this.update_in(cx, |app, window, cx| {
                    app.sync();
                    // Another client loaded it.
                    if matches!(app.library, LibraryState::Failed(_))
                        && app.client.library().is_some()
                    {
                        app.library_loaded(window, cx);
                    }
                    app.update_question(window, cx);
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
        if app.client.library().is_some() {
            app.library_loaded(window, cx);
        } else {
            let client = app.client.clone();
            let _ = app.load_library(&client, window, cx);
        }
        app
    }

    fn fail(&mut self, reason: String) {
        self.error = true;
        self.message = reason;
    }

    fn edit(
        &mut self,
        item: Option<&Instance>,
        starter: Option<ClientId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let mut field = |hint: &'static str, value: String| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hint)
                    .default_value(value)
            });
            cx.subscribe(&input, |app, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    app.touch_form();
                    app.forget_refusal();
                    cx.notify();
                }
            })
            .detach();
            input
        };
        self.form = Some(Form {
            key: format!("form-{}", self.forms),
            saving: false,
            stale: false,
            refused: None,
            starter,
            config: item
                .map(|i| i.config.clone())
                .unwrap_or_else(|| Configuration::reference(false)),
            target: item.map(Instance::target),
            name: field(i18n::NAME_EXAMPLE, name),
            player: field(i18n::NICKNAME, player),
        });
        self.message.clear();
        cx.notify();
    }

    /// The form that opens by itself belongs to the user from the first change.
    fn touch_form(&mut self) {
        if let Some(form) = &mut self.form {
            form.starter.get_or_insert(self.client.id());
        }
    }

    fn forget_refusal(&mut self) {
        let form = self.form.as_mut().filter(|form| !form.stale);
        let refused = form.and_then(|form| form.refused.take());
        if refused.is_some_and(|reason| reason == self.message) {
            self.error = false;
            self.message.clear();
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.touch_form();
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
                            form.refused = Some(stop.clone().message());
                        }
                        app.fail(stop.message());
                        if app.closing.is_some() {
                            app.stay(window, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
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

    fn load_library(
        &mut self,
        by: &Client,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Refusal> {
        cx.notify();
        let pending = match by.load_library() {
            Ok(pending) => pending,
            Err(refusal) => {
                self.library = LibraryState::Failed(refusal.message().into());
                return Err(refusal);
            }
        };
        self.library = LibraryState::Loading;
        cx.spawn_in(window, async move |this, cx| {
            let result = pending.reply.await;
            let _ = this.update_in(cx, |app, window, cx| {
                match result {
                    Ok(_) => app.library_loaded(window, cx),
                    Err(stop) => app.library = LibraryState::Failed(stop.message()),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    fn library_loaded(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library = LibraryState::Ready;
        self.sync();
        if self.items.is_empty() {
            self.edit(None, None, window, cx);
        }
    }

    fn ready(&self) -> bool {
        matches!(self.library, LibraryState::Ready)
    }

    /// Shows changes made by any client.
    fn sync(&mut self) {
        if let Some(items) = self.client.library() {
            self.items = items;
        }
        let play = self.client.last_play();
        let active = play.as_ref().filter(|play| play.active());
        self.job = active.map(|play| play.task);
        self.playing = active.map(|play| play.instance);
        self.running = active.is_some_and(|play| play.progress == Progress::Running);
        self.held = self.job.and_then(|job| {
            let tasks = self.client.tasks();
            tasks::held(&tasks.iter().find(|task| task.id == job)?.state)
        });
        if play == self.play {
            return;
        }
        self.play = play;
        self.error = false;
        match self.play.as_ref().map(|play| play.progress.clone()) {
            Some(Progress::Preparing(label, n, total)) => {
                self.message = i18n::progress(label, n, total)
            }
            Some(Progress::Running) => self.message = i18n::GAME_RUNNING.into(),
            Some(Progress::Finished) => self.message = i18n::GAME_CLOSED.into(),
            Some(Progress::Canceled) => self.message = i18n::SETUP_CANCELED_RESUME.into(),
            Some(Progress::Failed(reason)) => {
                self.fail(reason);
                // The reason needs a window, unless the user canceled the work.
                if self.closing != Some(closing::Closing::Leaving { cancel: true }) {
                    self.closing = None;
                }
            }
            None => {}
        }
    }

    fn notice(&self) -> String {
        match (self.held, self.play.as_ref().map(|play| &play.progress)) {
            (Some(held), Some(Progress::Preparing(label, n, total))) if !self.error => {
                i18n::held(held, &i18n::progress(label, *n, *total))
            }
            _ => self.message.clone(),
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
                        .on_click(cx.listener(|app, _, window, cx| {
                            let client = app.client.clone();
                            let _ = app.load_library(&client, window, cx);
                        })),
                ),
            _ => body.child(muted(i18n::LOADING_LIBRARY)),
        }
    }

    fn start(
        &mut self,
        by: &Client,
        item: &Instance,
        cx: &mut Context<Self>,
    ) -> Result<(), Refusal> {
        if self.job.is_some() {
            return Err(Refusal::Unavailable);
        }
        cx.notify();
        let started = by.play(item.target(), |_| {});
        match &started {
            Ok(_) => self.sync(),
            Err(refusal) => self.fail(refusal.message().into()),
        }
        started.map(drop)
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
                                            .on_click(cx.listener(|app, _, w, cx| {
                                                app.act(WindowAction::OpenVersions, w, cx)
                                            })),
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
                                            let form = app.form.as_ref();
                                            let pack =
                                                form.is_some_and(|f| f.config.preset.is_none());
                                            app.act(
                                                WindowAction::SetDraft(Field::Pack(pack)),
                                                w,
                                                cx,
                                            )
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
                                            .on_click(cx.listener(|app, _, w, cx| {
                                                app.act(WindowAction::DiscardDraft, w, cx)
                                            })),
                                    )
                                })
                                .when(form.stale, |row| {
                                    row.child(Button::new("reload").label(i18n::RELOAD).on_click(
                                        cx.listener(|app, _, w, cx| {
                                            app.act(WindowAction::ReloadDraft, w, cx)
                                        }),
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
        let notice = self.notice();
        v_flex()
            .size_full()
            .relative()
            .bg(rgb(BG))
            .text_color(rgb(0xf1f3f5))
            .text_size(px(14.))
            .track_focus(&self.focus)
            .on_action(cx.listener(|app, _: &tasks::ToggleTasks, window, cx| {
                app.act(WindowAction::ShowTasks(!app.tasks_open), window, cx)
            }))
            .on_action(cx.listener(|app, _: &tasks::CloseTasks, window, cx| {
                if app.closing == Some(closing::Closing::Asking) {
                    app.act(WindowAction::AnswerClose(CloseAnswer::Back), window, cx);
                } else if app.tasks_open {
                    app.act(WindowAction::ShowTasks(false), window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .child(self.header(cx))
            .child(screen)
            .when(!notice.is_empty(), |el| {
                el.child(
                    h_flex()
                        .flex_shrink_0()
                        .px_6()
                        .pb_2()
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .min_h(px(48.))
                        .gap_3()
                        .pt_2()
                        .child(
                            div()
                                .id("notice")
                                .flex_1()
                                .min_w_0()
                                .max_h(px(120.))
                                .overflow_y_scroll()
                                .text_color(rgb(if self.error { 0xff9f92 } else { MINT }))
                                .child(notice),
                        )
                        .when_some(self.job.filter(|_| !self.running), |el, job| {
                            el.child(self.pause_button("pause", job, self.held.is_some(), cx))
                        })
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
            .children(self.closing.and_then(|c| self.close_dialog(c, cx)))
    }
}

fn main() {
    let data = std::env::current_exe()
        .map(|p| p.with_file_name("data"))
        .map_err(|e| e.to_string());
    let signal = match data
        .as_ref()
        .map(|data| claim(data, Duration::from_secs(5)))
    {
        Ok(Claim::Shown) => return,
        Ok(Claim::First(signal)) => Some(signal),
        _ => None,
    };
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
        closing::run(coordinator(data, cx), signal, cx);
    });
}

#[cfg(test)]
mod tests;
