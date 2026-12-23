#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod accounts;
mod actions;
mod closing;
mod cover;
mod discover;
mod home;
mod instance;
mod java;
mod settings;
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
        Client, ClientId, CloseAnswer, Coordinator, Done, Field, LeaveAnswer, Pending, Permission,
        ProjectContext, Projects, Refusal, View, WindowAction,
    },
    i18n,
    java::Mismatch,
    library::Draft,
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
    /// The instance on its screen, as last read. `None` creates one.
    item: Option<Instance>,
    /// Identifies the creation request, so repeating it cannot create two.
    key: String,
    saving: bool,
    stale: bool,
    /// Why the last save failed, until a field changes.
    refused: Option<String>,
    /// `None` until someone uses the form that opens by itself.
    starter: Option<ClientId>,
    name: Entity<InputState>,
    /// `None` follows the default.
    account: Option<i64>,
    /// Without own values, each group follows the default.
    own_memory: bool,
    own_options: bool,
    jvm: settings::Fields,
    java: java::Fields,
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
    accounts: accounts::Screen,
    settings: settings::Screen,
    search: Entity<InputState>,
    list_view: bool,
    library: LibraryState,
    forms: usize,
    items: Vec<Instance>,
    form: Option<Form>,
    leaving: Option<instance::Leaving>,
    message: String,
    /// The last Play shown here.
    play: Option<Play>,
    job: Option<TaskId>,
    playing: Option<i64>,
    /// The last Play that started here, and who asked for it.
    started: Option<(TaskId, Client)>,
    java_question: Option<java::Question>,
    java_list: java::List,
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
            accounts: accounts::Screen::new(window, cx),
            settings: settings::Screen::new(window, cx),
            search,
            list_view: false,
            library: LibraryState::Loading,
            forms: 0,
            items: vec![],
            form: None,
            leaving: None,
            message: String::new(),
            play: seen.filter(|play| !play.active()),
            job: None,
            playing: None,
            started: None,
            java_question: None,
            java_list: Default::default(),
            running: false,
            held: None,
            error: false,
            browse: |url, cx| cx.open_url(url),
        };
        app.focus.focus(window, cx);
        // Shortcuts need a focused element on screen.
        cx.on_focus_lost(window, |app, window, cx| {
            let asking = app.asks_to_leave() || app.accounts.asking() || app.asks_java();
            let focus = if app.closing.is_some() || asking {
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
                    app.refresh_screen(window, cx);
                    app.update_question(window, cx);
                    app.focus_question(window, cx);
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
        let name = item.map(|i| i.name.clone()).unwrap_or_else(|| {
            if self.items.is_empty() {
                metadata::instance_label()
            } else {
                String::new()
            }
        });
        self.forms += 1;
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::NAME_EXAMPLE)
                .default_value(name)
        });
        cx.subscribe(&input, |app, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                app.touch_form(cx);
                app.forget_refusal();
                cx.notify();
            }
        })
        .detach();
        let jvm = settings::Fields::new(window, cx, |app, cx| {
            app.touch_form(cx);
            app.forget_refusal();
        });
        self.form = Some(Form {
            key: format!("form-{}", self.forms),
            saving: false,
            stale: false,
            refused: None,
            starter,
            config: item
                .map(|i| i.config.clone())
                .unwrap_or_else(|| Configuration::reference(false)),
            item: item.cloned(),
            name: input,
            account: item.and_then(|item| item.account),
            own_memory: false,
            own_options: false,
            jvm,
            java: java::Fields::new(window, cx),
        });
        if let Some(item) = item {
            self.fill_jvm(item, window, cx);
            self.fill_java(item, window, cx);
        }
        self.clear_message();
        cx.notify();
    }

    /// The form that opens by itself and the instance screen belong to the user from the
    /// first change.
    fn touch_form(&mut self, cx: &gpui::App) {
        if let Some(form) = &mut self.form {
            form.release(cx);
            if form.item.is_none() || form.changed(cx) {
                form.starter.get_or_insert(self.client.id());
            }
        }
    }

    /// The message of an active Play stays.
    fn clear_message(&mut self) {
        if self.job.is_none() {
            self.message.clear();
        }
    }

    /// The instance screen shows the reason in place, because a Play may be using the message.
    fn refuse(&mut self, reason: String) {
        match &mut self.form {
            Some(form) if form.item.is_some() => form.refused = Some(reason),
            Some(form) => {
                form.refused = Some(reason.clone());
                self.fail(reason);
            }
            None => self.fail(reason),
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
        let client = self.client.clone();
        match self.submit(&client, window, cx) {
            // The button was already off.
            Ok(()) | Err(Refusal::Unavailable) => {}
            Err(refusal) => self.refuse(refusal.message().into()),
        }
    }

    fn submit(&mut self, by: &Client, window: &mut Window, cx: &mut Context<Self>) -> Done {
        if by.owner() {
            self.touch_form(cx);
        }
        let first = self.no_account();
        let form = self.form.as_mut().filter(|f| !f.saving && !f.stale);
        let form = form.ok_or(Refusal::Unavailable)?;
        let config = match form.read_config(cx) {
            Ok(config) => config,
            Err(_) if !by.has(Permission::Edit) => return Err(Refusal::Denied),
            Err(reason) => {
                self.leaving = None;
                self.refuse(reason.into());
                return Ok(());
            }
        };
        let draft = Draft {
            name: form.name.read(cx).value().to_string(),
            account: form.account,
            config,
        };
        let reply = match &form.item {
            Some(_) if !form.changed(cx) => return Err(Refusal::Unavailable),
            None if first => return Err(Refusal::Unavailable),
            Some(item) => Saving::Edit(by.edit_instance(item.target(), draft)?),
            None => Saving::Create(by.create_instance(&form.key, draft)?),
        };
        cx.notify();
        form.saving = true;
        form.refused = None;
        self.clear_message();
        cx.spawn_in(window, async move |this, cx| {
            let result = match reply {
                Saving::Edit(pending) => pending.reply.await.map(Some),
                Saving::Create(pending) => pending.reply.await.map(|_| None),
            };
            let _ = this.update_in(cx, |app, window, cx| {
                app.sync();
                match result {
                    Ok(Some(item)) => app.saved(item, window, cx),
                    Ok(None) => {
                        app.search
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        app.form = None;
                        app.clear_message();
                    }
                    Err(stop) => {
                        if let Some(form) = &mut app.form {
                            form.saving = false;
                            form.stale = stop == Stop::Stale;
                        }
                        app.leaving = None;
                        app.refuse(stop.message());
                        if app.closing.is_some() {
                            app.stay(window, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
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
        if let Some(accounts) = self.client.accounts() {
            self.accounts.list = Some(accounts);
        }
        if let Some(settings) = self.client.settings() {
            self.settings.current = Some(settings);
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
            Some(stop @ (Progress::AskJava(_) | Progress::Failed(_))) => {
                match (stop, self.play.clone()) {
                    (Progress::AskJava(mismatch), Some(play)) => self.ask_java(&play, mismatch),
                    (Progress::Failed(reason), _) => self.fail(reason),
                    _ => {}
                }
                // The reason needs a window, unless the user canceled the work.
                if self.closing != Some(closing::Closing::Leaving { cancel: true }) {
                    self.closing = None;
                }
            }
            None => {}
        }
        if self.job.is_none() {
            self.started = None;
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
        self.start_with(by, item, None, cx)
    }

    fn start_with(
        &mut self,
        by: &Client,
        item: &Instance,
        accepted: Option<Mismatch>,
        cx: &mut Context<Self>,
    ) -> Result<(), Refusal> {
        if self.job.is_some() || self.asks_java() || self.unsaved(item.id, cx) {
            return Err(Refusal::Unavailable);
        }
        cx.notify();
        let started = match accepted {
            Some(accepted) => by.play_anyway(item.target(), accepted, |_| {}),
            None => by.play(item.target(), |_| {}),
        };
        match &started {
            Ok(task) => {
                self.started = Some((*task, by.clone()));
                self.sync();
            }
            Err(refusal) => self.fail(refusal.message().into()),
        }
        started.map(drop)
    }

    fn editor(&self, form: &Form, cx: &mut Context<Self>) -> impl IntoElement {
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
                        .child(div().flex_1().overflow_hidden().child(cover::landscape(0)))
                        .when(form.config.loader.is_none(), |el| {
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
                                .child(heading(if first {
                                    i18n::FIRST_INSTANCE
                                } else {
                                    i18n::NEW_INSTANCE
                                }))
                                .child(muted(i18n::instance_heading(form.config.label()))),
                        )
                        .when(form.config.minecraft == metadata::GAME_VERSION, |el| {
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
                                        let pack = form.is_some_and(|f| f.config.preset.is_none());
                                        app.act(WindowAction::SetDraft(Field::Pack(pack)), w, cx)
                                    })),
                            )
                        })
                        .child(instance::name_field(form, form.saving))
                        .child(self.account_field(form, form.saving, cx))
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
                                .child(
                                    Button::new("save")
                                        .primary()
                                        .flex_1()
                                        .disabled(form.saving || self.no_account())
                                        .label(if form.saving {
                                            i18n::SAVING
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
            .when(self.accounts.open, |el| el.child(self.accounts_screen(cx)))
            .when(self.settings.open, |el| el.child(self.settings_screen(cx)))
            .when(self.versions.open && self.at_home(), |el| {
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
                    .filter(|_| self.at_home() && !self.versions.open),
                |el, form| {
                    el.child(div().flex().flex_col().flex_1().min_h_0().px_6().map(|el| {
                        match &form.item {
                            Some(item) => el.child(self.instance_screen(form, item, cx)),
                            None => el.child(self.editor(form, cx)),
                        }
                    }))
                },
            )
            .when(
                self.at_home() && self.form.is_none() && !self.items.is_empty(),
                |el| el.child(self.library(window, cx)),
            )
            .when(self.at_home() && !self.ready(), |el| {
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
                } else if app.asks_to_leave() {
                    app.act(WindowAction::AnswerLeave(LeaveAnswer::Back), window, cx);
                } else if app.accounts.asking() {
                    app.act(WindowAction::AnswerAccount(false), window, cx);
                } else if app.asks_java() {
                    app.act(WindowAction::AnswerJava(false), window, cx);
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
            .children(self.account_dialog(cx))
            .children(self.java_dialog(cx))
            .children(self.closing.and_then(|c| self.close_dialog(c, cx)))
            .children(self.leave_dialog(cx))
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
