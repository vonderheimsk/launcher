//! What the window shows about each Play, and what it asks before one.
use super::*;
use gpui::Div;
use launcher_core::{jvm::Crowd, runs::now};

enum About {
    Java(Mismatch),
    /// With the Java that was already accepted for the same Play.
    Memory(Crowd, Option<Mismatch>),
}

pub(super) struct Question {
    by: Client,
    instance: i64,
    about: About,
    focused: bool,
}

fn text(play: &Play) -> String {
    match play.progress {
        Progress::Preparing(label, n, total) => i18n::progress(label, n, total),
        Progress::Running => i18n::GAME_RUNNING.into(),
        _ => String::new(),
    }
}

impl Launcher {
    pub(super) fn active(&self) -> impl DoubleEndedIterator<Item = &Play> {
        self.plays.iter().filter(|play| play.active())
    }

    pub(super) fn active_play(&self, instance: i64) -> Option<&Play> {
        self.active().find(|play| play.instance == instance)
    }

    pub(super) fn in_use(&self, instance: i64) -> bool {
        self.active_play(instance).is_some()
    }

    /// Set while the preparation is pausing or paused.
    pub(super) fn hold(&self, task: TaskId) -> Option<&'static str> {
        let tasks = self.client.tasks();
        tasks::held(&tasks.iter().find(|shown| shown.id == task)?.state)
    }

    fn name(&self, instance: i64) -> String {
        self.item(instance).map_or(String::new(), |item| item.name)
    }

    pub(super) fn sync_plays(&mut self) {
        let plays = self.client.plays();
        let changed = plays.iter().filter(|play| !self.plays.contains(play));
        let changed: Vec<_> = changed.cloned().collect();
        let known = |play: &Play| self.plays.iter().any(|old| old.attempt == play.attempt);
        if changed.iter().any(|play| !known(play)) {
            self.stuck = false;
        }
        self.plays = plays;
        let last = self.active().next_back().cloned();
        self.job = last.as_ref().map(|play| play.task);
        self.running = last.is_some_and(|play| play.progress == Progress::Running);
        self.held = self.job.and_then(|job| self.hold(job));
        if changed.is_empty() {
            return;
        }
        self.tell(changed);
        let active: Vec<_> = self.active().map(|play| play.task).collect();
        self.started.retain(|(task, _)| active.contains(task));
    }

    /// The bar follows the last one that started. A reason to stop stays over its progress.
    fn tell(&mut self, changed: Vec<Play>) {
        let (mut failed, mut reasons, mut ended) = (false, vec![], "");
        for play in changed {
            if let Some(reason) = play.unrecorded.as_ref().filter(|_| !play.active()) {
                failed = true;
                reasons.push((play.instance, i18n::unrecorded(reason)));
            }
            match play.progress {
                Progress::Finished => ended = i18n::GAME_CLOSED,
                Progress::Canceled => ended = i18n::SETUP_CANCELED_RESUME,
                Progress::Failed(reason) => {
                    failed = true;
                    reasons.push((play.instance, reason));
                }
                Progress::AskJava(mismatch) => {
                    // Only whoever started the Play here is asked. For the others it is a message.
                    let started = self.started.iter().find(|(task, _)| *task == play.task);
                    match started.map(|(_, by)| by.clone()) {
                        Some(by) => self.ask(by, play.instance, About::Java(mismatch)),
                        None => reasons.push((play.instance, mismatch.message())),
                    }
                    self.need_window();
                }
                Progress::Preparing(..) | Progress::Running => {}
            }
        }
        if reasons.is_empty() {
            if !self.stuck {
                self.clear_message();
                if self.job.is_none() {
                    self.message = ended.into();
                }
            }
            return;
        }
        let named = self.job.is_some() || reasons.len() > 1;
        let lines = reasons.into_iter().map(|(id, reason)| match named {
            true => i18n::about(&self.name(id), &reason),
            false => reason,
        });
        self.message = lines.collect::<Vec<_>>().join("\n");
        self.error = failed;
        self.stuck = true;
        self.need_window();
    }

    /// A reason or a question needs a window, unless the user canceled the work.
    fn need_window(&mut self) {
        if self.closing != Some(closing::Closing::Leaving { cancel: true }) {
            self.closing = None;
        }
    }

    /// Goes back to the progress of the last active Play, if there is one.
    pub(super) fn clear_message(&mut self) {
        self.error = false;
        self.stuck = false;
        let progress = self.active().next_back().map(text);
        self.message = progress.unwrap_or_default();
    }

    pub(super) fn notice(&self) -> String {
        let last = self.active().next_back();
        let Some(play) = last.filter(|_| !self.error && !self.stuck) else {
            return self.message.clone();
        };
        let text = match self.held {
            Some(held) => i18n::held(held, &self.message),
            None => self.message.clone(),
        };
        match self.active().count() {
            1 => text,
            _ => i18n::about(&self.name(play.instance), &text),
        }
    }

    /// When it was played last, and for how long in total.
    pub(super) fn played(&self, instance: i64) -> String {
        let play = self.active_play(instance);
        if play.is_some_and(|play| play.progress == Progress::Running) {
            return i18n::IN_GAME.into();
        }
        let runs = self.client.runs(instance).unwrap_or_default();
        match runs.last_played() {
            Some(last) => i18n::played(now() - last, runs.total_seconds()),
            None => i18n::NEVER_PLAYED.into(),
        }
    }

    pub(super) fn status(&self) -> String {
        let (all, games) = (
            self.active().count(),
            self.active()
                .filter(|play| play.progress == Progress::Running)
                .count(),
        );
        match (all, games) {
            (0, _) => i18n::IDLE.into(),
            (1, 1) => i18n::IN_GAME.into(),
            (1, _) => self.held.unwrap_or(i18n::PREPARING).into(),
            _ => i18n::active(all - games, games),
        }
    }

    pub(super) fn start(&mut self, by: &Client, item: &Instance, cx: &mut Context<Self>) -> Done {
        if self.asks() {
            return Err(Refusal::Unavailable);
        }
        self.start_with(by, item, None, cx)
    }

    fn start_with(
        &mut self,
        by: &Client,
        item: &Instance,
        accepted: Option<Mismatch>,
        cx: &mut Context<Self>,
    ) -> Done {
        if self.in_use(item.id) || self.unsaved(item.id, cx) {
            return Err(Refusal::Unavailable);
        }
        cx.notify();
        let started = match accepted {
            Some(accepted) => by.play_anyway(item.target(), accepted, |_| {}),
            None => by.play(item.target(), |_| {}),
        };
        match started {
            Ok(task) => {
                self.started.push((task, by.clone()));
                self.sync();
                Ok(())
            }
            Err(Refusal::Memory(crowd)) => {
                self.ask(by.clone(), item.id, About::Memory(crowd, accepted));
                Ok(())
            }
            Err(refusal) => {
                self.fail(refusal.message().into());
                Err(refusal)
            }
        }
    }

    /// One question at a time. The others wait.
    fn ask(&mut self, by: Client, instance: i64, about: About) {
        self.questions.push_back(Question {
            by,
            instance,
            about,
            focused: false,
        });
    }

    pub(super) fn asks(&self) -> bool {
        !self.questions.is_empty()
    }

    pub(super) fn asks_memory(&self) -> bool {
        let question = self.questions.front();
        question.is_some_and(|question| matches!(question.about, About::Memory(..)))
    }

    pub(super) fn focus_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.questions.front_mut();
        if let Some(question) = question.filter(|question| !question.focused) {
            question.focused = true;
            self.close_focus.focus(window, cx);
        }
    }

    /// `memory` tells which question the answer is for.
    pub(super) fn answer_play(
        &mut self,
        by: &Client,
        memory: bool,
        yes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        if self.asks_memory() != memory {
            return Err(Refusal::Unavailable);
        }
        let question = self.questions.front().ok_or(Refusal::Unavailable)?;
        if !by.owner() && by.id() != question.by.id() {
            return Err(Refusal::FormInUse);
        }
        if yes && !by.has(Permission::Instance(question.instance)) {
            return Err(Refusal::Denied);
        }
        let question = self.questions.pop_front().ok_or(Refusal::Unavailable)?;
        self.focus.focus(window, cx);
        let done = match yes {
            true => self.go_on(by, question, cx),
            false => Ok(()),
        };
        self.focus_question(window, cx);
        done
    }

    fn go_on(&mut self, by: &Client, question: Question, cx: &mut Context<Self>) -> Done {
        let item = self.item(question.instance);
        let item = item.ok_or(Refusal::MissingProject)?;
        let java = match question.about {
            About::Java(mismatch) => Some(mismatch),
            About::Memory(_, java) => {
                by.accept_memory()?;
                java
            }
        };
        self.start_with(by, &item, java, cx)
    }

    pub(super) fn play_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let question = self.questions.front()?;
        let name = self.name(question.instance);
        let (title, text) = match &question.about {
            About::Java(Mismatch { needed, found }) => {
                (i18n::JAVA_TITLE, i18n::java_question(&name, needed, found))
            }
            About::Memory(crowd, _) => {
                let mut others = self.active().map(|play| self.name(play.instance));
                let other = others.next().filter(|_| crowd.active == 1);
                let text = i18n::memory_question(&name, other.as_deref(), crowd);
                (i18n::MEMORY_TITLE, text)
            }
        };
        let memory = self.asks_memory();
        let answer = |id: &'static str, label, yes, cx: &mut Context<Self>| {
            let action = match memory {
                true => WindowAction::AnswerMemory(yes),
                false => WindowAction::AnswerJava(yes),
            };
            Button::new(id)
                .label(label)
                .on_click(cx.listener(move |app, _, w, cx| app.act(action.clone(), w, cx)))
        };
        let content = v_flex()
            .child(heading(title))
            .child(div().text_color(rgb(MUTED)).child(text))
            .child(
                v_flex()
                    .gap_2()
                    .child(answer("play-anyway", i18n::PLAY_ANYWAY, true, cx).primary())
                    .child(answer("play-cancel", i18n::CANCEL, false, cx)),
            );
        Some(self.dialog(content))
    }
}
