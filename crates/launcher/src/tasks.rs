use super::*;
use gpui::{Div, Stateful, Window};
use gpui_component::Sizable;
use launcher_core::tasks::{State, Task, Work};

gpui::actions!(launcher, [ToggleTasks, CloseTasks]);

pub(super) fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([
        gpui::KeyBinding::new("ctrl-t", ToggleTasks, None),
        gpui::KeyBinding::new("escape", CloseTasks, None),
    ]);
}

fn title(work: &Work, items: &[Instance]) -> String {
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
        Work::LoadLibrary(_) => i18n::TASK_LOAD_LIBRARY.into(),
        Work::CreateInstance => i18n::TASK_CREATE.into(),
        Work::EditInstance(id) => i18n::task_edit(name(id)),
        Work::SelectInstance(id) => i18n::task_select(name(id)),
        Work::ResolveInstance(id) => i18n::task_resolve(name(id)),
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
    pub(super) fn toggle_tasks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return;
        }
        self.tasks_open = !self.tasks_open;
        let focus = if self.tasks_open {
            &self.tasks_focus
        } else {
            &self.focus
        };
        focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn task_summary(&self, cx: &mut Context<Self>) -> Button {
        let tasks = self.client.tasks();
        let count = |of: fn(&State) -> bool| tasks.iter().filter(|t| of(&t.state)).count();
        let running = count(|s| matches!(s, State::Running | State::Pausing));
        let paused = count(|s| *s == State::Paused);
        let queued = count(|s| *s == State::Queued);
        let failed = count(|s| matches!(s, State::Failed(_)));
        Button::new("task-summary")
            .small()
            .ghost()
            .tooltip(i18n::TASKS)
            .child(
                div()
                    .text_color(rgb(if running + queued > 0 {
                        MINT
                    } else if failed > 0 {
                        0xff9f92
                    } else {
                        MUTED
                    }))
                    .child(i18n::task_summary(running, paused, queued, failed)),
            )
            .on_click(cx.listener(|app, _, window, cx| app.toggle_tasks(window, cx)))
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
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.tasks_top = !app.tasks_top;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("tasks-close")
                            .xsmall()
                            .label(i18n::CLOSE)
                            .on_click(
                                cx.listener(|app, _, window, cx| app.toggle_tasks(window, cx)),
                            ),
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
        let retry = matches!(task.state, State::Failed(_)) && self.can_retry(&task.work);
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
                        let work = task.work.clone();
                        row.child(
                            Button::new(("task-retry", id.get() as usize))
                                .xsmall()
                                .label(i18n::RETRY)
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.retry(work.clone(), window, cx)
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

    pub(super) fn can_retry(&self, work: &Work) -> bool {
        match work {
            Work::Search { .. } => self.discover.can_retry(work),
            Work::LoadVersions => self.versions.can_load(),
            Work::CheckVersion(_) => self.form.is_some() && self.versions.can_check(),
            Work::LoadLibrary(_) => matches!(self.library, LibraryState::Failed(_)),
            // Repeating these needs the current contents, so the user starts them again.
            Work::CreateInstance
            | Work::EditInstance(_)
            | Work::SelectInstance(_)
            | Work::ResolveInstance(_) => false,
            Work::Prepare { instance, .. } | Work::Game { instance, .. } => {
                self.job.is_none()
                    && self.form.is_none()
                    && self
                        .items
                        .iter()
                        .any(|i| i.id == *instance && i.config.playable())
            }
        }
    }

    fn retry(&mut self, work: Work, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_retry(&work) {
            return;
        }
        match work {
            Work::Search { .. } => self.retry_search(&work, cx),
            Work::LoadVersions => self.load_versions(Priority::Explicit, cx),
            Work::LoadLibrary(_) => self.load_library(window, cx),
            Work::CreateInstance
            | Work::EditInstance(_)
            | Work::SelectInstance(_)
            | Work::ResolveInstance(_) => {}
            Work::CheckVersion(id) => {
                self.discover.open = false;
                self.check_selection(id, window, cx);
            }
            Work::Prepare { instance, .. } | Work::Game { instance, .. } => {
                if let Some(item) = self.items.iter().find(|i| i.id == instance) {
                    self.start(item.clone(), cx);
                }
            }
        }
        cx.notify();
    }
}
