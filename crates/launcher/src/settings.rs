use super::*;
use gpui::Div;
use gpui_component::Sizable;
use launcher_core::{
    coordinator::{JvmField, Permission},
    jvm::{self, Conflict, JvmSettings, Memory, Settings},
};

const AMBER: u32 = 0xf2c46d;

/// Memory and JVM options as typed, for the defaults or for one instance.
pub(super) struct Fields {
    min: Entity<InputState>,
    max: Entity<InputState>,
    options: Entity<InputState>,
}

impl Fields {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Launcher>,
        typed: fn(&mut Launcher, &mut Context<Launcher>),
    ) -> Self {
        let mut field = |hint: &'static str| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
            cx.subscribe(&input, move |app, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    typed(app, cx);
                    cx.notify();
                }
            })
            .detach();
            input
        };
        Self {
            min: field(i18n::JAVA_DECIDES),
            max: field(""),
            options: field(i18n::NO_JVM_OPTIONS),
        }
    }

    pub fn fill_memory(&self, memory: Memory, window: &mut Window, cx: &mut Context<Launcher>) {
        let min = memory.min_mib.map(|min| min.to_string());
        actions::set_text(&self.min, min.unwrap_or_default(), window, cx);
        actions::set_text(&self.max, memory.max_mib.to_string(), window, cx);
    }

    pub fn fill_options(
        &self,
        options: &[String],
        window: &mut Window,
        cx: &mut Context<Launcher>,
    ) {
        actions::set_text(&self.options, jvm::render(options), window, cx);
    }

    pub fn fill(&self, values: &JvmSettings, window: &mut Window, cx: &mut Context<Launcher>) {
        self.fill_memory(values.memory, window, cx);
        self.fill_options(&values.options, window, cx);
    }

    pub fn set(&self, field: JvmField, window: &mut Window, cx: &mut Context<Launcher>) {
        let (input, text) = match field {
            JvmField::Minimum(text) => (&self.min, text),
            JvmField::Maximum(text) => (&self.max, text),
            JvmField::Options(text) => (&self.options, text),
        };
        actions::set_text(input, text, window, cx);
    }

    pub fn memory(&self, cx: &gpui::App) -> Result<Memory, &'static str> {
        Memory::read(&self.min.read(cx).value(), &self.max.read(cx).value())
    }

    pub fn options(&self, cx: &gpui::App) -> Result<Vec<String>, &'static str> {
        jvm::parse(&self.options.read(cx).value())
    }

    fn read(&self, cx: &gpui::App) -> Result<JvmSettings, &'static str> {
        Ok(JvmSettings {
            memory: self.memory(cx)?,
            options: self.options(cx)?,
        })
    }

    fn memory_inputs(&self, off: bool) -> Div {
        let input = |label, state| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(muted(label))
                .child(Input::new(state).aria_label(label).disabled(off))
        };
        h_flex()
            .gap_3()
            .child(input(i18n::MIN_MEMORY, &self.min))
            .child(input(i18n::MAX_MEMORY, &self.max))
    }

    fn options_input(&self, off: bool) -> Div {
        let input = Input::new(&self.options).aria_label(i18n::JVM_OPTIONS);
        v_flex()
            .gap_1()
            .child(input.disabled(off))
            .child(muted(i18n::JVM_OPTIONS_HINT))
    }

    #[cfg(test)]
    pub fn describe(&self, cx: &gpui::App) -> String {
        let text = |input: &Entity<InputState>| input.read(cx).value();
        let (min, max, options) = (text(&self.min), text(&self.max), text(&self.options));
        format!("{min}/{max}/{options}")
    }

    #[cfg(test)]
    pub fn focus_maximum(&self, window: &mut Window, cx: &mut Context<Launcher>) {
        self.max.update(cx, |input, cx| input.focus(window, cx));
    }
}

