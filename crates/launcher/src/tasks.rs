//! The list of tasks, and what each kind of work is called.
use super::*;
use crate::{
    bar::{CELL, Tone, bar},
    home::icon,
    monitor::{Entry, Lane},
};
use gpui::{Div, Stateful, Window};
use launcher_core::{
    accounts::AccountChange,
    coordinator::{Done, Instances},
    play::{Phase, Share},
    tasks::{State, Work},
};

/// Waiting tasks before the others are asked for.
const FIRST: usize = 4;
/// Results in the list.
const LAST: usize = 5;

gpui::actions!(launcher, [ToggleTasks, CloseTasks]);

pub(super) fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([
        gpui::KeyBinding::new("ctrl-t", ToggleTasks, None),
        gpui::KeyBinding::new("escape", CloseTasks, None),
        gpui::KeyBinding::new("ctrl-f", library::FindInstance, None),
    ]);
}

pub(super) fn title(work: &Work, items: &[Instance]) -> String {
    let name = |id: &i64| match items.iter().find(|i| i.id == *id) {
        Some(item) => item.name.clone(),
        None => i18n::unnamed_instance(id),
    };
    match work {
        Work::Search { source, query, .. } => {
            i18n::task_search(source.name(), &query.text, query.page + 1)
        }
        Work::LoadVersions => i18n::TASK_LOAD_VERSIONS.into(),
        Work::CheckVersion(id) => i18n::task_check(id),
        Work::LoadJava => i18n::TASK_LOAD_JAVA.into(),
        Work::LoadLibrary(_) => i18n::TASK_LOAD_LIBRARY.into(),
        Work::CreateInstance => i18n::TASK_CREATE.into(),
        Work::EditInstance(id) => i18n::task_edit(name(id)),
        Work::SelectInstance(id) => i18n::task_select(name(id)),
        Work::ResolveInstance(id) => i18n::task_resolve(name(id)),
        Work::DeleteInstance { name, .. } => i18n::task_delete(name),
        Work::CheckContents(id) => i18n::task_contents(name(id)),
        Work::OpenFolder(id) => i18n::task_folder(name(id)),
        Work::OpenLibraryFolder => i18n::TASK_LIBRARY_FOLDER.into(),
        Work::KeepLayout => i18n::TASK_LAYOUT.into(),
        Work::ChangeAccount(change) => match change {
            AccountChange::Create(name) => i18n::task_account_add(name),
            AccountChange::Rename(_, name) => i18n::task_account_rename(name),
            AccountChange::Remove(_) => i18n::TASK_ACCOUNT_REMOVE.into(),
            AccountChange::SetDefault(_) => i18n::TASK_ACCOUNT_DEFAULT.into(),
        },
        Work::EditSettings => i18n::TASK_SETTINGS.into(),
        Work::Prepare { name, .. } => i18n::task_prepare(name),
        Work::Game { name, .. } => i18n::task_game(name),
    }
}

pub(super) fn held(state: &State) -> Option<&'static str> {
    match state {
        State::Pausing => Some(i18n::TASK_PAUSING),
        State::Paused => Some(i18n::TASK_PAUSED),
        _ => None,
    }
}

fn group_name(name: &'static str) -> Div {
    h_flex()
        .px_4()
        .h(px(24.))
        .justify_between()
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .child(name)
}

fn line_row() -> Div {
    h_flex()
        .min_h(px(34.))
        .px_4()
        .gap(px(10.))
        .text_size(px(13.))
}

/// The names of the parts, each as wide as its part of the whole.
fn stages(share: Share) -> Div {
    let now = share.phase();
    let mut parts = vec![(Phase::Java, i18n::JAVA, 0.25)];
    let game = if share.mods { 0.5 } else { 0.75 };
    parts.push((Phase::Minecraft, i18n::MINECRAFT, game));
    if share.mods {
        parts.push((Phase::Mods, i18n::MODS, 0.25));
    }
    let parts = parts.into_iter().map(|(phase, name, part)| {
        let ink = match phase.cmp(&now) {
            std::cmp::Ordering::Less => GOOD,
            std::cmp::Ordering::Equal => TEXT,
            std::cmp::Ordering::Greater => MUTED,
        };
        div()
            .w(gpui::relative(part))
            .text_color(rgb(ink))
            .child(name)
    });
    h_flex().text_size(px(12.)).children(parts)
}

