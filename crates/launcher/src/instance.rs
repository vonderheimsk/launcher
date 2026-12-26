use super::*;
use crate::{closing::Dialog, home::icon, islands::Spot, library::Span};
use gpui::{App, Div};
use launcher_core::{config::Overrides, runs::now};

/// What the window showed last, for the island that flies between two of them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Library,
    Instance(i64),
    Other,
}

/// One setting of an instance, without the page around it.
pub(super) struct Row {
    title: &'static str,
    hint: String,
    controls: Div,
    /// Only a button, which leaves the space to the hint.
    slim: bool,
}

impl Row {
    pub fn new(title: &'static str, hint: String, controls: Div) -> Self {
        let controls = controls.gap(px(10.));
        Self {
            title,
            hint,
            controls,
            slim: false,
        }
    }

    pub fn slim(title: &'static str, hint: &str, button: Button) -> Self {
        let button = v_flex().items_end().child(button);
        let row = Self::new(title, hint.into(), button);
        Self { slim: true, ..row }
    }

    pub fn warn(self, notes: impl IntoIterator<Item = String>) -> Self {
        self.say(notes, WARN)
    }

    pub fn error(self, reason: Option<&str>) -> Self {
        self.say(reason.map(str::to_owned), ERROR)
    }

    fn say(mut self, notes: impl IntoIterator<Item = String>, ink: u32) -> Self {
        let notes = notes.into_iter().map(|text| small(text, ink));
        self.controls = self.controls.children(notes);
        self
    }