pub(super) struct Screen {
    pub open: bool,
    /// As last read. `None` before the library opens.
    pub current: Option<Settings>,
    /// What the fields started from.
    seen: Option<Settings>,
    pub fields: Fields,
    /// Who made the unsaved change.
    starter: Option<ClientId>,
    pub saving: bool,
    pub stale: bool,
    /// Why the last save failed, until a field changes.
    refused: Option<String>,
    pc_memory: Option<u32>,
}

impl Screen {
    pub fn new(window: &mut Window, cx: &mut Context<Launcher>) -> Self {
        Self {
            open: false,
            current: None,
            seen: None,
            fields: Fields::new(window, cx, |app, cx| {
                app.settings_typed(app.client.id(), cx);
            }),
            starter: None,
            saving: false,
            stale: false,
            refused: None,
            pc_memory: launcher_platform::memory::total_mib(),
        }
    }

    pub fn values(&self) -> JvmSettings {
        let current = self.current.as_ref();
        current.map(|now| now.values.clone()).unwrap_or_default()
    }

    pub fn changed(&self, cx: &gpui::App) -> bool {
        let seen = self.seen.as_ref();
        seen.is_some_and(|seen| self.fields.read(cx).as_ref() != Ok(&seen.values))
    }

    pub fn untouched(&self, cx: &gpui::App) -> bool {
        !self.saving && !self.changed(cx)
    }

    #[cfg(test)]
    pub fn describe(&self, cx: &gpui::App) -> String {
        let fields = self.fields.describe(cx);
        let (open, stale, refused) = (self.open, self.stale, &self.refused);
        format!("{open} {fields} {stale} {refused:?}")
    }
}

pub(super) fn section(title: &'static str, state: String, button: Option<Button>) -> Div {
    v_flex()
        .p_4()
        .gap_3()
        .bg(rgb(PANEL))
        .border_1()
        .border_color(rgb(LINE))
        .rounded_xl()
        .child(
            h_flex()
                .gap_3()
                .child(title)
                .child(div().flex_1().min_w_0().child(muted(state)))
                .children(button),
        )
}

pub(super) fn notes(notes: Vec<String>) -> impl Iterator<Item = Div> {
    let note = |text| div().text_size(px(13.)).text_color(rgb(AMBER)).child(text);
    notes.into_iter().map(note)
}

impl Launcher {
    fn settings_typed(&mut self, by: ClientId, cx: &gpui::App) {
        let screen = &mut self.settings;
        if !screen.stale {
            screen.refused = None;
        }
        if screen.untouched(cx) {
            screen.starter = None;
        } else {
            screen.starter.get_or_insert(by);
        }
    }

