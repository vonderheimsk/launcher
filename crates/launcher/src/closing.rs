use super::*;
use crate::monitor::{Entry, Lane};
use gpui::{AnyElement, AnyWindowHandle, App, AsyncApp, Div, Global, WeakEntity};
use gpui_component::FocusTrapElement;
use launcher_core::{Progress, coordinator::Order, tasks::Play};
use launcher_platform::signal::Signal;

/// Owns the work of this process, with or without a window.
pub(super) struct Host {
    coordinator: Coordinator,
    signal: Option<Signal>,
    window: Option<(AnyWindowHandle, WeakEntity<Launcher>)>,
    opening: bool,
    /// The Plays that a window showed.
    seen: Vec<Play>,
}

impl Global for Host {}

enum Next {
    Stop,
    Change,
    Soon,
}

pub(super) fn run(coordinator: Coordinator, signal: Option<Signal>, cx: &mut App) {
    cx.set_quit_mode(gpui::QuitMode::Explicit);
    if let Some(signal) = &signal {
        let (tx, rx) = async_channel::unbounded();
        signal.listen(move || {
            let _ = tx.try_send(());
        });
        cx.spawn(async move |cx| {
            while rx.recv().await.is_ok() {
                cx.update(|cx| {
                    if let Some(signal) = &cx.global::<Host>().signal {
                        signal.answered();
                    }
                    show(cx);
                });
            }
        })
        .detach();
    }
    cx.set_global(Host {
        coordinator,
        signal,
        window: None,
        opening: false,
        seen: vec![],
    });
    listen(cx);
    cx.on_window_closed(|cx, _| {
        if !cx.windows().is_empty() {
            return;
        }
        cx.global_mut::<Host>().window = None;
        cx.spawn(async move |cx| background(cx).await).detach();
    })
    .detach();
    open(cx);
}

/// Runs the window actions of other clients, one at a time.
fn listen(cx: &mut App) {
    let (tx, rx) = async_channel::unbounded();
    cx.global::<Host>().coordinator.attach(move |order| {
        let _ = tx.try_send(order);
    });
    cx.spawn(async move |cx| {
        while let Ok(order) = rx.recv().await {
            // A window that was just asked for takes a moment to exist.
            for _ in 0..100 {
                if !cx.update(|cx| cx.global::<Host>().opening) {
                    break;
                }
                let wait = Duration::from_millis(20);
                cx.background_executor().timer(wait).await;
            }
            cx.update(|cx| run_order(order, cx));
        }
    })
    .detach();
}

fn run_order(order: Order, cx: &mut App) {
    let _ = order.run(|by, action| {
        if action == WindowAction::ShowWindow {
            show(cx);
            return Ok(());
        }
        let host = cx.global::<Host>();
        let (window, view) = host.window.clone().ok_or(Refusal::WindowRequired)?;
        window
            .update(cx, |_, window, cx| {
                view.update(cx, |app, cx| app.perform(by, action, window, cx))
            })
            .and_then(|done| done)
            .unwrap_or(Err(Refusal::WindowRequired))
    });
}

/// Keeps the process until its work ends.
async fn background(cx: &mut AsyncApp) {
    let client = cx.update(|cx| owner(&cx.global::<Host>().coordinator));
    let mut changes = client.changes();
    loop {
        match cx.update(|cx| next(&client, cx)) {
            Next::Stop => return,
            Next::Change => changes.next().await,
            Next::Soon => {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await
            }
        }
    }
}

fn next(client: &Client, cx: &mut App) -> Next {
    let host = cx.global::<Host>();
    if host.window.is_some() || host.opening {
        return Next::Stop;
    }
    let speaks = |play: &Play| {
        let stopped = matches!(play.progress, Progress::Failed(_) | Progress::AskJava(_));
        stopped || play.unrecorded.is_some() && !play.active()
    };
    let plays = client.plays();
    if plays
        .iter()
        .any(|play| speaks(play) && !host.seen.contains(play))
    {
        open(cx);
        return Next::Stop;
    }
    if host.coordinator.activity() != Default::default() {
        return Next::Change;
    }
    host.coordinator.close();
    if !host.coordinator.stopped() || !host.signal.as_ref().is_none_or(Signal::close) {
        return Next::Soon;
    }
    cx.quit();
    Next::Stop
}

