use super::*;
use gpui::Div;
use launcher_core::config::Overrides;

/// Where to go once the unsaved change is answered.
pub(super) struct Leaving {
    by: Client,
    to: WindowAction,
}

impl Form {
    /// The instance screen has something to save.
    pub fn changed(&self, cx: &gpui::App) -> bool {
        self.item.as_ref().is_some_and(|item| {
            self.name.read(cx).value() != item.name
                || self.account != item.account
                || self.jvm_changed(&item.config.overrides, cx)
                || self.java.read(cx).as_ref().map(Option::as_ref)
                    != Ok(item.config.overrides.own_java())
        })
    }

    fn jvm_changed(&self, own: &Overrides, cx: &gpui::App) -> bool {
        let memory = match own.memory() {
            Some(memory) => !self.own_memory || self.jvm.memory(cx) != Ok(memory),
            None => self.own_memory,
        };
        let options = match &own.jvm_args {
            Some(options) => !self.own_options || self.jvm.options(cx).as_ref() != Ok(options),
            None => self.own_options,
        };
        memory || options
    }

    /// The configuration with the own values as typed.
    pub fn read_config(&self, cx: &gpui::App) -> Result<Configuration, &'static str> {
        let mut config = self.config.clone();
        let memory = self.own_memory.then(|| self.jvm.memory(cx));
        config.overrides.set_memory(memory.transpose()?);
        let options = self.own_options.then(|| self.jvm.options(cx));
        config.overrides.jvm_args = options.transpose()?;
        let java = self.java.read(cx)?;
        if java.as_ref() != config.overrides.own_java() {
            config.overrides.java = java;
        }
        Ok(config)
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

impl Launcher {
    pub(super) fn unsaved(&self, id: i64, cx: &gpui::App) -> bool {
        self.form.as_ref().is_some_and(|form| {
            form.item.as_ref().is_some_and(|item| item.id == id) && !form.untouched(cx)
        })
    }

    pub(super) fn asks_to_leave(&self) -> bool {
        let saving = match self.settings.open {
            true => self.settings.saving,
            false => self.form.as_ref().is_none_or(|form| form.saving),
        };
        self.leaving.is_some() && !saving
    }

    /// Own values as saved, and the ones in use for a group that follows the default.
    pub(super) fn fill_jvm(
        &mut self,
        item: &Instance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let values = self.settings.values().with(&item.config.overrides);
        let Some(form) = &mut self.form else { return };
        form.own_memory = item.config.overrides.memory().is_some();
        form.own_options = item.config.overrides.jvm_args.is_some();
        form.jvm.fill(&values, window, cx);
    }

    /// Starts from the values in use, so turning it off and on again changes nothing.
    pub(super) fn set_own(
        &mut self,
        memory: bool,
        own: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let defaults = self.settings.values();
        let Some(form) = &mut self.form else { return };
        let Some(item) = &form.item else { return };
        let values = defaults.with(&item.config.overrides);
        if memory && form.own_memory != own {
            form.own_memory = own;
            form.jvm.fill_memory(values.memory, window, cx);
        } else if !memory && form.own_options != own {
            form.own_options = own;
            form.jvm.fill_options(&values.options, window, cx);
        }
    }

    fn fill(&mut self, item: Instance, window: &mut Window, cx: &mut Context<Self>) {
        self.fill_jvm(&item, window, cx);
        self.fill_java(&item, window, cx);
        let Some(form) = &mut self.form else { return };
        actions::set_text(&form.name, item.name.clone(), window, cx);
        form.account = item.account;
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
        self.refresh_settings(window, cx);
        // Its end leaves the screen.
        if self.deleting.as_ref().is_some_and(|asked| asked.saving) {
            return;
        }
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
        if self.settings.open {
            if self.settings.untouched(cx) {
                return Ok(false);
            }
            self.settings_for(by, cx)?;
        } else {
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
        let settings = self.settings.open;
        if settings {
            self.settings_for(by, cx)?;
        } else {
            self.form_for(by, cx)?;
        }
        match answer {
            LeaveAnswer::Save if settings => self.save_settings(by, window, cx)?,
            LeaveAnswer::Save => self.submit(by, window, cx)?,
            LeaveAnswer::Discard if settings => {
                self.restore_settings(window, cx);
                self.finish_leaving(window, cx);
            }
            LeaveAnswer::Discard => {
                self.restore_screen(window, cx);
                self.finish_leaving(window, cx);
            }
            LeaveAnswer::Back => self.leaving = None,
        }
        self.focus.focus(window, cx);
        Ok(())
    }

    pub(super) fn finish_leaving(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let (off, text) = if self.settings.open {
            (self.settings.stale, i18n::UNSAVED_SETTINGS.into())
        } else {
            let form = self.form.as_ref()?;
            let item = form.item.as_ref()?;
            let off = form.stale || self.in_use(item.id);
            (off, i18n::unsaved_text(&item.name))
        };
        let answer = |id: &'static str, label, answer, cx: &mut Context<Self>| {
            Button::new(id).label(label).on_click(
                cx.listener(move |app, _, w, cx| app.act(WindowAction::AnswerLeave(answer), w, cx)),
            )
        };
        let content = v_flex()
            .child(heading(i18n::UNSAVED_TITLE))
            .child(div().text_color(rgb(MUTED)).child(text))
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
        let (used, changed) = (self.in_use(item.id), form.changed(cx));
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
                    .child(muted(i18n::instance_heading(item.config.label())))
                    .child(muted(self.played(item.id))),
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
                            .child(section().child(self.account_field(form, off, cx)))
                            .child(self.java_section(form, item, off, cx))
                            .children(self.jvm_sections(form, item, off, cx))
                            .child(section().child(self.folder_section(item, form.saving, cx)))
                            .child(section().child(self.delete_section(item, off, cx))),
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
