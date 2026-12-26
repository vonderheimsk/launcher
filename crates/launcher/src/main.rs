#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod accounts;
mod actions;
mod bar;
mod closing;
mod deleting;
mod discover;
mod games;
mod home;
mod instance;
mod islands;
mod java;
mod library;
mod loader;
mod look;
mod monitor;
mod settings;
mod side;
mod tasks;
mod versions;

use gpui::{
    Bounds, Context, Entity, FocusHandle, FontWeight, ScrollHandle, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, rgb, size,
};
use gpui_component::{
    Disableable, Root,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use launcher_core::{
    Instance, Progress,
    config::Configuration,
    coordinator::{
        Client, ClientId, CloseAnswer, Coordinator, Done, Field, JavaAnswer, LeaveAnswer, Pending,
        Permission, ProjectContext, Projects, Refusal, View, WindowAction,
    },
    i18n,
    java::Mismatch,
    library::{Draft, Layout, Lost},
    metadata,
    places::Place,
    queue::{Limits, Priority, Stop},
    tasks::{Play, TaskId},
};
use launcher_platform::{
    LibraryStore, MinecraftGames,
    catalog::PublicCatalogs,
    signal::{Claim, claim},
    versions::MojangVersions,
};
use look::*;
use std::{collections::VecDeque, path::PathBuf, time::Duration};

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
    /// Why, and the reason in words.
    Failed(Lost, String),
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
    /// The name after a pause in the typing. The island of a new instance follows it.
    settled: String,
    settling: Option<gpui::Task<()>>,
    /// `None` follows the default.
    account: Option<i64>,
    /// The island of an instance. `None` when this build does not know it.
    place: Option<Place>,
    /// Why its folder did not open.
    folder: Option<String>,
    scroll: ScrollHandle,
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
    monitor: monitor::Monitor,
    versions: versions::Picker,
    discover: discover::Discover,
    accounts: accounts::Screen,
    settings: settings::Screen,
    search: Entity<InputState>,
    list_view: bool,
    library: LibraryState,
    shelf: library::Shelf,
    forms: usize,
    items: Vec<Instance>,
    form: Option<Form>,
    leaving: Option<instance::Leaving>,
    deleting: Option<deleting::Question>,
    /// Why the last action was refused, when no control is beside it.
    refusal: Option<String>,
    /// The latest Play of each instance, as last shown here.
    plays: Vec<Play>,
    /// The active ones that started here, and who asked for each.
    started: Vec<(TaskId, Client)>,
    questions: VecDeque<games::Question>,
    java_list: java::List,
    /// Shown for a moment, with a number that tells it from the next one.
    notice: Option<(usize, String)>,
    notices: usize,
    loader: Entity<loader::Loader>,
    small_loader: Entity<loader::Loader>,
    islands: Entity<islands::Islands>,
    page: instance::Page,
    /// Opens a page in the browser.
    browse: fn(&str, &mut gpui::App),
}