fn owner(coordinator: &Coordinator) -> Client {
    coordinator.owner("window")
}

/// Someone opened the launcher again, or another client asked for the window.
fn show(cx: &mut App) {
    let host = cx.global::<Host>();
    let Some((window, view)) = host.window.clone() else {
        return open(cx);
    };
    let _ = view.update(cx, |app, _| app.wanted = true);
    let _ = window.update(cx, |_, window, _| window.activate_window());
}

fn open(cx: &mut App) {
    let host = cx.global_mut::<Host>();
    if host.opening {
        return;
    }
    host.opening = true;
    host.coordinator.reopen();
    let bounds = Bounds::centered(None, size(px(1060.), px(700.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(actions::MIN_WIDTH), px(actions::MIN_HEIGHT))),
        show: !cfg!(test),
        focus: !cfg!(test),
        ..Default::default()
    };
    cx.open_window(options, |window, cx| {
        window.set_window_title(&metadata::window_title());
        watch_motion(window, cx);
        let host = cx.global::<Host>();
        let (coordinator, seen) = (host.coordinator.clone(), host.seen.clone());
        let view = cx.new(|cx| Launcher::new(coordinator, seen, window, cx));
        let host = cx.global_mut::<Host>();
        host.window = Some((window.window_handle(), view.downgrade()));
        host.opening = false;
        let guard = view.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            guard
                .update(cx, |app, cx| app.act(WindowAction::CloseWindow, window, cx))
                .is_err()
        });
        cx.new(|cx| Root::new(view, window, cx))
    })
    .detach_and_log_err(cx);
    cx.activate(true);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Closing {
    Asking,
    Leaving { cancel: bool },
}

