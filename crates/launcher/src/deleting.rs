//! The folder of the instance on screen, and the question before deleting it.
use super::*;
use gpui::Div;
use launcher_core::library::Contents;

/// What is deleted is what was shown.
pub(super) struct Question {
    by: ClientId,
    item: Instance,
    /// `None` until they are counted.
    contents: Option<Contents>,
    pub saving: bool,
    refused: Option<String>,
    cancel: FocusHandle,
}

impl Launcher {
    /// The instance on its screen, if nobody else is changing it.
    fn shown(&self, by: &Client, id: i64, cx: &gpui::App) -> Result<&Instance, Refusal> {
        let form = self.form.as_ref().filter(|_| self.at_home());
        let form = form.ok_or(Refusal::Unavailable)?;
        let item = form.item.as_ref().filter(|item| item.id == id);
        let item = item.ok_or(Refusal::Unavailable)?;
        self.guard_form(by, cx)?;
        match form.saving {
            true => Err(Refusal::Unavailable),
            false => Ok(item),
        }
    }

    pub(super) fn open_folder(
        &mut self,
        by: &Client,
        id: i64,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Done {
        self.shown(by, id, cx)?;
        let pending = by.open_folder(id)?;
        cx.spawn_in(window, async move |this, cx| {
            if let Err(stop) = pending.reply.await {
                let _ = this.update(cx, |app, cx| {
                    app.refuse(stop.message());
                    cx.notify();
                });
            }
        })
        .detach();
        Ok(())
    }

    pub(super) fn ask_delete(
        &mut self,
        by: &Client,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        self.shown(by, id, cx)?;
        if self.in_use(id) {
            return Err(Refusal::InUse);
        }
        let item = self.item(id).ok_or(Refusal::MissingProject)?;
        let pending = by.instance_contents(id)?;
        let cancel = cx.focus_handle();
        cancel.focus(window, cx);
        self.deleting = Some(Question {
            by: by.id(),
            item,
            contents: None,
            saving: false,
            refused: None,
            cancel,
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = pending.reply.await;
            let _ = this.update(cx, |app, cx| {
                let question = app.deleting.as_mut();
                if let Some(question) = question.filter(|question| question.item.id == id) {
                    match result {
                        Ok(contents) => question.contents = Some(contents),
                        Err(stop) => question.refused = Some(stop.message()),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        Ok(())
    }

    /// Another client cannot answer or drop the question of someone else.
    pub(super) fn guard_deletion(&self, by: &Client) -> Done {
        let question = self.deleting.as_ref();
        match question.is_some_and(|question| !by.owner() && question.by != by.id()) {
            true => Err(Refusal::FormInUse),
            false => Ok(()),
        }
    }

    pub(super) fn answer_delete(
        &mut self,
        by: &Client,
        yes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        self.guard_deletion(by)?;
        let now = |id| self.items.iter().find(|item| item.id == id).cloned();
        let now = self
            .deleting
            .as_ref()
            .and_then(|question| now(question.item.id));
        let question = self.deleting.as_mut().filter(|question| !question.saving);
        let question = question.ok_or(Refusal::Unavailable)?;
        if !yes {
            self.end_deletion(window, cx);
            return Ok(());
        }
        if question.contents.is_none() {
            return Err(Refusal::Unavailable);
        }
        let now = now.ok_or(Refusal::MissingProject)?;
        if now != question.item {
            question.item = now;
            question.refused = Some(i18n::STALE_INSTANCE.into());
            return Err(Refusal::Unavailable);
        }
        let pending = match by.delete_instance(now.target()) {
            Ok(pending) => pending,
            Err(refusal) => {
                question.refused = Some(refusal.message().into());
                return Err(refusal);
            }
        };
        question.saving = true;
        question.refused = None;
        cx.spawn_in(window, async move |this, cx| {
            let result = pending.reply.await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.sync();
                match result {
                    Ok(()) => app.deleted(now, window, cx),
                    Err(stop) => {
                        if let Some(question) = &mut app.deleting {
                            question.saving = false;
                            question.refused = Some(stop.message());
                        }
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

    fn deleted(&mut self, item: Instance, window: &mut Window, cx: &mut Context<Self>) {
        self.end_deletion(window, cx);
        self.form = None;
        if self.items.is_empty() {
            self.edit(None, None, window, cx);
        }
        self.clear_message();
        self.message = i18n::deleted(&item.name);
        // Over the progress of the others, until another screen opens.
        self.stuck = self.job.is_some();
    }

    pub(super) fn end_deletion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.deleting.take().is_some() {
            self.focus.focus(window, cx);
        }
    }

    /// The question ends when someone else deleted the instance.
    pub(super) fn update_deletion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.deleting.as_ref().filter(|question| !question.saving);
        if question.is_some_and(|question| self.item(question.item.id).is_none()) {
            self.end_deletion(window, cx);
        }
    }

    pub(super) fn folder_section(
        &self,
        item: &Instance,
        saving: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = item.id;
        row(i18n::FOLDER_HINT).child(
            Button::new("open-folder")
                .label(i18n::OPEN_FOLDER)
                .disabled(saving)
                .on_click(
                    cx.listener(move |app, _, w, cx| app.act(WindowAction::OpenFolder(id), w, cx)),
                ),
        )
    }

    pub(super) fn delete_section(&self, item: &Instance, off: bool, cx: &mut Context<Self>) -> Div {
        let id = item.id;
        let hint = match self.in_use(id) {
            true => i18n::INSTANCE_IN_USE,
            false => i18n::DELETE_HINT,
        };
        row(hint).child(
            Button::new("delete-instance")
                .label(i18n::DELETE_INSTANCE)
                .disabled(off)
                .on_click(
                    cx.listener(move |app, _, w, cx| app.act(WindowAction::AskDelete(id), w, cx)),
                ),
        )
    }

    pub(super) fn delete_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let question = self.deleting.as_ref()?;
        let text = question.contents.map(i18n::delete_text);
        let text = match &question.refused {
            Some(_) if question.contents.is_none() => String::new(),
            _ => text.unwrap_or(i18n::DELETE_CHECKING.into()),
        };
        let unsaved = self.unsaved(question.item.id, cx);
        let answer = |id: &'static str, label, yes, cx: &mut Context<Self>| {
            Button::new(id).label(label).on_click(
                cx.listener(move |app, _, w, cx| app.act(WindowAction::AnswerDelete(yes), w, cx)),
            )
        };
        let label = match question.saving {
            true => i18n::DELETING,
            false => i18n::DELETE_INSTANCE,
        };
        let content = v_flex()
            .child(heading(i18n::delete_title(&question.item.name)))
            .child(div().text_color(rgb(MUTED)).child(text))
            .when(unsaved, |el| el.child(i18n::DELETE_UNSAVED))
            .when_some(question.refused.clone(), |el, reason| {
                el.child(div().text_color(rgb(0xff9f92)).child(reason))
            })
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        answer("delete-cancel", i18n::CANCEL, false, cx)
                            .track_focus(&question.cancel)
                            .disabled(question.saving),
                    )
                    .child(
                        answer("delete-confirm", label, true, cx)
                            .danger()
                            .disabled(question.saving || question.contents.is_none()),
                    ),
            );
        Some(self.dialog(content))
    }

    #[cfg(test)]
    pub(super) fn describe_deletion(&self) -> String {
        let question = self.deleting.as_ref();
        let question = question.map(|q| (q.item.id, q.contents, q.saving, &q.refused));
        format!("{question:?}")
    }
}

fn row(hint: &'static str) -> Div {
    h_flex()
        .gap_4()
        .justify_between()
        .child(div().flex_1().min_w_0().child(muted(hint)))
}
