use super::*;
use gpui::Div;

/// Where to go once the unsaved change is answered.
pub(super) struct Leaving {
    by: Client,
    to: WindowAction,
}

impl Form {
    /// The instance screen has something to save.
    pub fn changed(&self, cx: &gpui::App) -> bool {
        self.item.as_ref().is_some_and(|item| {
            self.name.read(cx).value() != item.name || self.player.read(cx).value() != item.player
        })
    }

    pub fn untouched(&self, cx: &gpui::App) -> bool {
        self.item.is_some() && !self.saving && !self.changed(cx)
    }

    /// Without a change the instance screen belongs to nobody.
    pub fn release(&mut self, cx: &gpui::App) {
        if self.untouched(cx) {
            self.starter = None;
        }
    }
}

pub(super) fn name_field(form: &Form, off: bool) -> Div {
    v_flex()
        .gap_1()
        .child(i18n::INSTANCE_NAME)
        .child(Input::new(&form.name).disabled(off))
}

pub(super) fn player_field(form: &Form, off: bool) -> Div {
    v_flex()
        .gap_1()
        .child(i18n::LOCAL_PROFILE)
        .child(Input::new(&form.player).disabled(off))
        .child(muted(i18n::NICKNAME_HINT))
}

impl Launcher {
    pub(super) fn unsaved(&self, id: i64, cx: &gpui::App) -> bool {
        self.form.as_ref().is_some_and(|form| {
            form.item.as_ref().is_some_and(|item| item.id == id) && !form.untouched(cx)
        })
    }

    pub(super) fn asks_to_leave(&self) -> bool {
        self.leaving.is_some() && self.form.as_ref().is_some_and(|form| !form.saving)
    }

    fn fill(&mut self, item: Instance, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.form else { return };
        actions::set_text(&form.name, item.name.clone(), window, cx);
        actions::set_text(&form.player, item.player.clone(), window, cx);
        form.config = item.config.clone();
        form.item = Some(item);
        form.starter = None;
        form.refused = None;
        form.stale = false;
        form.saving = false;
        cx.notify();
    }

