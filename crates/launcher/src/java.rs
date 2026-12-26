use super::*;
use crate::{home::icon, instance::Row, settings::mono, tasks::CloseTasks};
use gpui::{DismissEvent, EventEmitter, Focusable, WeakEntity};
use gpui_component::input::{MoveDown, MoveUp};
use launcher_core::{
    config::Java,
    coordinator::JavaField,
    java::{Mismatch, TEMURIN, local_path, temurin_major},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    Automatic,
    /// `None` until a version is chosen.
    Temurin(Option<String>),
    /// The path is in its text field.
    Local,
}

/// The Java of the instance on its screen, as typed.
pub(super) struct Fields {
    choice: Choice,
    path: Entity<InputState>,
    /// The major that Minecraft asks for, once it is read.
    needed: Option<u8>,
}

impl Fields {
    pub fn new(window: &mut Window, cx: &mut Context<Launcher>) -> Self {
        let path = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::JAVA_PATH_EXAMPLE));
        cx.subscribe(&path, |app, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                app.touch_form(cx);
                app.forget_refusal();
                cx.notify();
            }
        })
        .detach();
        Self {
            choice: Choice::Automatic,
            path,
            needed: None,
        }
    }

    /// `None` uses the Java that Minecraft asks for.
    pub fn read(&self, cx: &gpui::App) -> Result<Option<Java>, &'static str> {
        Ok(match &self.choice {
            Choice::Automatic => None,
            Choice::Temurin(version) => Some(Java::Distribution {
                name: TEMURIN.into(),
                version: version.clone().ok_or(i18n::JAVA_NOT_CHOSEN)?,
            }),
            Choice::Local => Some(Java::Local(local_path(&self.path.read(cx).value())?)),
        })
    }

    fn fill(&mut self, own: Option<&Java>, window: &mut Window, cx: &mut Context<Launcher>) {
        let (choice, path) = match own {
            None | Some(Java::Automatic) => (Choice::Automatic, String::new()),
            Some(Java::Distribution { version, .. }) => {
                (Choice::Temurin(Some(version.clone())), String::new())
            }
            Some(Java::Local(path)) => (Choice::Local, path.clone()),
        };
        self.choice = choice;
        actions::set_text(&self.path, path, window, cx);
    }

    #[cfg(test)]
    pub fn describe(&self, cx: &gpui::App) -> String {
        format!("{:?} {}", self.choice, self.path.read(cx).value())
    }
}

/// The Temurin versions that can be installed.
#[derive(Default)]
pub(super) enum List {
    #[default]
    Unread,
    Loading,
    Failed(String),
    Ready(Vec<String>),
}