    fn view(self) -> Div {
        let title = div().font_weight(FontWeight::MEDIUM).child(self.title);
        let about = v_flex()
            .flex_1()
            .flex_basis(px(180.))
            .min_w_0()
            .pt(px(7.))
            .child(title)
            .when(!self.hint.is_empty(), |el| el.child(muted(self.hint)));
        h_flex()
            .flex_wrap()
            .items_start()
            .gap_x_6()
            .gap_y(px(10.))
            .child(about)
            .child(match self.slim {
                true => self.controls.max_w(px(360.)),
                false => self.controls.w(px(360.)).max_w_full(),
            })
    }
}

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
                || self.place != item.place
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
        form.place = item.place;
        form.folder = None;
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
        let form = self.form.as_ref().filter(|form| !form.saving);
        let Some((form, item)) = form.and_then(|form| Some((form, form.item.as_ref()?))) else {
            return;
        };
        let now = self.item(item.id);
        if now.as_ref() == Some(item) {
            return;
        }
        if form.untouched(cx) {
            return self.restore_screen(window, cx);
        }
        // What is typed stays until it is reloaded.
        let stale = now.is_some_and(|now| now.revision() != item.revision());
        if let Some(form) = self.form.as_mut().filter(|form| stale && !form.stale) {
            form.stale = true;
            form.refused = None;
            cx.notify();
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
            // Nothing is left to save it in.
            if self.gone(form) && !form.saving {
                return Ok(false);
            }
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

    pub(super) fn leave_dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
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
        let mut answer = |id: &'static str, kind, off, label, answer| {
            button(id, kind, off, window, cx).label(label).on_click(
                cx.listener(move |app, _, w, cx| app.act(WindowAction::AnswerLeave(answer), w, cx)),
            )
        };
        use LeaveAnswer::{Back, Discard, Save};
        let content = Dialog::new("leaving", i18n::UNSAVED_TITLE)
            .child(div().child(text))
            .back(WindowAction::AnswerLeave(Back))
            .answer(answer(
                "leave-back",
                Kind::Plain,
                false,
                i18n::GO_BACK,
                Back,
            ))
            .answer(answer(
                "leave-discard",
                Kind::Quiet,
                false,
                i18n::DISCARD,
                Discard,
            ))
            .answer(answer("leave-save", Kind::Main, off, i18n::SAVE_NOW, Save));
        Some(self.dialog(content, cx))
    }

    /// Sends the island along when its instance opens from the library or goes back to it.
    pub(super) fn follow_page(&mut self, cx: &mut Context<Self>) {
        let now = match self.open_instance() {
            Some(id) => Page::Instance(id),
            None if self.shelved() && self.ready() => Page::Library,
            None => Page::Other,
        };
        let was = std::mem::replace(&mut self.page, now);
        if was == now {
            return;
        }
        let card = |id| self.carded(id, cx).then_some(Spot::Card(id));
        let (from, to) = match (was, now) {
            (Page::Library, Page::Instance(id)) => {
                let top = Some(Spot::Top(Some(id)));
                (
                    top.into_iter().chain(card(id)).collect(),
                    Some(Spot::Screen(id)),
                )
            }
            (Page::Instance(id), Page::Library) => {
                let top = self.shelf.shows(Some(id)).then_some(Spot::Top(Some(id)));
                (vec![Spot::Screen(id)], top.or_else(|| card(id)))
            }
            _ => (vec![], None),
        };
        self.islands.update(cx, |islands, cx| match to {
            Some(to) => islands.fly(&from, to, cx),
            None => islands.land(),
        });
    }

    /// What someone else saved while a change is typed here.
    pub(super) fn theirs(&self, form: &Form) -> Option<Instance> {
        self.item(form.item.as_ref().filter(|_| form.stale)?.id)
    }

    /// The instance on its screen left the library with a change still typed here.
    pub(super) fn gone(&self, form: &Form) -> bool {
        let shown = form.item.as_ref().filter(|_| self.ready());
        shown.is_some_and(|item| self.item(item.id).is_none())
    }

    /// The first thing that has to change before it can be saved.
    fn wrong(&self, form: &Form, cx: &gpui::App) -> Option<&'static str> {
        let item = form.item.as_ref()?;
        let name = form.name.read(cx).value();
        let taken =
            |other: &Instance| other.id != item.id && other.name.eq_ignore_ascii_case(name.trim());
        let named = Instance::validated(item.id, &name, &item.player);
        if named.is_err() {
            Some(i18n::INVALID_NAME)
        } else if self.items.iter().any(taken) {
            Some(i18n::DUPLICATE_NAME)
        } else {
            form.read_config(cx).err()
        }
    }

    fn name_row(&self, form: &Form, off: bool, window: &mut Window, cx: &mut App) -> Row {
        let input = Input::new(&form.name).aria_label(i18n::INSTANCE_NAME);
        let typed = form.name.read(cx).value();
        let now = self.theirs(form).zip(form.item.as_ref());
        let now = now.filter(|(now, old)| now.name != old.name && now.name != typed);
        let now = now.map(|(now, _)| i18n::changed_to(now.name));
        let input = field("instance-name", input.disabled(off), window, cx);
        Row::new(i18n::NAME, String::new(), v_flex().child(input)).warn(now)
    }

    fn island_row(
        &self,
        form: &Form,
        off: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Row {
        let on = form.config.playable();
        let blocks = Place::ALL.map(|place| {
            let chosen = form.place == Some(place);
            let style = islands::Style {
                place: Some(place),
                on: true,
                built: 1000,
                live: false,
            };
            let block = self.loader.read(cx).block(style, 32., window, cx);
            let name = i18n::place(place);
            let id = ("place", place as usize);
            let button = button(id, Kind::Plain, off, window, cx)
                .w(px(44.))
                .h(px(42.))
                .px_0()
                .toggled(chosen)
                .accessibility_label(name)
                .when(chosen, |el| el.bg(white(0.1)).border_color(white(0.15)))
                .child(block)
                .on_click(cx.listener(move |app, _, w, cx| {
                    app.act(WindowAction::SetDraft(Field::Place(place)), w, cx)
                }));
            tip(name, name.into(), button)
                .when(!chosen, |el| el.opacity(0.6).hover(|el| el.opacity(1.)))
        });
        let now = self.theirs(form).zip(form.item.as_ref());
        let now = now.filter(|(now, old)| now.place != old.place && now.place != form.place);
        let now = now.and_then(|(now, _)| now.place);
        let now = now.map(|place| i18n::changed_to(i18n::place(place)));
        let hint = form.place.map_or("", i18n::place).to_string();
        let blocks = h_flex().ml(px(-6.)).gap(px(2.)).children(blocks);
        let blocks = v_flex().when(!on, |el| el.opacity(0.7)).child(blocks);
        Row::new(i18n::ISLAND, hint, blocks).warn(now)
    }

    /// The island at the side, or above the settings when the window is narrow.
    fn portrait(
        &self,
        form: &Form,
        item: &Instance,
        beside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let least = islands::least(window);
        let (wide, high) = if beside { (300., 228.) } else { (248., 208.) };
        let wide = f32::max(wide, least.0 + 2.).ceil();
        let high = f32::max(high, least.1 + 2.).ceil();
        let style = islands::Style {
            place: form.place,
            ..self.style(item.id)
        };
        let room = gpui::size(wide - 2., high - 2.);
        let island = self.islands.update(cx, |islands, cx| {
            islands.show(Spot::Screen(item.id), style, room, 0., window, cx)
        });
        let island = island.unwrap_or_else(|| {
            let loader = self.loader.read(cx);
            loader.block(style, 48., window, cx).into_any_element()
        });
        let plate = h_flex()
            .relative()
            .flex_shrink_0()
            .justify_center()
            .w(px(wide))
            .h(px(high))
            .rounded(px(14.))
            .border_1()
            .border_color(white(0.1))
            .bg(rgb(PANEL))
            .child(island);
        let play = self.active_play(item.id);
        let running = play.is_some_and(|play| play.progress == Progress::Running);
        let runs = self.client.runs(item.id).unwrap_or_default();
        let last = runs.last_played().map(|last| i18n::ago(now() - last));
        let line = match &last {
            _ if running => i18n::IN_GAME.into(),
            Some(ago) => i18n::played_ago(ago),
            None => i18n::NEVER_PLAYED.into(),
        };
        let total = last.map(|_| muted(i18n::in_total(runs.total_seconds())));
        let about = v_flex().min_w_0().child(line).children(total);
        match beside {
            true => v_flex()
                .flex_shrink_0()
                .gap_4()
                .child(plate)
                .child(about.px(px(2.))),
            false => h_flex().gap_5().child(plate).child(about),
        }
    }

    fn studio_top(&self, item: &Instance, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let wide = self.room(window) >= 900.;
        let back = button("back", Kind::Plain, false, window, cx)
            .h(px(30.))
            .px(px(8.))
            .gap(px(6.))
            .child(icon("\u{e76b}").text_size(px(10.)))
            .child(i18n::LIBRARY)
            .on_click(cx.listener(|app, _, w, cx| app.act(WindowAction::Show(View::Home), w, cx)));
        let about = format!("{} · {}", item.config.minecraft, item.config.family());
        h_flex()
            .h(px(44.))
            .flex_shrink_0()
            .gap_2()
            .px(px(12.))
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(white(0.07))
            .child(back)
            .child(self.block(Some(item.id), 22., window, cx))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(item.name.clone()),
            )
            .when(wide, |row| row.child(muted(about).flex_shrink_0()))
            .child(div().flex_1())
            .child(self.play_control(item, Span::Studio, true, window, cx))
    }

    /// Only while something typed waits, or nothing is left to save it in.
    fn save_bar(
        &self,
        form: &Form,
        used: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !form.changed(cx) && !form.saving {
            return None;
        }
        let gone = self.gone(form);
        let problem = self.wrong(form, cx);
        let (text, ink) = if gone {
            (i18n::INSTANCE_GONE.into(), WARN)
        } else if form.stale {
            (i18n::INSTANCE_CHANGED.into(), WARN)
        } else if used {
            (i18n::INSTANCE_IN_USE.into(), SOFT)
        } else if let Some(reason) = form.refused.clone() {
            (reason, ERROR)
        } else {
            (problem.unwrap_or(i18n::SAVE_TO_PLAY).into(), SOFT)
        };
        let mut answer = |id: &'static str, kind, off, label, action: WindowAction| {
            button(id, kind, off, window, cx)
                .h(px(30.))
                .label(label)
                .on_click(cx.listener(move |app, _, w, cx| app.act(action.clone(), w, cx)))
        };
        let buttons = if gone {
            let leave = WindowAction::Show(View::Home);
            vec![answer("gone", Kind::Quiet, false, i18n::LIBRARY, leave)]
        } else if form.stale {
            let reload = WindowAction::ReloadDraft;
            vec![answer(
                "reload",
                Kind::Quiet,
                form.saving,
                i18n::RELOAD,
                reload,
            )]
        } else {
            let discard = WindowAction::DiscardDraft;
            let discard = answer("discard", Kind::Plain, form.saving, i18n::DISCARD, discard);
            let label = if form.saving {
                i18n::SAVING
            } else {
                i18n::SAVE
            };
            let off = form.saving || used || problem.is_some();
            let save = button("save", Kind::Quiet, off, window, cx)
                .h(px(30.))
                .label(label)
                .on_click(cx.listener(|app, _, w, cx| app.save(w, cx)));
            vec![discard, save]
        };
        let bar = h_flex()
            .id("save-bar")
            .role(gpui::Role::Status)
            .size_full()
            .min_h(px(44.))
            .pl(px(14.))
            .pr(px(12.))
            .py(px(6.))
            .gap_2()
            .bg(rgb(0x1e2126))
            .child(div().flex_1().min_w_0().text_color(rgb(ink)).child(text))
            .children(buttons);
        Some(
            div()
                .flex_shrink_0()
                .child(enter("save-bar-enter", 280, 8., bar)),
        )
    }

    pub(super) fn instance_screen(
        &self,
        form: &Form,
        item: &Instance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (used, playable) = (self.in_use(item.id), item.config.playable());
        let off = form.saving || used;
        // As drawn: the island beside the settings needs 960 without the margins.
        let beside = self.room(window) > 1008.;
        let margin = if self.room(window) > 1000. { 24. } else { 16. };

        let mut rows = vec![
            self.name_row(form, off, window, cx),
            self.island_row(form, off, window, cx),
            self.account_choice(form, off, window, cx),
        ];
        if playable {
            rows.push(self.java_row(form, item, off, window, cx));
            rows.extend(self.jvm_rows(form, item, off, window, cx));
        }
        let mut rows: Vec<_> = rows.into_iter().map(|row| (row, used)).collect();
        rows.push((self.folder_row(form, item, window, cx), false));
        rows.push((self.delete_row(item, off, window, cx), false));
        let rows: Vec<_> = rows
            .into_iter()
            .enumerate()
            .map(|(n, (row, faint))| {
                let id = ("setting", n).into();
                let (focus, _, reveal) = self.reach(id, false, &form.scroll, window, cx);
                let row = row.view().when(faint, |el| el.opacity(0.5));
                let row = row.relative().track_focus(&focus).children(reveal);
                v_flex().child(row)
            })
            .collect();

        let notice = |text: Div, ink: u32, fill| {
            h_flex()
                .items_start()
                .gap_3()
                .mx_3()
                .mt_2()
                .mb_1()
                .px(px(14.))
                .py_3()
                .rounded(px(10.))
                .bg(fill)
                .text_size(px(13.))
                .text_color(rgb(ink))
                .child(icon(if ink == WARN { "\u{e7ba}" } else { "\u{e946}" }))
                .child(text.flex_1().min_w_0())
        };
        let refused = (!playable).then(|| {
            let title = div().font_weight(FontWeight::MEDIUM).text_color(rgb(TEXT));
            let text = v_flex().child(title.child(i18n::CANNOT_PLAY));
            let fill = gpui::Hsla::from(rgb(WARN)).opacity(0.1);
            notice(text.child(i18n::CANNOT_PLAY_TEXT), WARN, fill)
        });
        let busy = used.then(|| notice(div().child(i18n::INSTANCE_IN_USE), SOFT, white(0.05)));
        let settings = noted_panel(refused.into_iter().chain(busy), rows);

        // The island stays in view while the settings scroll beside it.
        // The offset may still be past the end.
        let most = f32::from(form.scroll.max_offset().y);
        let down = (-f32::from(form.scroll.offset().y)).min(most).max(0.);
        let portrait = self.portrait(form, item, beside, window, cx);
        let content = match beside {
            true => h_flex()
                .items_start()
                .justify_center()
                .gap(px(40.))
                .child(portrait.relative().top(px(down)))
                .child(settings.flex_1().min_w_0().max_w(px(720.))),
            false => v_flex().gap_4().child(portrait).child(settings),
        };
        let content = content.w_full().p(px(margin)).pb(px(72.));
        let scroll = div()
            .id("instance-screen")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&form.scroll)
            .child(content);
        let enter = enter(("instance-enter", item.id as usize), 360, 10., scroll);
        v_flex()
            .flex_1()
            .min_h_0()
            .child(self.studio_top(item, window, cx))
            .child(div().flex_1().min_h_0().child(enter))
            .children(self.save_bar(form, used, window, cx))
    }
}