    /// Shows the current version, without what was typed.
    pub(super) fn restore_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.form.as_ref().and_then(|form| form.item.as_ref());
        let Some(id) = shown.map(|item| item.id) else {
            return;
        };
        if let Some(item) = self.item(id) {
            return self.fill(item, window, cx);
        }
        self.form = None;
        if self.items.is_empty() {
            self.edit(None, None, window, cx);
        }
        self.fail(i18n::INSTANCE_MISSING.into());
        cx.notify();
    }

    /// Follows changes made elsewhere while nothing is typed here.
    pub(super) fn refresh_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = self.form.as_ref().filter(|form| form.untouched(cx));
        let Some(item) = form.and_then(|form| form.item.as_ref()) else {
            return;
        };
        if self.item(item.id).as_ref() != Some(item) {
            self.restore_screen(window, cx);
        }
    }

    pub(super) fn saved(&mut self, item: Instance, window: &mut Window, cx: &mut Context<Self>) {
        self.fill(item, window, cx);
        self.refresh_screen(window, cx);
        self.finish_leaving(window, cx);
    }

    /// True when the action has to wait for the answer.
    pub(super) fn ask_to_leave(
        &mut self,
        by: &Client,
        to: WindowAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, Refusal> {
        let Some(form) = self.form.as_ref().filter(|form| form.item.is_some()) else {
            return Ok(false);
        };
        if form.untouched(cx) {
            return Ok(false);
        }
        self.guard_form(by, cx)?;
        if form.saving {
            return Err(Refusal::Unavailable);
        }
        let by = by.clone();
        self.leaving = Some(Leaving { by, to });
        self.close_focus.focus(window, cx);
        Ok(true)
    }

    pub(super) fn answer_leave(
        &mut self,
        by: &Client,
        answer: LeaveAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        if self.leaving.is_none() {
            return Err(Refusal::Unavailable);
        }
        self.form_for(by, cx)?;
        match answer {
            LeaveAnswer::Save => self.submit(by, window, cx)?,
            LeaveAnswer::Discard => {
                self.restore_screen(window, cx);
                self.finish_leaving(window, cx);
            }
            LeaveAnswer::Back => self.leaving = None,
        }
        self.focus.focus(window, cx);
        Ok(())
    }

    fn finish_leaving(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Leaving { by, to }) = self.leaving.take() else {
            return;
        };
        let done = by
            .order(to)
            .run(|by, action| self.perform(by, action, window, cx));
        if let Err(refusal) = done
            && by.owner()
        {
            self.fail(refusal.message().into());
        }
    }

    pub(super) fn leave_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.asks_to_leave() {
            return None;
        }
        let form = self.form.as_ref()?;
        let item = form.item.as_ref()?;
        let answer = |id: &'static str, label, answer, cx: &mut Context<Self>| {
            Button::new(id).label(label).on_click(
                cx.listener(move |app, _, w, cx| app.act(WindowAction::AnswerLeave(answer), w, cx)),
            )
        };
        let off = form.stale || self.playing == Some(item.id);
        let content = v_flex()
            .child(heading(i18n::UNSAVED_TITLE))
            .child(
                div()
                    .text_color(rgb(MUTED))
                    .child(i18n::unsaved_text(&item.name)),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        answer("leave-save", i18n::SAVE_NOW, LeaveAnswer::Save, cx)
                            .primary()
                            .disabled(off),
                    )
                    .child(answer(
                        "leave-discard",
                        i18n::DISCARD,
                        LeaveAnswer::Discard,
                        cx,
                    ))
                    .child(answer("leave-back", i18n::GO_BACK, LeaveAnswer::Back, cx)),
            );
        Some(self.dialog(content))
    }

    pub(super) fn instance_screen(
        &self,
        form: &Form,
        item: &Instance,
        cx: &mut Context<Self>,
    ) -> Div {
        let (used, changed) = (self.playing == Some(item.id), form.changed(cx));
        let off = form.saving || used;
        let section = || {
            v_flex()
                .p_4()
                .gap_3()
                .bg(rgb(PANEL))
                .border_1()
                .border_color(rgb(LINE))
                .rounded_xl()
        };
        let top = h_flex()
            .gap_4()
            .child(home::art(item).size(px(72.)).flex_shrink_0())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(23.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(item.name.clone()),
                    )
                    .child(muted(i18n::instance_heading(item.config.label()))),
            )
            .child(
                self.play_button(item, "start", cx)
                    .min_w(px(100.))
                    .flex_shrink_0(),
            );
        let buttons = h_flex()
            .gap_2()
            .child(
                Button::new("save")
                    .primary()
                    .disabled(off || form.stale || !changed)
                    .label(if form.saving {
                        i18n::SAVING
                    } else {
                        i18n::SAVE
                    })
                    .on_click(cx.listener(|app, _, w, cx| app.save(w, cx))),
            )
            .when(changed && !form.saving && !form.stale, |row| {
                row.child(Button::new("discard").label(i18n::DISCARD).on_click(
                    cx.listener(|app, _, w, cx| app.act(WindowAction::DiscardDraft, w, cx)),
                ))
            })
            .when(form.stale, |row| {
                row.child(Button::new("reload").label(i18n::RELOAD).on_click(
                    cx.listener(|app, _, w, cx| app.act(WindowAction::ReloadDraft, w, cx)),
                ))
            })
            .when(changed && !used, |row| row.child(muted(i18n::SAVE_TO_PLAY)));
        let page = || v_flex().w_full().max_w(px(840.)).mx_auto().gap_3();
        // The buttons and the reason stay in sight in a small window.
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .id("instance-screen")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        page()
                            .pt_4()
                            .child(h_flex().child(
                                Button::new("back").ghost().label(i18n::BACK).on_click(
                                    cx.listener(|app, _, w, cx| {
                                        app.act(WindowAction::Show(View::Home), w, cx)
                                    }),
                                ),
                            ))
                            .child(section().child(top))
                            .when(used, |el| el.child(muted(i18n::INSTANCE_IN_USE)))
                            .child(section().child(name_field(form, off)))
                            .child(section().child(player_field(form, off))),
                    ),
            )
            .child(
                page()
                    .flex_shrink_0()
                    .py_3()
                    .when_some(form.refused.clone(), |el, reason| {
                        el.child(div().text_color(rgb(0xff9f92)).child(reason))
                    })
                    .child(buttons),
            )
    }
}