impl Launcher {
    pub(super) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return;
        }
        let activity = self.coordinator.activity();
        if activity.game || activity.other {
            self.closing = Some(Closing::Asking);
            self.close_focus.focus(window, cx);
            cx.notify();
        } else {
            self.leave(false, window, cx);
        }
    }

    pub(super) fn stay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.closing = None;
        self.wanted = false;
        self.coordinator.reopen();
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn leave(&mut self, cancel: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.closing = Some(Closing::Leaving { cancel });
        self.wanted = false;
        if cancel {
            self.coordinator.close();
        }
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(false) = this.update_in(cx, |app, window, cx| app.left(window, cx)) {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
            }
        })
        .detach();
    }

    /// True once there is nothing left to wait for.
    fn left(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(Closing::Leaving { cancel }) = self.closing else {
            return true;
        };
        let saving = self.accounts.saving
            || self.settings.saving
            || self.deleting.as_ref().is_some_and(|asked| asked.saving)
            || self.form.as_ref().is_some_and(|f| f.saving);
        if saving || self.coordinator.activity().library || cancel && !self.coordinator.stopped() {
            return false;
        }
        self.sync();
        if self.wanted {
            self.stay(window, cx);
        } else if self.closing.is_some() {
            // Nobody could resume them without a window.
            for play in self.active() {
                self.client.resume(play.task);
            }
            cx.global_mut::<Host>().seen = self.plays.clone();
            window.remove_window();
        }
        true
    }

    /// The question ends with the work it was about.
    pub(super) fn update_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let activity = self.coordinator.activity();
        if self.closing == Some(Closing::Asking) && !activity.game && !activity.other {
            self.leave(false, window, cx);
        }
    }

    pub(super) fn close_dialog(
        &self,
        closing: Closing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let activity = self.coordinator.activity();
        let entries = self.entries();
        let games: Vec<_> = entries.iter().filter(|e| e.lane == Lane::Game).collect();
        let rest: Vec<_> = entries.iter().filter(|e| e.lane < Lane::Game).collect();
        let (text, keep, cancel) = match (activity.game, activity.other) {
            (true, false) => (
                i18n::close_with_games(games.len(), false),
                i18n::KEEP_RUNNING,
                None,
            ),
            (true, true) => (
                i18n::close_with_games(games.len(), true),
                i18n::KEEP_RUNNING,
                Some(i18n::CANCEL_OTHER_AND_CLOSE),
            ),
            _ => (
                i18n::CLOSE_WORK,
                i18n::KEEP_WORKING,
                Some(i18n::CANCEL_AND_CLOSE),
            ),
        };
        let paused = rest.iter().any(|entry| entry.lane == Lane::Held);
        let both = !games.is_empty() && !rest.is_empty();
        let mut list = v_flex()
            .id("close-list")
            .mt_1()
            .px(px(14.))
            .py(px(6.))
            .min_h(px(60.))
            .overflow_y_scroll()
            .rounded(px(10.))
            .border_1()
            .border_color(white(0.09));
        for (name, group) in [(i18n::IN_GAME, &games), (i18n::OTHER_TASKS, &rest)] {
            let last = name == i18n::OTHER_TASKS;
            let rows = group.iter().map(|entry| self.close_row(entry, window, cx));
            let rows: Vec<_> = rows.collect();
            if both {
                let name = muted(name).pt_1().text_size(px(12.));
                list = list.child(name.when(last, |el| {
                    el.mt_1().pt_2().border_t_1().border_color(white(0.09))
                }));
            }
            list = list.children(rows);
        }
        let list = (both || !games.is_empty() || !rest.is_empty()).then_some(list);
        if let Closing::Leaving { cancel } = closing {
            let wait = h_flex()
                .gap(px(10.))
                .child(self.small_loader.clone())
                .child(i18n::STOPPING);
            let content = Dialog::new("canceling", i18n::CANCELING)
                .text(i18n::CANCELING_HINT)
                .list(list)
                .child(wait);
            return cancel.then(|| self.dialog(content, cx));
        }
        let mut answer = |id: &'static str, kind, label, answer| {
            button(id, kind, false, window, cx).label(label).on_click(
                cx.listener(move |app, _, w, cx| app.act(WindowAction::AnswerClose(answer), w, cx)),
            )
        };
        let content = Dialog::new("closing", i18n::CLOSE_TITLE)
            .text(text)
            .list(list)
            .children(paused.then(|| muted(i18n::PAUSED_RESUMES)))
            .back(WindowAction::AnswerClose(CloseAnswer::Back))
            .answer(answer(
                "close-back",
                Kind::Plain,
                i18n::GO_BACK,
                CloseAnswer::Back,
            ))
            .answers(
                cancel.map(|label| answer("close-cancel", Kind::Quiet, label, CloseAnswer::Cancel)),
            )
            .answer(answer("close-keep", Kind::Main, keep, CloseAnswer::Keep));
        Some(self.dialog(content, cx))
    }

    fn close_row(&self, entry: &Entry, window: &Window, cx: &gpui::App) -> Div {
        let row = h_flex()
            .flex_shrink_0()
            .gap(px(12.))
            .min_h(px(40.))
            .child(self.block(entry.instance, 28., window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(TEXT))
                            .font_weight(FontWeight::MEDIUM)
                            .child(entry.name.clone()),
                    )
                    .when(entry.lane == Lane::Running && entry.plays(), |el| {
                        el.child(muted(entry.step.clone()).truncate())
                    }),
            );
        match (entry.lane, entry.instance, entry.share) {
            (Lane::Game, Some(id), _) => row.child(self.open_time(id)),
            (Lane::Running, _, Some(share)) => {
                row.child(small(i18n::percent(share.thousandths), SOFT).flex_shrink_0())
            }
            (Lane::Running, ..) => row.child(self.small_loader.clone()),
            _ => row.child(small(entry.step.clone(), SOFT).flex_shrink_0()),
        }
    }

    /// Over the whole window, which waits for the answer.
    pub(super) fn dialog(&self, dialog: Dialog, cx: &mut Context<Self>) -> Div {
        let Dialog {
            id,
            title,
            body,
            answers,
            back,
            wide,
        } = dialog;
        let text = v_flex()
            .id("dialog-text")
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .gap_2()
            .text_color(rgb(SOFT))
            .child(heading(title).text_color(rgb(TEXT)))
            .children(body);
        // Room for the ring of the focus, which the scrolling area would cut.
        let panel = floating(v_flex())
            .id("dialog")
            .occlude()
            .w_full()
            .max_w(px(if wide { 560. } else { 440. }))
            .max_h_full()
            .p_6()
            .gap(px(22.))
            .child(text.m(px(-4.)).p_1())
            .when(!answers.is_empty(), |panel| {
                let row = h_flex().flex_shrink_0().flex_wrap().justify_end().gap_2();
                panel.child(row.children(answers))
            })
            .focus_trap("close-dialog", &self.close_focus);
        let panel = v_flex().size_full().items_center().child(panel);
        let shade = div().id("shade").absolute().inset_0();
        let shade = shade.bg(gpui::black().opacity(0.5));
        div()
            .occlude()
            .absolute()
            .inset_0()
            .child(shade.when_some(back, |shade, back| {
                shade.on_click(cx.listener(move |app, _, w, cx| app.act(back.clone(), w, cx)))
            }))
            .child(
                div()
                    .size_full()
                    .px_4()
                    .pt(px(92.))
                    .pb_4()
                    .child(enter(id, 280, -8., panel)),
            )
    }
}

