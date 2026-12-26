//! What the window shows about each Play, and what it asks before one.
use super::*;
use crate::closing::Dialog;
use gpui::Div;
use launcher_core::{config::Java, jvm::Crowd, runs::now};

enum About {
    /// With the Java that the instance had.
    Java(Mismatch, Option<Java>),
    /// With the Java that was already accepted for the same Play.
    Memory(Crowd, Option<Mismatch>),
}

pub(super) struct Question {
    by: Client,
    instance: i64,
    about: About,
    focused: bool,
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
        self.plays = plays;
        if changed.is_empty() {
            return;
        }
        self.tell(changed);
        let active: Vec<_> = self.active().map(|play| play.task).collect();
        self.started.retain(|(task, _)| active.contains(task));
        let known = |task: &TaskId| self.plays.iter().any(|play| play.task == *task);
        let asked = self.monitor.asked.iter().copied().filter(known).collect();
        self.monitor.asked = asked;
    }

    fn tell(&mut self, changed: Vec<Play>) {
        for play in changed {
            if play.progress == Progress::Running {
                self.monitor.opened(&play);
            }
            if let Progress::AskJava(mismatch) = play.progress {
                // Only whoever started the Play here is asked. The others see it in the list.
                let started = self.started.iter().find(|(task, _)| *task == play.task);
                if let Some(by) = started.map(|(_, by)| by.clone()) {
                    self.monitor.asked.push(play.task);
                    let java = self.item(play.instance);
                    let java = java.and_then(|item| item.config.overrides.java);
                    self.ask(by, play.instance, About::Java(mismatch, java));
                    self.need_window();
                }
            }
            if self.problem(&play).is_some() {
                self.monitor.missed = !self.monitor.open;
                self.need_window();
            }
        }
    }

    /// A reason or a question needs a window, unless the user canceled the work.
    fn need_window(&mut self) {
        if self.closing != Some(closing::Closing::Leaving { cancel: true }) {
            self.closing = None;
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

    pub(super) fn answer_java(
        &mut self,
        by: &Client,
        answer: JavaAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        if answer != JavaAnswer::Automatic {
            return self.answer_play(by, false, answer == JavaAnswer::Anyway, window, cx);
        }
        let question = self.take_question(by, false, true, window, cx)?;
        let done = self.play_automatic(by, question, window, cx);
        self.focus_question(window, cx);
        done
    }

    pub(super) fn answer_memory(
        &mut self,
        by: &Client,
        yes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        self.answer_play(by, true, yes, window, cx)
    }

    /// `memory` tells which question the answer is for.
    fn answer_play(
        &mut self,
        by: &Client,
        memory: bool,
        yes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        let question = self.take_question(by, memory, yes, window, cx)?;
        let done = match yes {
            true => self.go_on(by, question, cx),
            false => Ok(()),
        };
        self.focus_question(window, cx);
        done
    }

    fn take_question(
        &mut self,
        by: &Client,
        memory: bool,
        yes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Question, Refusal> {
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
        Ok(question)
    }

    /// Saves the instance without its own Java, and plays only if that worked.
    fn play_automatic(
        &mut self,
        by: &Client,
        question: Question,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        let item = self.item(question.instance);
        let item = item.ok_or(Refusal::MissingProject)?;
        let About::Java(_, asked) = question.about else {
            return Err(Refusal::Unavailable);
        };
        if item.config.overrides.java != asked {
            self.fail(i18n::STALE_INSTANCE.into());
            return Ok(());
        }
        let mut draft = Draft {
            name: item.name.clone(),
            account: item.account,
            place: None,
            config: item.config.clone(),
        };
        draft.config.overrides.java = None;
        let pending = match by.edit_instance(item.target(), draft) {
            Ok(pending) => pending,
            Err(refusal) => {
                self.fail(refusal.message().into());
                return Err(refusal);
            }
        };
        let by = by.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = pending.reply.await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.sync();
                app.refresh_screen(window, cx);
                match result {
                    Ok(item) => {
                        app.confirm(i18n::automatic_java(&item.name), cx);
                        let _ = app.start_with(&by, &item, None, cx);
                        app.focus_question(window, cx);
                    }
                    Err(stop) => app.fail(stop.message()),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    fn go_on(&mut self, by: &Client, question: Question, cx: &mut Context<Self>) -> Done {
        let item = self.item(question.instance);
        let item = item.ok_or(Refusal::MissingProject)?;
        let java = match question.about {
            About::Java(mismatch, _) => Some(mismatch),
            About::Memory(_, java) => {
                by.accept_memory()?;
                java
            }
        };
        self.start_with(by, &item, java, cx)
    }

    pub(super) fn play_dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let question = self.questions.front()?;
        let name = self.name(question.instance);
        let (title, text) = match &question.about {
            About::Java(Mismatch { needed, found }, _) => {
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
        let action = move |yes| match memory {
            true => WindowAction::AnswerMemory(yes),
            false if yes => WindowAction::AnswerJava(JavaAnswer::Anyway),
            false => WindowAction::AnswerJava(JavaAnswer::Back),
        };
        let automatic = match question.about {
            About::Java(asked, _) => Some(i18n::use_java(asked.needed)),
            About::Memory(..) => None,
        };
        let mut answer = |id: &'static str, kind, label: String, action: WindowAction| {
            button(id, kind, false, window, cx)
                .label(label)
                .on_click(cx.listener(move |app, _, w, cx| app.act(action.clone(), w, cx)))
        };
        let id = if memory { "play-memory" } else { "play-java" };
        let back = if memory { i18n::CANCEL } else { i18n::GO_BACK };
        let mut content = Dialog::new(id, title)
            .text(text)
            .back(action(false))
            .answer(answer(
                "play-cancel",
                Kind::Plain,
                back.into(),
                action(false),
            ));
        if let Some(label) = automatic {
            let action = WindowAction::AnswerJava(JavaAnswer::Automatic);
            content = content.answer(answer("play-automatic", Kind::Quiet, label, action));
        }
        let anyway = i18n::PLAY_ANYWAY.into();
        let content = content.answer(answer("play-anyway", Kind::Main, anyway, action(true)));
        Some(self.dialog(content, cx))
    }
}
