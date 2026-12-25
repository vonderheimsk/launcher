use super::*;
use gpui::{Div, Stateful, Window};
use gpui_component::Sizable;
use launcher_core::{
    accounts::AccountChange,
    coordinator::{Done, Instances, Side},
    tasks::{State, Task, Work},
};

gpui::actions!(launcher, [ToggleTasks, CloseTasks]);

pub(super) fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([
        gpui::KeyBinding::new("ctrl-t", ToggleTasks, None),
        gpui::KeyBinding::new("escape", CloseTasks, None),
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

fn status(task: &Task) -> (String, u32) {
    let step = task
        .progress
        .map(|(step, done, total)| i18n::progress(step, done, total));
    match &task.state {
        State::Queued => (i18n::TASK_QUEUED.into(), MUTED),
        State::Running => (step.unwrap_or(i18n::TASK_RUNNING.into()), MINT),
        State::Pausing | State::Paused => {
            let label = held(&task.state).unwrap_or_default();
            let text = step.map_or(label.into(), |step| i18n::held(label, &step));
            (text, MUTED)
        }
        State::Succeeded => (i18n::TASK_DONE.into(), MUTED),
        State::Failed(_) => (i18n::TASK_FAILED.into(), 0xff9f92),
        State::Canceled => (i18n::TASK_CANCELED.into(), MUTED),
    }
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
        let moves = open != self.tasks_open && by.owner();
        self.tasks_open = open;
        if !moves {
            return;
        }
        let focus = if self.tasks_open {
            &self.tasks_focus
        } else {
            &self.focus
        };
        focus.focus(window, cx);
    }

    pub(super) fn task_counts(&self) -> (String, u32) {
        let tasks = self.client.tasks();
        let count = |of: fn(&State) -> bool| tasks.iter().filter(|t| of(&t.state)).count();
        let running = count(|s| matches!(s, State::Running | State::Pausing));
        let paused = count(|s| *s == State::Paused);
        let queued = count(|s| *s == State::Queued);
        let failed = count(|s| matches!(s, State::Failed(_)));
        let color = if running + queued > 0 {
            MINT
        } else if failed > 0 {
            0xff9f92
        } else {
            MUTED
        };
        (i18n::task_summary(running, paused, queued, failed), color)
    }

    pub(super) fn task_summary(&self, cx: &mut Context<Self>) -> Button {
        let (text, color) = self.task_counts();
        Button::new("task-summary")
            .small()
            .ghost()
            .tooltip(i18n::TASKS)
            .child(div().text_color(rgb(color)).child(text))
            .on_click(cx.listener(|app, _, window, cx| {
                app.act(WindowAction::ShowTasks(!app.tasks_open), window, cx)
            }))
    }

    pub(super) fn task_bar(&self, cx: &mut Context<Self>) -> Div {
        h_flex()
            .h(px(36.))
            .flex_shrink_0()
            .px_4()
            .bg(rgb(0x121215))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(self.task_summary(cx))
    }

    pub(super) fn task_panel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let top = self.tasks_top;
        let tasks = self.client.tasks();
        v_flex()
            .id("tasks")
            .track_focus(&self.tasks_focus)
            .occlude()
            .absolute()
            .left_0()
            .right_0()
            .when(top, |el| el.top_0().border_b_1())
            .when(!top, |el| el.bottom_0().border_t_1())
            .max_h(px(260.))
            .bg(rgb(PANEL))
            .border_color(rgb(MINT))
            .child(
                h_flex()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .child(div().flex_1().child(i18n::TASKS))
                    .child(
                        Button::new("tasks-place")
                            .xsmall()
                            .label(if top {
                                i18n::TASKS_TO_BOTTOM
                            } else {
                                i18n::TASKS_TO_TOP
                            })
                            .on_click(cx.listener(move |app, _, window, cx| {
                                let side = if top { Side::Bottom } else { Side::Top };
                                app.act(WindowAction::PlaceTasks(side), window, cx)
                            })),
                    )
                    .child(
                        Button::new("tasks-close")
                            .xsmall()
                            .label(i18n::CLOSE)
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.act(WindowAction::ShowTasks(false), window, cx)
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("task-list")
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_4()
                    .pb_3()
                    .gap_2()
                    .when(tasks.is_empty(), |el| el.child(muted(i18n::NO_HISTORY)))
                    .children(tasks.into_iter().rev().map(|task| self.task_row(task, cx))),
            )
    }

    pub(super) fn pause_button(
        &self,
        name: impl Into<gpui::ElementId>,
        task: TaskId,
        held: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(name)
            .label(if held { i18n::RESUME } else { i18n::PAUSE })
            .on_click(cx.listener(move |app, _, _, cx| {
                if held {
                    app.client.resume(task);
                } else {
                    app.client.pause(task);
                }
                app.sync();
                cx.notify();
            }))
    }

    fn task_row(&self, task: Task, cx: &mut Context<Self>) -> Div {
        let id = task.id;
        let (label, color) = status(&task);
        let retry = matches!(task.state, State::Failed(_)) && self.can_retry(&task.work, cx);
        v_flex()
            .flex_shrink_0()
            .gap_1()
            .text_size(px(13.))
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(title(&task.work, &self.items)),
                    )
                    .child(div().text_color(rgb(color)).child(label))
                    .when(task.pausable() || task.state.held(), |row| {
                        let held = task.state.held();
                        row.child(
                            self.pause_button(("task-pause", id.get() as usize), id, held, cx)
                                .xsmall(),
                        )
                    })
                    .when(task.cancelable, |row| {
                        row.child(
                            Button::new(("task-cancel", id.get() as usize))
                                .xsmall()
                                .label(i18n::CANCEL)
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.client.cancel(id);
                                    cx.notify();
                                })),
                        )
                    })
                    .when(retry, |row| {
                        row.child(
                            Button::new(("task-retry", id.get() as usize))
                                .xsmall()
                                .label(i18n::RETRY)
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.act(WindowAction::RetryTask(id), window, cx)
                                })),
                        )
                    }),
            )
            .when_some(
                match task.state {
                    State::Failed(reason) => Some(reason),
                    _ => None,
                },
                |el, reason| el.child(div().text_color(rgb(0xff9f92)).child(reason)),
            )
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
            Work::LoadLibrary(Instances::All) => matches!(self.library, LibraryState::Failed(_)),
            // Repeating these needs the current contents, so the user starts them again.
            Work::LoadLibrary(_)
            | Work::CreateInstance
            | Work::EditInstance(_)
            | Work::SelectInstance(_)
            | Work::ResolveInstance(_)
            | Work::DeleteInstance { .. }
            | Work::CheckContents(_)
            | Work::OpenFolder(_)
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
        let task = by.tasks().into_iter().find(|task| task.id == id);
        let failed = task.filter(|task| matches!(task.state, State::Failed(_)));
        let work = failed.map(|task| task.work);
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
            | Work::ChangeAccount(_)
            | Work::EditSettings => Err(Refusal::Unavailable),
        }
    }
}