impl Launcher {
    /// `seen` are the Plays that an earlier window showed.
    fn new(
        coordinator: Coordinator,
        mut seen: Vec<Play>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::FIND_INSTANCE));
        cx.subscribe_in(
            &search,
            window,
            |app, input, event, window, cx| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    app.act(WindowAction::FilterLibrary(text), window, cx);
                }
                InputEvent::PressEnter { .. } => app.open_found(window, cx),
                _ => {}
            },
        )
        .detach();
        seen.retain(|play| !play.active());
        let mut app = Self {
            client: coordinator.owner("window"),
            coordinator,
            closing: None,
            wanted: false,
            close_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            monitor: monitor::Monitor::new(cx),
            versions: versions::Picker::new(window, cx),
            discover: discover::Discover::new(window, cx),
            accounts: accounts::Screen::new(window, cx),
            settings: settings::Screen::new(window, cx),
            search,
            list_view: false,
            library: LibraryState::Loading,
            shelf: library::Shelf::new(cx),
            forms: 0,
            items: vec![],
            form: None,
            leaving: None,
            deleting: None,
            refusal: None,
            plays: seen,
            started: vec![],
            questions: VecDeque::new(),
            java_list: Default::default(),
            notice: None,
            notices: 0,
            loader: cx.new(|cx| loader::Loader::new(window, cx)),
            small_loader: cx.new(|cx| loader::Loader::sized(16, 1., window, cx)),
            islands: cx.new(|_| islands::Islands::new(window)),
            page: instance::Page::Other,
            browse: |url, cx| cx.open_url(url),
        };
        app.focus.focus(window, cx);
        cx.subscribe(&app.loader, |_, _, _: &loader::Read, cx| cx.notify())
            .detach();
        app.read_art(cx);
        cx.observe_window_visibility(window, |_, _, _, cx| cx.notify())
            .detach();
        // Shortcuts need a focused element on screen.
        cx.on_focus_lost(window, |app, window, cx| {
            let asking = app.asks_to_leave()
                || app.accounts.asking()
                || app.asks()
                || app.deleting.is_some();
            let focus = if app.closing.is_some() || asking {
                &app.close_focus
            } else if app.monitor.open {
                &app.monitor.focus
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
                    if matches!(app.library, LibraryState::Failed(..))
                        && app.client.library().is_some()
                    {
                        app.library_loaded();
                    }
                    app.refresh_screen(window, cx);
                    app.update_question(window, cx);
                    app.update_deletion(window, cx);
                    app.focus_question(window, cx);
                    app.read_art(cx);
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
        // The time since the last play is part of the library and of the instance screen.
        cx.spawn(async move |this, cx| {
            loop {
                let wait = Duration::from_secs(60);
                cx.background_executor().timer(wait).await;
                let shown = this.update(cx, |app, cx| {
                    let form = app.form.as_ref();
                    if form.is_none_or(|form| form.item.is_some()) && !app.discover.open {
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    break;
                }
            }
        })
        .detach();
        if app.client.library().is_some() {
            app.library_loaded();
            // Something failed while there was no window.
            app.monitor.open = std::mem::take(&mut app.monitor.missed);
        } else {
            let client = app.client.clone();
            let _ = app.load_library(&client, window, cx);
        }
        app
    }

    /// A download may have brought the first client, and with it the textures.
    /// The islands get their color when the download ends, and not in the middle.
    fn read_art(&mut self, cx: &mut Context<Self>) {
        if self.monitor.preparing() {
            return;
        }
        self.islands.update(cx, |islands, cx| islands.read(cx));
        for loader in [&self.loader, &self.small_loader] {
            loader.update(cx, |loader, cx| loader.read(cx));
        }
    }

    fn style(&self, id: i64) -> islands::Style {
        let item = self.items.iter().find(|item| item.id == id);
        islands::Style {
            place: item.and_then(|item| item.place),
            on: item.is_some_and(|item| item.config.playable()),
            built: self.built(id),
            live: self.arriving(id),
        }
    }

    /// Confirms what was done. Errors stay beside their control instead.
    fn confirm(&mut self, text: String, cx: &mut Context<Self>) {
        self.notices += 1;
        let id = self.notices;
        self.notice = Some((id, text));
        cx.spawn(async move |this, cx| {
            let time = Duration::from_millis(2600);
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |app, cx| {
                app.notice.take_if(|(shown, _)| *shown == id);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn notice_panel(&self) -> Option<impl IntoElement> {
        let (id, text) = self.notice.as_ref()?;
        let text = floating(div().px_4().py_2()).child(text.clone());
        let text = h_flex().w_full().justify_center().child(text);
        let top = div().absolute().top(px(70.)).left_0().right_0();
        Some(top.child(enter(("notice", *id), 280, -8., text)))
    }

    fn refusal_panel(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let text = self.refusal.clone()?;
        let close = tool("notice-close", "\u{e711}", i18n::DISMISS.into(), window, cx)
            .on_click(cx.listener(|app, _, w, cx| app.act(WindowAction::CloseNotice, w, cx)));
        let panel = floating(h_flex())
            .id("refusal")
            .role(gpui::Role::Alert)
            .occlude()
            .max_w(px(560.))
            .pl_4()
            .pr_1()
            .py_1()
            .gap_2()
            .border_color(gpui::Hsla::from(rgb(ERROR)).opacity(0.45))
            .text_color(rgb(ERROR))
            .child(div().min_w_0().py_1().child(text))
            .child(tip("notice-tip", i18n::DISMISS.into(), close));
        let row = h_flex().w_full().px_4().justify_center().child(panel);
        let top = div().absolute().top(px(70.)).left_0().right_0();
        Some(top.child(enter("refusal-enter", 280, -8., row)))
    }

    fn fail(&mut self, reason: String) {
        self.refusal = Some(reason);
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
                .default_value(name.clone())
        });
        cx.subscribe(&input, |app, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                app.touch_form(cx);
                app.forget_refusal();
                app.settle_name(cx);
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
            settled: name,
            settling: None,
            account: item.and_then(|item| item.account),
            place: item.and_then(|item| item.place),
            folder: None,
            scroll: ScrollHandle::new(),
            own_memory: false,
            own_options: false,
            jvm,
            java: java::Fields::new(window, cx),
        });
        if let Some(item) = item {
            self.fill_jvm(item, window, cx);
            self.fill_java(item, window, cx);
        }
        cx.notify();
    }

    fn settle_name(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &mut self.form else {
            return;
        };
        form.settling = Some(cx.spawn(async move |this, cx| {
            let pause = Duration::from_millis(300);
            cx.background_executor().timer(pause).await;
            let _ = this.update(cx, |app, cx| {
                if let Some(form) = &mut app.form {
                    form.settled = form.name.read(cx).value().to_string();
                    cx.notify();
                }
            });
        }));
    }

    /// The island that the name will receive.
    fn form_island(
        &self,
        form: &Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let used = self.items.iter().filter_map(|item| item.place);
        let style = islands::Style {
            place: Some(Place::pick(&form.settled, used)),
            on: form.config.playable(),
            built: 0,
            live: false,
        };
        let (area, gauge) = measured("form-island".into(), window, cx);
        let island = area.map(|area| {
            let island = self.islands.update(cx, |islands, cx| {
                islands.show(islands::Spot::Form, style, area, 0., window, cx)
            });
            let loader = self.loader.read(cx);
            let block = || loader.block(style, 48., window, cx).into_any_element();
            island.unwrap_or_else(block)
        });
        h_flex()
            .flex_1()
            .min_h_0()
            .relative()
            .justify_center()
            .overflow_hidden()
            .child(gauge)
            .children(island)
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

    /// A form shows the reason in place.
    fn refuse(&mut self, reason: String) {
        match &mut self.form {
            Some(form) => form.refused = Some(reason),
            None => self.fail(reason),
        }
    }

    fn forget_refusal(&mut self) {
        let form = self.form.as_mut().filter(|form| !form.stale);
        if let Some(form) = form {
            form.refused = None;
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
            place: form.place.filter(|_| form.item.is_some()),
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
                self.library = LibraryState::Failed(Lost::Other, refusal.message().into());
                return Err(refusal);
            }
        };
        self.library = LibraryState::Loading;
        self.shelf.since = std::time::Instant::now();
        cx.spawn_in(window, async move |this, cx| {
            let result = pending.reply.await;
            let _ = this.update_in(cx, |app, window, cx| {
                match result {
                    Ok(_) => app.library_loaded(),
                    Err(stop) => {
                        let why = match stop {
                            Stop::Library(why, _) => why,
                            _ => Lost::Other,
                        };
                        app.library = LibraryState::Failed(why, stop.message());
                        if app.at_home() {
                            app.shelf.reload.focus(window, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    fn library_loaded(&mut self) {
        self.library = LibraryState::Ready;
        self.list_view = self.client.layout() == Some(Layout::List);
        self.sync();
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
        self.monitor.update(self.client.tasks());
        self.sync_plays();
        self.settle_front();
    }

    fn editor(
        &self,
        form: &Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let first = self.items.is_empty();
        h_flex().flex_1().min_h_0().justify_center().child(
            h_flex()
                .w_full()
                .max_w(px(840.))
                .h(px(if form.refused.is_some() { 474. } else { 418. }))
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
                        .child(self.form_island(form, window, cx))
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
                        .child(self.account_field(form, form.saving, window, cx))
                        .children(form.refused.clone().map(|reason| small(reason, ERROR)))
                        .child(
                            h_flex()
                                .gap_2()
                                .mt_2()
                                .child(
                                    Button::new("cancel")
                                        .label(i18n::CANCEL)
                                        .disabled(form.saving)
                                        .on_click(cx.listener(|app, _, w, cx| {
                                            app.act(WindowAction::DiscardDraft, w, cx)
                                        })),
                                )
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

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_work();
        self.follow_search(window, cx);
        self.follow_page(cx);
        let creating = self.form.as_ref().is_some_and(|form| form.item.is_none());
        self.islands.update(cx, |islands, cx| {
            islands.settle(cx);
            let stays = |spot| match spot {
                islands::Spot::Form => creating,
                islands::Spot::Card(id) => self.item(id).is_some(),
                islands::Spot::Screen(id) => self.open_instance() == Some(id),
                islands::Spot::Top(None) => self.items.is_empty(),
                islands::Spot::Top(id) => self.shelf.shows(id),
            };
            islands.keep(stays, cx);
        });
        let screen = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .when(self.discover.open, |el| el.child(self.catalog(window, cx)))
            .when(self.accounts.open, |el| {
                el.child(self.accounts_screen(window, cx))
            })
            .when(self.settings.open, |el| {
                el.child(self.settings_screen(window, cx))
            })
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
                |el, form| match &form.item {
                    Some(item) => el.child(self.instance_screen(form, item, window, cx)),
                    None => {
                        let page = div().flex().flex_col().flex_1().min_h_0().px_6();
                        el.child(page.child(self.editor(form, window, cx)))
                    }
                },
            )
            .when(
                self.at_home() && self.form.is_none() && self.ready(),
                |el| match self.items.is_empty() {
                    true => el.child(self.welcome(window, cx)),
                    false => el.child(self.library_screen(window, cx)),
                },
            )
            .when(self.at_home() && !self.ready(), |el| {
                el.child(self.library_status(window, cx))
            });
        let side = self.side_bar(window, cx);
        let flying = self
            .islands
            .update(cx, |islands, cx| islands.flying(window, cx));
        let tasks = self.monitor.open.then(|| {
            let panel = self.task_panel(window, cx);
            let place = div().absolute().top(px(52.)).right(px(20.));
            place.child(enter("tasks-enter", 280, -8., panel))
        });
        let shown = v_flex()
            .size_full()
            .relative()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .text_size(px(14.))
            .track_focus(&self.focus)
            .on_action(cx.listener(|app, _: &tasks::ToggleTasks, window, cx| {
                app.act(WindowAction::ShowTasks(!app.monitor.open), window, cx)
            }))
            .on_action(cx.listener(|app, _: &tasks::CloseTasks, window, cx| {
                let menu = |context: &gpui::KeyContext| context.contains("PopupMenu");
                if window.context_stack().iter().any(menu) {
                    // The menu closes itself.
                    cx.propagate();
                } else if app.closing == Some(closing::Closing::Asking) {
                    app.act(WindowAction::AnswerClose(CloseAnswer::Back), window, cx);
                } else if app.asks_to_leave() {
                    app.act(WindowAction::AnswerLeave(LeaveAnswer::Back), window, cx);
                } else if app.accounts.asking() {
                    app.act(WindowAction::AnswerAccount(false), window, cx);
                } else if app.deleting.is_some() {
                    app.act(WindowAction::AnswerDelete(false), window, cx);
                } else if app.asks_memory() {
                    app.act(WindowAction::AnswerMemory(false), window, cx);
                } else if app.asks() {
                    app.act(WindowAction::AnswerJava(JavaAnswer::Back), window, cx);
                } else if app.monitor.open {
                    app.act(WindowAction::ShowTasks(false), window, cx);
                } else if app.leave_search(window, cx) {
                } else if !app.at_home() || app.open_instance().is_some() {
                    app.act(WindowAction::Show(View::Home), window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|app, _: &library::FindInstance, window, cx| {
                app.find_instance(window, cx)
            }))
            .child(self.header(window, cx))
            .child(
                // The keyboard reaches the screen before the bar.
                div()
                    .flex()
                    .flex_row_reverse()
                    .flex_1()
                    .min_h_0()
                    .child(screen)
                    .children(side),
            )
            .children(flying)
            .children(tasks)
            .children(self.notice_panel())
            .children(self.refusal_panel(window, cx))
            .children(self.account_dialog(window, cx))
            .children(self.delete_dialog(window, cx))
            .children(self.play_dialog(window, cx))
            .children(self.closing.and_then(|c| self.close_dialog(c, window, cx)))
            .children(self.leave_dialog(window, cx));
        self.keep_time(window, cx);
        shown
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
        look::apply(cx);
        if let Ok(data) = &data {
            cx.set_global(loader::ArtRoot(data.clone()));
        }
        closing::run(coordinator(data, cx), signal, cx);
    });
}

#[cfg(test)]
mod tests;