impl Launcher {
    pub(super) fn fill_java(
        &mut self,
        item: &Instance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = &mut self.form else { return };
        form.java.fill(item.config.overrides.own_java(), window, cx);
        let (client, version) = (self.client.clone(), item.config.minecraft.clone());
        let id = item.id;
        cx.spawn(async move |this, cx| {
            let read = cx.background_executor();
            let needed = read
                .spawn(async move { client.needed_java(&version) })
                .await;
            let _ = this.update(cx, |app, cx| {
                let form = app.form.as_mut();
                let form = form.filter(|form| form.item.as_ref().is_some_and(|i| i.id == id));
                if let Some(form) = form {
                    form.java.needed = needed;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The form is already checked for `by`.
    pub(super) fn set_java(
        &mut self,
        by: &Client,
        field: JavaField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        match &field {
            JavaField::Temurin(None) => self.load_java(by, cx)?,
            JavaField::Temurin(Some(version)) if temurin_major(version).is_none() => {
                return Err(Refusal::Unavailable);
            }
            _ => {}
        }
        let form = self.form.as_mut().ok_or(Refusal::Unavailable)?;
        match field {
            JavaField::Automatic => form.java.choice = Choice::Automatic,
            JavaField::Temurin(None) => {
                if !matches!(form.java.choice, Choice::Temurin(_)) {
                    form.java.choice = Choice::Temurin(None);
                }
            }
            JavaField::Temurin(version) => form.java.choice = Choice::Temurin(version),
            JavaField::Local(path) => {
                form.java.choice = Choice::Local;
                actions::set_text(&form.java.path, path, window, cx);
            }
        }
        Ok(())
    }

    pub(super) fn can_load_java(&self) -> bool {
        let form = self.form.as_ref();
        matches!(self.java_list, List::Failed(_))
            && form.is_some_and(|form| matches!(form.java.choice, Choice::Temurin(_)))
    }

    /// Reads the list once. After a failure it tries again.
    pub(super) fn load_java(&mut self, by: &Client, cx: &mut Context<Self>) -> Done {
        if !by.has(Permission::Versions) {
            return Err(Refusal::Denied);
        }
        if matches!(self.java_list, List::Loading | List::Ready(_)) {
            return Ok(());
        }
        let pending = by.load_java(Priority::Explicit)?;
        self.java_list = List::Loading;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = pending.reply.await;
            let _ = this.update(cx, |app, cx| {
                app.java_list = match result {
                    Ok(list) => List::Ready(list),
                    Err(stop) => List::Failed(stop.message()),
                };
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    fn browse_java(&self, cx: &mut Context<Self>, window: &Window) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.first().and_then(|path| path.to_str()) else {
                return;
            };
            let field = Field::Java(JavaField::Local(path.into()));
            let _ = this.update_in(cx, |app, window, cx| {
                app.act(WindowAction::SetDraft(field), window, cx)
            });
        })
        .detach();
    }

    fn java_notes(form: &Form, item: &Instance, cx: &gpui::App) -> Vec<String> {
        let own = &item.config.overrides;
        let saved = form
            .java
            .read(cx)
            .is_ok_and(|java| java.as_ref() == own.own_java());
        if let Some(accepted) = own.java_accepted.filter(|_| saved) {
            return vec![accepted.message()];
        }
        let Choice::Temurin(Some(version)) = &form.java.choice else {
            return vec![];
        };
        let pair = form.java.needed.zip(temurin_major(version));
        let mismatch = pair.and_then(|(needed, found)| Mismatch::between(needed, found));
        let note = |m: Mismatch| i18n::java_note(m.needed, m.found);
        mismatch.map(note).into_iter().collect()
    }

    pub(super) fn java_row(
        &self,
        form: &Form,
        item: &Instance,
        off: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Row {
        let java = &form.java;
        let typed = java.path.read(cx).value().to_string();
        let kinds = [
            ("java-automatic", i18n::JAVA_AUTOMATIC, JavaField::Automatic),
            ("java-temurin", i18n::JAVA_TEMURIN, JavaField::Temurin(None)),
            (
                "java-local",
                i18n::JAVA_LOCAL,
                JavaField::Local(typed.clone()),
            ),
        ];
        let chosen = match java.choice {
            Choice::Automatic => 0,
            Choice::Temurin(_) => 1,
            Choice::Local => 2,
        };
        let kinds = kinds.into_iter().enumerate();
        let kinds = kinds.map(|(n, (id, label, field))| {
            let action = WindowAction::SetDraft(Field::Java(field));
            segment(id, label, n == chosen, window, cx)
                .disabled(off)
                .on_click(cx.listener(move |app, _, w, cx| app.act(action.clone(), w, cx)))
        });
        let kinds: Vec<_> = kinds.collect();
        let kinds = segments("java-kind", kinds, chosen, window, cx).w_full();
        let controls = v_flex().child(kinds).map(|el| match &java.choice {
            Choice::Automatic => el.child(muted(i18n::JAVA_AUTOMATIC_HINT)),
            Choice::Temurin(version) => {
                let minecraft = &item.config.minecraft;
                let version = version.as_deref();
                let field = self.java_versions(version, minecraft, java.needed, off, window, cx);
                let el = el.child(field);
                match &self.java_list {
                    List::Failed(reason) => {
                        let action = WindowAction::SetDraft(Field::Java(JavaField::Temurin(None)));
                        let retry = button("java-retry", Kind::Quiet, off, window, cx)
                            .h(px(30.))
                            .label(i18n::RETRY)
                            .on_click(
                                cx.listener(move |app, _, w, cx| app.act(action.clone(), w, cx)),
                            );
                        let reason = small(reason.clone(), ERROR).flex_1().min_w_0();
                        el.child(h_flex().gap_3().child(reason).child(retry))
                    }
                    _ => el.child(muted(i18n::JAVA_TEMURIN_HINT)),
                }
            }
            Choice::Local => {
                let input = Input::new(&java.path).aria_label(i18n::JAVA_PATH_LABEL);
                let input = mono(input.disabled(off), cx);
                let input = field("java-path", input, window, cx).flex_1().min_w_0();
                let browse = button("java-browse", Kind::Quiet, off, window, cx)
                    .h(px(36.))
                    .label(i18n::JAVA_BROWSE)
                    .on_click(cx.listener(|app, _, w, cx| app.browse_java(cx, w)));
                el.child(h_flex().gap_2().child(input).child(browse))
                    .child(muted(i18n::JAVA_LOCAL_HINT))
            }
        });
        let old = item.config.overrides.own_java();
        let theirs = self.theirs(form).map(|item| item.config.overrides);
        let now = theirs.as_ref().map(|now| now.own_java());
        let now =
            now.filter(|now| *now != old && java.read(cx).as_ref().map(Option::as_ref) != Ok(*now));
        let now = now.map(|now| match now {
            Some(Java::Distribution { version, .. }) => i18n::java_version(version),
            Some(Java::Local(path)) => path.clone(),
            _ => i18n::JAVA_AUTOMATIC.into(),
        });
        // Without a version or a path, only the bar says it.
        let wrong = java
            .read(cx)
            .err()
            .filter(|_| !typed.is_empty() && chosen == 2);
        let needed = java.needed;
        let needed = needed.map(|major| i18n::java_needed(&item.config.minecraft, major));
        Row::new(i18n::JAVA, needed.unwrap_or_default(), controls)
            .warn(now.map(i18n::changed_to))
            .error(wrong)
            .warn(Self::java_notes(form, item, cx))
    }

    /// The version chosen. A click opens the list, or reads it first.
    fn java_versions(
        &self,
        chosen: Option<&str>,
        minecraft: &str,
        needed: Option<u8>,
        off: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let loading = matches!(self.java_list, List::Loading);
        let (label, ink) = match chosen {
            _ if loading => (i18n::JAVA_LOADING.to_string(), MUTED),
            Some(version) => (i18n::java_version(version), TEXT),
            None => (i18n::JAVA_CHOOSE.into(), MUTED),
        };
        let about = i18n::control(i18n::JAVA_VERSION, &label);
        let trigger = select("java-version", label, ink, off || loading, window, cx);
        let trigger = trigger.accessibility_label(about);
        let list = match &self.java_list {
            List::Ready(list) if !off => list.clone(),
            _ => {
                let action = WindowAction::SetDraft(Field::Java(JavaField::Temurin(None)));
                let read = cx.listener(move |app, _, w, cx| app.act(action.clone(), w, cx));
                return trigger.on_click(read).into_any_element();
            }
        };
        let (app, chosen) = (cx.weak_entity(), chosen.map(str::to_owned));
        let title = i18n::java_for(minecraft);
        let menu = popup("java-versions", trigger, move |window, cx| {
            let (app, list) = (app.clone(), list.clone());
            let (chosen, title) = (chosen.clone(), title.clone());
            cx.new(|cx| Picker::new(app, list, chosen, title, needed, window, cx))
        });
        menu.overlay_closable(true).into_any_element()
    }
}

/// The Temurin versions with a search. The ones that Minecraft asks for come first.
struct Picker {
    app: WeakEntity<Launcher>,
    search: Entity<InputState>,
    /// Those that Minecraft asks for, and the others.
    groups: [(String, Vec<String>); 2],
    chosen: Option<String>,
    at: usize,
    scroll: ScrollHandle,
}

impl EventEmitter<DismissEvent> for Picker {}

impl Focusable for Picker {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Picker {
    fn new(
        app: WeakEntity<Launcher>,
        list: Vec<String>,
        chosen: Option<String>,
        title: String,
        needed: Option<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::JAVA_FIND));
        cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
            InputEvent::Change => {
                this.at = 0;
                this.scroll.set_offset(gpui::point(px(0.), px(0.)));
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                if let Some(version) = this.found(cx).get(this.at).cloned() {
                    this.take(version, window, cx);
                }
            }
            _ => {}
        })
        .detach();
        let fits = |version: &String| temurin_major(version) == needed;
        let (fit, others) = list.into_iter().partition(fits);
        Self {
            app,
            search,
            groups: [(title, fit), (i18n::JAVA_OTHERS.into(), others)],
            chosen,
            at: 0,
            scroll: ScrollHandle::new(),
        }
    }

    fn matching<'a>(&self, list: &'a [String], cx: &gpui::App) -> Vec<&'a String> {
        let text = self.search.read(cx).value();
        let found = list.iter().filter(|version| version.contains(text.trim()));
        found.collect()
    }

    fn found(&self, cx: &gpui::App) -> Vec<String> {
        let groups = self.groups.iter();
        let found = groups.flat_map(|(_, list)| self.matching(list, cx));
        found.cloned().collect()
    }

    fn take(&mut self, version: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
        let field = Field::Java(JavaField::Temurin(Some(version)));
        let app = self.app.clone();
        window.defer(cx, move |window, cx| {
            let act = |app: &mut Launcher, cx: &mut Context<Launcher>| {
                app.act(WindowAction::SetDraft(field), window, cx)
            };
            let _ = app.update(cx, act);
        });
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let count = self.found(cx).len() as isize;
        if count > 0 {
            self.at = (self.at as isize + by).rem_euclid(count) as usize;
            // The titles are children of the list too.
            let first = self.matching(&self.groups[0].1, cx).len();
            let titles = usize::from(first > 0) + usize::from(self.at >= first);
            self.scroll.scroll_to_item(self.at + titles);
            cx.notify();
        }
    }
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = Input::new(&self.search).aria_label(i18n::JAVA_FIND);
        let input = field("java-find", input, window, cx);
        let mut n = 0;
        let mut rows: Vec<gpui::AnyElement> = vec![];
        for (name, list) in &self.groups {
            let list = self.matching(list, cx);
            if list.is_empty() {
                continue;
            }
            let title = div().px_2().pt_2().pb_1().text_size(px(12.));
            let title = title.text_color(rgb(FAINT)).child(name.clone());
            rows.push(title.into_any_element());
            for version in list {
                let (at, take) = (n, version.clone());
                n += 1;
                let chosen = self.chosen.as_ref() == Some(version);
                let row = h_flex()
                    .id(("java", at))
                    .role(gpui::Role::ListBoxOption)
                    .aria_selected(at == self.at)
                    .flex_shrink_0()
                    .h(px(32.))
                    .px_2()
                    .justify_between()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(at == self.at, |el| el.bg(white(0.08)))
                    .child(version.clone())
                    .when(chosen, |el| el.child(icon("\u{e73e}").text_size(px(12.))))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.at != at {
                            this.at = at;
                            cx.notify();
                        }
                    }))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.take(take.clone(), window, cx)),
                    );
                rows.push(row.into_any_element());
            }
        }
        let empty = rows.is_empty();
        let list = v_flex()
            .id("java-list")
            .role(gpui::Role::ListBox)
            .aria_label(i18n::JAVA_VERSION)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(rows)
            .when(empty, |el| el.child(muted(i18n::JAVA_NONE).p_2()));
        floating(v_flex())
            .w(px(360.))
            .max_h(px(360.))
            .p_2()
            .gap_1()
            .on_action(cx.listener(|_, _: &CloseTasks, _, cx| cx.emit(DismissEvent)))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(-1, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(1, cx)))
            .child(input)
            .child(list)
    }
}