    /// Shows the current defaults, without what was typed.
    pub(super) fn restore_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let screen = &mut self.settings;
        let Some(current) = screen.current.clone() else {
            return;
        };
        screen.fields.fill(&current.values, window, cx);
        screen.seen = Some(current);
        screen.starter = None;
        screen.saving = false;
        screen.stale = false;
        screen.refused = None;
        cx.notify();
    }

    /// Follows changes made elsewhere while nothing is typed here.
    pub(super) fn refresh_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let screen = &self.settings;
        let revision = |settings: &Option<Settings>| settings.as_ref().map(|s| s.revision);
        if screen.untouched(cx) && revision(&screen.current) != revision(&screen.seen) {
            self.restore_settings(window, cx);
        }
    }

    /// Another client cannot touch a change that someone else started.
    pub(super) fn guard_settings(&self, by: &Client, cx: &gpui::App) -> Done {
        let screen = &self.settings;
        let starter = screen.starter.filter(|_| !screen.untouched(cx));
        if !by.owner() && starter.is_some_and(|starter| starter != by.id()) {
            return Err(Refusal::FormInUse);
        }
        Ok(())
    }

    pub(super) fn settings_for(&self, by: &Client, cx: &gpui::App) -> Done {
        if !self.settings.open || self.settings.saving {
            return Err(Refusal::Unavailable);
        }
        self.guard_settings(by, cx)
    }

    pub(super) fn set_settings(
        &mut self,
        by: &Client,
        field: JvmField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        self.settings_for(by, cx)?;
        self.settings.fields.set(field, window, cx);
        self.settings_typed(by.id(), cx);
        Ok(())
    }

    /// `reload` is for a change made elsewhere, and discarding for the others.
    pub(super) fn drop_settings(
        &mut self,
        by: &Client,
        reload: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        self.settings_for(by, cx)?;
        if self.settings.stale != reload || !self.settings.changed(cx) {
            return Err(Refusal::Unavailable);
        }
        self.restore_settings(window, cx);
        Ok(())
    }

    pub(super) fn save_settings(
        &mut self,
        by: &Client,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        self.settings_for(by, cx)?;
        if !by.has(Permission::Java) || !by.has(Permission::AllInstances) {
            return Err(Refusal::Denied);
        }
        let screen = &mut self.settings;
        let seen = screen.seen.as_ref().filter(|_| !screen.stale);
        let revision = seen.ok_or(Refusal::Unavailable)?.revision;
        if !screen.changed(cx) {
            return Err(Refusal::Unavailable);
        }
        cx.notify();
        let values = match screen.fields.read(cx) {
            Ok(values) => values,
            Err(reason) => {
                screen.refused = Some(reason.into());
                self.leaving = None;
                return Ok(());
            }
        };
        let pending = by.edit_settings(values, revision)?;
        screen.saving = true;
        screen.refused = None;
        cx.spawn_in(window, async move |this, cx| {
            let result = pending.reply.await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.settings.saving = false;
                app.sync();
                match result {
                    Ok(()) => {
                        app.restore_settings(window, cx);
                        app.finish_leaving(window, cx);
                    }
                    Err(stop) => {
                        let screen = &mut app.settings;
                        let now = screen.current.as_ref().map(|now| now.revision);
                        screen.stale = now != Some(revision);
                        screen.refused = Some(stop.message());
                        app.leaving = None;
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

    /// What only warns about the memory, for a maximum and the options that go with it.
    fn memory_notes(&self, max_mib: Option<u32>, options: &[String]) -> Vec<String> {
        let mut notes = vec![];
        let total = self.settings.pc_memory;
        if let Some(total) = total.filter(|total| max_mib.is_some_and(|max| max > *total)) {
            notes.push(i18n::above_pc_memory(total));
        }
        let heap = jvm::warnings(options, false).into_iter();
        let heap = heap.filter(|warning| warning.conflict == Conflict::Memory);
        let heap: Vec<_> = heap.map(|warning| warning.option).collect();
        if !heap.is_empty() {
            notes.push(i18n::memory_replaced(&heap.join(", ")));
        }
        notes
    }

    fn option_notes(options: &[String], pack: bool) -> Vec<String> {
        let found = jvm::warnings(options, pack);
        found.iter().map(jvm::Warning::message).collect()
    }

    /// The two sections of an instance: each follows the default or has its own values.
    pub(super) fn jvm_sections(
        &self,
        form: &Form,
        item: &Instance,
        off: bool,
        cx: &mut Context<Self>,
    ) -> [Div; 2] {
        let defaults = self.settings.values();
        let switch =
            |id, own: bool, field: fn(bool) -> Field, cx: &mut Context<Self>| {
                let label = if own {
                    i18n::USE_DEFAULT
                } else {
                    i18n::SET_OWN
                };
                let button = Button::new(id).small().label(label).disabled(off);
                button.on_click(cx.listener(move |app, _, w, cx| {
                    app.act(WindowAction::SetDraft(field(!own)), w, cx)
                }))
            };
        let state = |own| match own {
            true => i18n::OWN_VALUES.to_string(),
            false => i18n::FOLLOWS_DEFAULT.to_string(),
        };
        let fields = &form.jvm;
        let options = match form.own_options {
            true => fields.options(cx).unwrap_or_default(),
            false => defaults.options,
        };
        let max = match form.own_memory {
            true => fields.memory(cx).ok().map(|memory| memory.max_mib),
            false => Some(defaults.memory.max_mib),
        };
        let button = switch("own-memory", form.own_memory, Field::OwnMemory, cx);
        let memory = section(i18n::MEMORY, state(form.own_memory), Some(button))
            .map(|el| match form.own_memory {
                true => el.child(fields.memory_inputs(off)),
                false => {
                    let Memory { min_mib, max_mib } = defaults.memory;
                    el.child(i18n::memory(min_mib, max_mib))
                }
            })
            .children(notes(self.memory_notes(max, &options)));
        let button = switch("own-options", form.own_options, Field::OwnOptions, cx);
        let pack = item.config.preset.is_some();
        let options = section(i18n::JVM_OPTIONS, state(form.own_options), Some(button))
            .map(|el| match form.own_options {
                true => el.child(fields.options_input(off)),
                false if options.is_empty() => el.child(i18n::NO_JVM_OPTIONS),
                false => el.child(jvm::render(&options)),
            })
            .children(notes(Self::option_notes(&options, pack)));
        [memory, options]
    }

    pub(super) fn settings_screen(&self, cx: &mut Context<Self>) -> Div {
        let screen = &self.settings;
        let (off, changed) = (screen.saving, screen.changed(cx));
        let users = |ids: Option<&Vec<i64>>| match ids {
            Some(ids) if !ids.is_empty() => i18n::used_by(&self.names(ids)),
            _ => i18n::NOT_USED.into(),
        };
        let current = screen.current.as_ref();
        let fields = &screen.fields;
        let options = fields.options(cx).unwrap_or_default();
        let max = fields.memory(cx).ok().map(|memory| memory.max_mib);
        let memory = users(current.map(|now| &now.memory_users));
        let memory = section(i18n::MEMORY, memory, None)
            .child(fields.memory_inputs(off))
            .children(notes(self.memory_notes(max, &options)));
        let list = users(current.map(|now| &now.options_users));
        // The pack may be among the instances that follow the defaults.
        let list = section(i18n::JVM_OPTIONS, list, None)
            .child(fields.options_input(off))
            .children(notes(Self::option_notes(&options, true)));
        let button = |id, label, action: WindowAction, cx: &mut Context<Self>| {
            let button = Button::new(id).label(label);
            button.on_click(cx.listener(move |app, _, w, cx| app.act(action.clone(), w, cx)))
        };
        let label = if off { i18n::SAVING } else { i18n::SAVE };
        let buttons = h_flex()
            .gap_2()
            .child(
                Button::new("save-settings")
                    .primary()
                    .disabled(off || screen.stale || !changed)
                    .label(label)
                    .on_click(cx.listener(|app, _, w, cx| {
                        let client = app.client.clone();
                        match app.save_settings(&client, w, cx) {
                            // The button was already off.
                            Ok(()) | Err(Refusal::Unavailable) => {}
                            Err(refusal) => {
                                app.settings.refused = Some(refusal.message().into());
                                cx.notify();
                            }
                        }
                    })),
            )
            .when(changed && !off && !screen.stale, |row| {
                let action = WindowAction::DiscardSettings;
                row.child(button("discard-settings", i18n::DISCARD, action, cx))
            })
            .when(screen.stale && !off, |row| {
                let action = WindowAction::ReloadSettings;
                row.child(button("reload-settings", i18n::RELOAD, action, cx))
            });
        let page = || v_flex().w_full().max_w(px(840.)).mx_auto().gap_3();
        v_flex()
            .flex_1()
            .min_h_0()
            .px_6()
            .child(
                div()
                    .id("settings-screen")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        page()
                            .pt_4()
                            .child(heading(i18n::SETTINGS))
                            .child(muted(i18n::SETTINGS_HINT))
                            .child(memory)
                            .child(list),
                    ),
            )
            .child(
                page()
                    .flex_shrink_0()
                    .py_3()
                    .when_some(screen.refused.clone(), |el, reason| {
                        el.child(div().text_color(rgb(0xff9f92)).child(reason))
                    })
                    .child(buttons),
            )
    }
}