impl Launcher {
    pub(super) fn show_tasks(
        &mut self,
        by: &Client,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Another client must not take the focus from someone typing.
        let moves = open != self.monitor.open && by.owner();
        self.monitor.open = open;
        self.monitor.missed &= !open;
        self.monitor.follow = None;
        if !moves {
            return;
        }
        let focus = if open {
            &self.monitor.focus
        } else {
            &self.focus
        };
        focus.focus(window, cx);
    }

    pub(super) fn task_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let entries = self.entries();
        let summary = self.summary(&entries);
        let area = window.viewport_size();
        let (wide, tall) = (f32::from(area.width), f32::from(area.height));
        let count = |lane| entries.iter().filter(|e| e.lane == lane).count();
        let (waiting, ended) = (count(Lane::Waiting), count(Lane::Ended));
        let quiet = entries.is_empty();
        let movable = self.client.movable();
        let head = h_flex()
            .px_4()
            .pt(px(14.))
            .pb(px(10.))
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(i18n::TASKS),
            )
            .when(!quiet, |el| el.child(muted(summary)));
        let mut list = v_flex()
            .id("task-list")
            .max_h(px((tall - 170.).clamp(120., 520.)))
            .overflow_y_scroll()
            .pb_2();
        if quiet {
            let none = v_flex().px_6().pt(px(14.)).pb(px(26.)).items_center();
            let none = none.child(i18n::NO_TASKS);
            list = list.child(none.child(muted(i18n::NO_TASKS_HINT).text_center()));
        }
        let line = |el: Div, first: bool| match first {
            true => el,
            false => el.border_t_1().border_color(white(0.07)),
        };
        let mut first = true;
        let main = |lane| matches!(lane, Lane::Running | Lane::Held | Lane::Game | Lane::Failed);
        for entry in entries.iter().filter(|entry| main(entry.lane)) {
            list = list.child(line(self.task_row(entry, window, cx), first));
            first = false;
        }
        if waiting > 0 {
            // One more line would take the place of the button.
            let all = self.monitor.expanded || waiting <= FIRST + 1;
            let shown = if all { waiting } else { FIRST };
            let mut group = v_flex().pt_2().pb_1().child(
                group_name(i18n::WAITING)
                    .when(waiting > FIRST, |el| el.child(muted(waiting.to_string()))),
            );
            let rows = entries.iter().filter(|e| e.lane == Lane::Waiting);
            for entry in rows.take(shown) {
                let moves = movable.contains(&entry.id);
                group = group.child(self.waiting_row(entry, moves, window, cx));
            }
            if waiting > FIRST + 1 {
                let label = match all {
                    true => i18n::SHOW_FEWER.into(),
                    false => i18n::show_more(waiting - FIRST),
                };
                let more = button("tasks-expand", Kind::Plain, false, window, cx)
                    .label(label)
                    .aria_expanded(all)
                    .text_color(rgb(MUTED))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.act(WindowAction::ExpandTasks(!all), window, cx)
                    }));
                group = group.child(h_flex().px_1().child(more));
            }
            list = list.child(line(group, first));
            first = false;
        }
        if ended > 0 {
            let clear = button("tasks-clear", Kind::Plain, false, window, cx)
                .label(i18n::CLEAR)
                .h(px(24.))
                .px_1()
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.act(WindowAction::ClearTasks(None), window, cx)
                }));
            let mut group = v_flex()
                .pt_2()
                .pb_1()
                .child(group_name(i18n::FINISHED).child(clear));
            let rows = entries.iter().filter(|e| e.lane == Lane::Ended);
            for entry in rows.take(LAST) {
                group = group.child(self.ended_row(entry, window, cx));
            }
            list = list.child(line(group, first));
        }
        floating(v_flex())
            .id("tasks")
            .role(gpui::Role::Dialog)
            .aria_label(i18n::TASKS)
            .track_focus(&self.monitor.focus)
            .occlude()
            .w(px((wide - 40.).min(400.)))
            .bg(rgb(0x1e1e21))
            .overflow_hidden()
            .on_mouse_down_out(cx.listener(|app, _, window, cx| {
                if !app.monitor.over {
                    app.act(WindowAction::ShowTasks(false), window, cx);
                }
            }))
            .child(head)
            .child(list)
    }

    /// The name of an instance opens it.
    fn task_name(&self, entry: &Entry, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = entry.id.get() as usize;
        let name = div()
            .id(("task-name", id))
            .max_w_full()
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .child(entry.name.clone());
        let opens = entry.instance.filter(|_| entry.plays());
        let Some(instance) = opens.filter(|id| self.item(*id).is_some()) else {
            return name;
        };
        name.role(gpui::Role::Button)
            .aria_label(i18n::control(i18n::OPEN, &entry.name))
            .tab_index(0)
            .rounded(px(4.))
            .cursor_pointer()
            .hover(|el| el.underline())
            .focus_visible(focused)
            .on_click(cx.listener(move |app, _, window, cx| {
                app.act(WindowAction::ShowTasks(false), window, cx);
                app.act(WindowAction::OpenDraft(Some(instance)), window, cx);
            }))
    }

    fn pause_button(
        &self,
        entry: &Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (task, held) = (entry.id, entry.lane == Lane::Held);
        let (glyph, label) = match held {
            true => ("\u{e768}", i18n::RESUME),
            false => ("\u{e769}", i18n::PAUSE),
        };
        let about = i18n::control(label, &entry.name);
        let id = ("task-pause", task.get() as usize);
        let control =
            tool(id, glyph, about, window, cx).on_click(cx.listener(move |app, _, _, cx| {
                if held {
                    app.client.resume(task);
                } else {
                    app.client.pause(task);
                }
                app.sync();
                cx.notify();
            }));
        tip("pause-tip", label.into(), control)
    }

    fn cancel_button(
        &self,
        entry: &Entry,
        follow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let task = entry.id;
        let about = i18n::control(i18n::CANCEL, &entry.name);
        let id = ("task-cancel", task.get() as usize);
        let control = tool(id, "\u{e711}", about, window, cx)
            .when(follow, |b| b.track_focus(&self.monitor.follow_focus))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.client.cancel(task);
                app.sync();
                cx.notify();
            }));
        tip("cancel-tip", i18n::CANCEL.into(), control)
    }

    /// `Retry` and `×` of a failure.
    fn failure_buttons(
        &self,
        entry: &Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Option<gpui::AnyElement>; 2] {
        let task = entry.id;
        let id = task.get() as usize;
        let retry = self.can_retry(&entry.work, cx) && self.retryable(&self.client, task).is_some();
        let retry = retry.then(|| {
            button(("task-retry", id), Kind::Quiet, false, window, cx)
                .h(px(30.))
                .px(px(10.))
                .label(i18n::RETRY)
                .accessibility_label(i18n::control(i18n::RETRY, &entry.name))
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.act(WindowAction::RetryTask(task), window, cx)
                }))
        });
        let about = i18n::control(i18n::DISMISS, &entry.name);
        let hide = tool(("task-hide", id), "\u{e711}", about, window, cx).on_click(cx.listener(
            move |app, _, window, cx| app.act(WindowAction::ClearTasks(Some(task)), window, cx),
        ));
        let hide = tip("hide-tip", i18n::DISMISS.into(), hide);
        [
            retry.map(IntoElement::into_any_element),
            Some(hide.into_any_element()),
        ]
    }

    fn task_row(&self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let game = entry.lane == Lane::Game;
        let failed = entry.lane == Lane::Failed;
        let running = entry.lane == Lane::Running;
        let step = small(entry.step.clone(), MUTED).max_w_full().truncate();
        let mut top = h_flex()
            .gap(px(2.))
            .child(self.block(entry.instance, 32., window, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .ml(px(10.))
                    .items_start()
                    .child(self.task_name(entry, cx))
                    .child(step),
            );
        if let Some(instance) = entry.instance.filter(|_| game) {
            top = top.child(self.open_time(instance));
        }
        if running && entry.share.is_none() {
            top = top.child(self.small_loader.clone());
        }
        if entry.pausable || entry.lane == Lane::Held {
            top = top.child(self.pause_button(entry, window, cx));
        }
        if failed {
            top = top.children(
                self.failure_buttons(entry, window, cx)
                    .into_iter()
                    .flatten(),
            );
        } else if entry.cancelable {
            top = top.child(self.cancel_button(entry, false, window, cx));
        }
        let mut row = v_flex()
            .px_4()
            .pt(px(12.))
            .pb(px(14.))
            .gap(px(8.))
            .child(top);
        if let Some(share) = entry.share {
            let tone = match entry.lane {
                Lane::Held => Tone::Held,
                Lane::Failed => Tone::Failed,
                _ => Tone::On,
            };
            let id = ("task-bar", entry.id.get() as usize);
            let (part, moving) = glide(id, f32::from(share.thousandths) / 1000., window, cx);
            if moving {
                self.monitor.beat(33);
            }
            let shared = islands::Style {
                place: Some(Place::Lake),
                on: true,
                built: 0,
                live: false,
            };
            let style = entry.instance.map_or(shared, |id| self.style(id));
            let side = self.loader.read(cx).side(style);
            let percent = i18n::percent(share.thousandths);
            row = row.child(
                div()
                    .id(("task-progress", entry.id.get() as usize))
                    .role(gpui::Role::ProgressIndicator)
                    .aria_label(i18n::control(&entry.name, &entry.step))
                    .aria_min_numeric_value(0.)
                    .aria_max_numeric_value(100.)
                    .aria_numeric_value(f64::from(share.thousandths / 10))
                    .child(bar(side, part, tone, cx.reduce_motion(), CELL)),
            );
            if !failed {
                row = row.child(
                    h_flex()
                        .gap_3()
                        .child(stages(share).flex_1())
                        .child(small(percent, SOFT).text_size(px(12.))),
                );
            }
        }
        row.children(entry.reason.clone().map(|reason| {
            div()
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(rgb(ERROR))
                .child(reason)
        }))
    }

    fn waiting_row(
        &self,
        entry: &Entry,
        moves: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let task = entry.id;
        let follow = self.monitor.follow == Some(task);
        let up = moves.then(|| {
            let about = i18n::control(i18n::MOVE_UP, &entry.name);
            let id = ("task-up", task.get() as usize);
            tool(id, "\u{e74a}", about, window, cx)
                .when(follow, |b| b.track_focus(&self.monitor.follow_focus))
                .on_click(cx.listener(move |app, _, window, cx| {
                    // It may have started a moment before.
                    let _ = app.client.move_up(task);
                    app.sync();
                    app.monitor.follow = Some(task);
                    app.monitor.follow_focus.focus(window, cx);
                    cx.notify();
                }))
        });
        let up = up.map(|up| tip("up-tip", i18n::MOVE_UP.into(), up));

        let cancel = entry
            .cancelable
            .then(|| self.cancel_button(entry, follow && !moves, window, cx));
        line_row()
            .child(self.block(entry.instance, 20., window, cx))
            .child(self.task_name(entry, cx).flex_1().min_w_0())
            .children(up)
            .children(cancel)
    }

    fn ended_row(&self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let failed = entry.reason.is_some();
        let (glyph, ink) = match (failed, entry.good) {
            (true, _) => ("\u{e783}", ERROR),
            (_, true) => ("\u{e73e}", GOOD),
            _ => ("\u{e738}", MUTED),
        };
        let time = entry.ended.and_then(launcher_platform::clock::local);
        let row = line_row()
            .child(
                h_flex()
                    .w(px(20.))
                    .flex_shrink_0()
                    .justify_center()
                    .child(icon(glyph).text_size(px(12.)).text_color(rgb(ink))),
            )
            .child(self.task_name(entry, cx).min_w(px(64.)))
            .child(muted(entry.step.clone()).flex_1().min_w(px(60.)).truncate())
            .children(time.map(|time| muted(i18n::time(time)).text_size(px(12.))));
        if !failed {
            return row;
        }
        let row = row.children(
            self.failure_buttons(entry, window, cx)
                .into_iter()
                .flatten(),
        );
        let reason = entry.reason.clone().unwrap_or_default();
        v_flex().child(row).child(
            div()
                .pl(px(46.))
                .pr_4()
                .pb_1()
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(rgb(ERROR))
                .child(reason),
        )
    }

    /// The failed work behind a row, if `by` can see it.
    fn retryable(&self, by: &Client, id: TaskId) -> Option<Work> {
        let task = by.tasks().into_iter().find(|task| task.id == id);
        let failed = task.filter(|task| matches!(task.state, State::Failed(_)));
        if let Some(task) = failed {
            return Some(task.work);
        }
        // A game that failed, or one whose task is no longer kept.
        let play = by.plays().into_iter().find(|play| play.task == id)?;
        let stopped = matches!(play.progress, Progress::Failed(_) | Progress::AskJava(_));
        stopped.then(|| Work::Prepare {
            instance: play.instance,
            name: String::new(),
        })
    }

    pub(super) fn can_retry(&self, work: &Work, cx: &gpui::App) -> bool {
        match work {
            Work::Search { .. } => self.discover.can_retry(work),
            Work::LoadVersions => self.versions.can_load(),
            Work::LoadJava => self.can_load_java(),
            // It leaves the current screen.
            Work::CheckVersion(_) => {
                self.form.is_some() && self.versions.can_check() && self.settings.untouched(cx)
            }
            Work::LoadLibrary(Instances::All) => matches!(self.library, LibraryState::Failed(..)),
            // Repeating these needs the current contents, so the user starts them again.
            Work::LoadLibrary(_)
            | Work::CreateInstance
            | Work::EditInstance(_)
            | Work::SelectInstance(_)
            | Work::ResolveInstance(_)
            | Work::DeleteInstance { .. }
            | Work::CheckContents(_)
            | Work::OpenFolder(_)
            | Work::OpenLibraryFolder
            | Work::KeepLayout
            | Work::ChangeAccount(_)
            | Work::EditSettings => false,
            Work::Prepare { instance, .. } | Work::Game { instance, .. } => {
                !self.in_use(*instance)
                    && self.form.as_ref().is_none_or(|form| form.item.is_some())
                    && !self.unsaved(*instance, cx)
                    && self
                        .items
                        .iter()
                        .any(|i| i.id == *instance && i.config.playable())
            }
        }
    }

    pub(super) fn retry(
        &mut self,
        by: &Client,
        id: TaskId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        // Only the tasks that `by` could start are visible to it.
        let work = self.retryable(by, id);
        let work = work.filter(|work| self.can_retry(work, cx));
        match work.ok_or(Refusal::Unavailable)? {
            Work::Search { source, .. } => self.retry_search(by, source, cx),
            Work::LoadVersions => self.load_versions(by, Priority::Explicit, cx),
            Work::LoadJava => self.load_java(by, cx),
            Work::LoadLibrary(_) => self.load_library(by, window, cx),
            Work::CheckVersion(id) => {
                self.form_for(by, cx)?;
                self.show_home();
                self.check_selection(by, id, window, cx)
            }
            Work::Prepare { instance, .. } | Work::Game { instance, .. } => {
                let item = self.items.iter().find(|i| i.id == instance).cloned();
                self.start(by, &item.ok_or(Refusal::MissingProject)?, cx)?;
                self.focus_question(window, cx);
                Ok(())
            }
            Work::CreateInstance
            | Work::EditInstance(_)
            | Work::SelectInstance(_)
            | Work::ResolveInstance(_)
            | Work::DeleteInstance { .. }
            | Work::CheckContents(_)
            | Work::OpenFolder(_)
            | Work::OpenLibraryFolder
            | Work::KeepLayout
            | Work::ChangeAccount(_)
            | Work::EditSettings => Err(Refusal::Unavailable),
        }
    }
}