/// A question, or what the window waits for.
pub(super) struct Dialog {
    /// Each one enters once.
    id: &'static str,
    title: String,
    body: Vec<AnyElement>,
    answers: Vec<Button>,
    /// What a click outside does.
    back: Option<WindowAction>,
    wide: bool,
}

impl Dialog {
    pub fn new(id: &'static str, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            body: vec![],
            answers: vec![],
            back: None,
            wide: false,
        }
    }

    pub fn child(mut self, part: impl IntoElement) -> Self {
        self.body.push(part.into_any_element());
        self
    }

    pub fn children(self, parts: impl IntoIterator<Item = impl IntoElement>) -> Self {
        parts.into_iter().fold(self, Self::child)
    }

    /// Scrolls by itself, so the text and the answers stay in view.
    pub fn list(mut self, list: Option<gpui::Stateful<Div>>) -> Self {
        self.wide = list.is_some();
        self.children(list)
    }

    pub fn text(self, text: impl Into<String>) -> Self {
        self.child(div().child(text.into()))
    }

    /// Why the last answer failed.
    pub fn refused(self, reason: Option<String>) -> Self {
        match reason {
            Some(reason) => self.child(div().text_color(rgb(ERROR)).child(reason)),
            None => self,
        }
    }

    /// The main one comes last.
    pub fn answer(self, answer: Button) -> Self {
        self.answers(Some(answer))
    }

    pub fn answers(mut self, answers: impl IntoIterator<Item = Button>) -> Self {
        self.answers.extend(answers);
        self
    }

    pub fn back(mut self, action: WindowAction) -> Self {
        self.back = Some(action);
        self
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::tests::{Gate, press, settle};
    use launcher_core::{
        catalog::{Page, Query, Source},
        coordinator::{Providers, Scope, Search, SourceResult, Sources},
        jvm::JvmSettings,
        play::{Games, Session},
        tasks::State,
    };
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, channel},
    };

    struct Stalled(Arc<AtomicBool>);

    impl Providers for Stalled {
        fn search(&self, _: Source, _: &Query) -> SourceResult {
            while !self.0.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(Page {
                items: vec![],
                more: false,
            })
        }
    }

    struct Scripted(Mutex<Receiver<Result<(), Stop>>>);

    impl Games for Scripted {
        fn play(&self, _: &Instance, _: &JvmSettings, session: &Session) -> Result<(), Stop> {
            session.report(Progress::Preparing("Files", 1, 2));
            // `Stale` in the script keeps it preparing until the next message.
            let script = self.0.lock().unwrap();
            if script.try_recv() == Ok(Err(Stop::Stale)) {
                let _ = script.recv();
                let _ = session.enter().ok_or(Stop::Canceled)?;
            }
            assert!(session.launch());
            session.report(Progress::Running);
            script.recv().unwrap()
        }
    }

    pub type Shown = (AnyWindowHandle, Entity<Launcher>);

    pub async fn shown(cx: &mut AsyncApp) -> Shown {
        for _ in 0..100 {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            let window = cx.update(|cx| cx.global::<Host>().window.clone());
            if let Some((window, view)) = window {
                // A hidden window has no area until it is resized.
                let area = size(px(1060.), px(700.));
                let _ = window.update(cx, |_, window, _| window.resize(area));
                settle(window, cx).await;
                return (window, view.upgrade().unwrap());
            }
        }
        panic!("no window");
    }

    pub async fn gone(cx: &mut AsyncApp) {
        for _ in 0..100 {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            if cx.update(|cx| cx.windows().is_empty()) {
                return;
            }
        }
        panic!("the window stayed");
    }

    pub fn act(
        (window, view): &Shown,
        cx: &mut AsyncApp,
        run: impl FnOnce(&mut Launcher, &mut Window, &mut Context<Launcher>),
    ) {
        window
            .update(cx, |_, window, cx| {
                view.update(cx, |app, cx| run(app, window, cx))
            })
            .unwrap()
    }

    fn play(shown: &Shown, cx: &mut AsyncApp) {
        act(shown, cx, |app, _, cx| {
            let (client, item) = (app.client.clone(), app.items[0].clone());
            app.start(&client, &item, cx).unwrap();
        });
    }

    fn search(app: &Launcher) {
        let search = Search {
            sources: Sources::All,
            query: Query::default(),
            scope: Scope::Global,
        };
        app.client.submit(search, Priority::Explicit).unwrap();
    }

    /// Counts from the main answer, which comes last.
    async fn choose(shown: &Shown, button: usize, cx: &mut AsyncApp) {
        act(shown, cx, |app, window, cx| {
            app.request_close(window, cx);
            assert!(app.closing == Some(Closing::Asking));
        });
        settle(shown.0, cx).await;
        for _ in 0..button {
            press(shown.0, "shift-tab", cx).await;
        }
        let _ = shown.0.update(cx, |_, window, cx| {
            let keystroke = gpui::Keystroke::parse("enter").unwrap();
            window.dispatch_keystroke(keystroke.clone(), cx);
            let up = gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke });
            window.dispatch_event(up, cx);
        });
    }

    fn check(name: &'static str, cancel: bool) {
        let root = std::env::temp_dir().join(format!("launcher-{name}-{}", std::process::id()));
        // An older run may have left one with the same process ID.
        let _ = std::fs::remove_dir_all(&root);
        let data = root.clone();
        let (done, result) = channel();
        gpui_platform::application().run(move |cx| {
            gpui_component::init(cx);
            tasks::bind_keys(cx);
            let (end, script) = channel();
            let served = Arc::new(AtomicBool::new(false));
            let coordinator = Coordinator::new(
                Stalled(served.clone()),
                Gate::default(),
                NoProjectReader,
                LibraryStore::new(Ok(data)),
                Scripted(Mutex::new(script)),
                LIMITS,
                Box::new(|job| drop(std::thread::spawn(job))),
            );
            let client = owner(&coordinator);
            run(coordinator, None, cx);
            cx.spawn(async move |cx| {
                let first = shown(cx).await;
                let account = client.create_account("Player").unwrap();
                account.reply.await.unwrap();
                let draft = Draft {
                    name: "A".into(),
                    account: None,
                    place: None,
                    config: Configuration::reference(false),
                };
                client
                    .create_instance("a", draft)
                    .unwrap()
                    .reply
                    .await
                    .unwrap();

                // A save that fails keeps the window and the form.
                act(&first, cx, |app, window, cx| {
                    app.act(WindowAction::OpenDraft(None), window, cx);
                    let form = app.form.as_ref().unwrap();
                    let name = form.name.clone();
                    name.update(cx, |input, cx| input.set_value("A", window, cx));
                    app.save(window, cx);
                    app.request_close(window, cx);
                    assert!(app.closing == Some(Closing::Leaving { cancel: false }));
                });
                for _ in 0..5 {
                    settle(first.0, cx).await;
                }
                first.1.update(cx, |app, _| {
                    assert!(app.closing.is_none() && !app.form.as_ref().unwrap().saving);
                    assert_eq!(app.reason(), i18n::DUPLICATE_NAME);
                    app.form = None;
                });

                // A game that fails in background brings the window back once.
                play(&first, cx);
                settle(first.0, cx).await;
                act(&first, cx, |app, window, cx| {
                    app.request_close(window, cx);
                    assert!(app.running() && app.closing == Some(Closing::Asking));
                });
                press(first.0, "escape", cx).await;
                assert!(first.1.read_with(cx, |app, _| app.closing.is_none()));
                choose(&first, 1, cx).await;
                drop(first);
                gone(cx).await;
                assert!(client.last_play().unwrap().active());
                end.send(Err(Stop::Failed("exit 1".into()))).unwrap();
                let second = shown(cx).await;
                second.1.read_with(cx, |app, _| {
                    assert!(app.monitor.open && app.reason() == "exit 1");
                    assert!(app.ready() && app.items.len() == 1 && app.form.is_none());
                });

                // Closing in background resumes a paused preparation.
                end.send(Err(Stop::Stale)).unwrap();
                play(&second, cx);
                settle(second.0, cx).await;
                act(&second, cx, |app, _, _| {
                    assert!(app.client.pause(app.job().unwrap()));
                    app.sync();
                });
                settle(second.0, cx).await;
                second.1.read_with(cx, |app, _| {
                    assert_eq!(app.hold(app.job().unwrap()), Some(i18n::TASK_PAUSED));
                });
                choose(&second, 1, cx).await;
                drop(second);
                gone(cx).await;
                end.send(Ok(())).unwrap();
                cx.update(show);
                let second = shown(cx).await;
                second.1.read_with(cx, |app, _| {
                    assert!(app.running() && app.hold(app.job().unwrap()).is_none());
                });
                end.send(Ok(())).unwrap();
                settle(second.0, cx).await;

                // Also one paused while the window was still closing.
                end.send(Err(Stop::Stale)).unwrap();
                play(&second, cx);
                settle(second.0, cx).await;
                act(&second, cx, |app, window, cx| {
                    app.leave(false, window, cx);
                    assert!(app.client.pause(app.job().unwrap()));
                });
                drop(second);
                gone(cx).await;
                end.send(Ok(())).unwrap();
                cx.update(show);
                let second = shown(cx).await;
                second.1.read_with(cx, |app, _| {
                    assert!(app.running() && app.hold(app.job().unwrap()).is_none());
                });
                end.send(Ok(())).unwrap();
                settle(second.0, cx).await;

                // Work stays while there is no window, and opening again shows it.
                second.1.read_with(cx, |app, _| search(app));
                choose(&second, 1, cx).await;
                drop(second);
                gone(cx).await;
                cx.update(show);
                let third = shown(cx).await;
                let states = |app: &Launcher| {
                    let tasks = app.client.tasks().into_iter().rev().take(2);
                    tasks.map(|t| t.state).collect::<Vec<_>>()
                };
                third.1.read_with(cx, |app, _| {
                    assert_eq!(states(app), [State::Running, State::Running]);
                    assert_eq!(app.reason(), "");
                });
                done.send(client).unwrap();
                if cancel {
                    choose(&third, 2, cx).await;
                } else {
                    act(&third, cx, |app, window, cx| app.request_close(window, cx));
                    served.store(true, Ordering::Relaxed);
                }
            })
            .detach();
        });
        let expected = match cancel {
            true => State::Canceled,
            false => State::Succeeded,
        };
        let client = result.try_recv().unwrap();
        assert_eq!(client.tasks().pop().unwrap().state, expected);
        // The library stays open until the process exits.
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    #[ignore = "Requires a Windows desktop session"]
    fn canceling_exits_without_waiting_for_a_server() {
        check("cancel", true);
    }

    #[test]
    #[ignore = "Requires a Windows desktop session"]
    fn the_question_closes_with_its_work() {
        check("finish", false);
    }
}
