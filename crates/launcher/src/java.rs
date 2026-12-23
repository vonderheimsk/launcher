use super::*;
use crate::home::icon;
use crate::settings::{notes, section};
use gpui::Div;
use gpui_component::{
    Selectable, Sizable,
    menu::{DropdownMenu, PopupMenu, PopupMenuItem},
};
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

/// A Play that waits for the user to accept its Java.
pub(super) struct Question {
    by: Client,
    instance: i64,
    mismatch: Mismatch,
    /// The dialog already took the focus.
    focused: bool,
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

    pub(super) fn java_section(
        &self,
        form: &Form,
        item: &Instance,
        off: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let java = &form.java;
        let button = |id: &'static str, label, chosen: bool, field, cx: &mut Context<Self>| {
            let action = WindowAction::SetDraft(Field::Java(field));
            Button::new(id)
                .small()
                .label(label)
                .selected(chosen)
                .disabled(off)
                .on_click(cx.listener(move |app, _, w, cx| app.act(action.clone(), w, cx)))
        };
        let temurin = matches!(java.choice, Choice::Temurin(_));
        let typed = java.path.read(cx).value().to_string();
        let choices = h_flex()
            .gap_2()
            .child(button(
                "java-automatic",
                i18n::JAVA_AUTOMATIC,
                java.choice == Choice::Automatic,
                JavaField::Automatic,
                cx,
            ))
            .child(button(
                "java-temurin",
                i18n::JAVA_TEMURIN,
                temurin,
                JavaField::Temurin(None),
                cx,
            ))
            .child(button(
                "java-local",
                i18n::JAVA_LOCAL,
                java.choice == Choice::Local,
                JavaField::Local(typed),
                cx,
            ));
        let needed = java.needed.map(i18n::java_needed).unwrap_or_default();
        section(i18n::JAVA, needed, None)
            .child(choices)
            .map(|el| match &java.choice {
                Choice::Automatic => el.child(muted(i18n::JAVA_AUTOMATIC_HINT)),
                Choice::Temurin(version) => el
                    .child(self.java_versions(version.as_deref(), java.needed, off, cx))
                    .child(muted(i18n::JAVA_TEMURIN_HINT)),
                Choice::Local => {
                    let input = Input::new(&java.path).aria_label(i18n::JAVA_PATH_LABEL);
                    let browse = Button::new("java-browse")
                        .label(i18n::JAVA_BROWSE)
                        .disabled(off)
                        .on_click(cx.listener(|app, _, w, cx| app.browse_java(cx, w)));
                    let field = div().flex_1().min_w_0().child(input.disabled(off));
                    el.child(h_flex().gap_2().child(field).child(browse))
                        .child(muted(i18n::JAVA_LOCAL_HINT))
                }
            })
            .children(notes(Self::java_notes(form, item, cx)))
    }

    fn java_versions(
        &self,
        chosen: Option<&str>,
        needed: Option<u8>,
        off: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let label = chosen.unwrap_or(i18n::JAVA_CHOOSE).to_string();
        let again = |label, cx: &mut Context<Self>| {
            let action = WindowAction::SetDraft(Field::Java(JavaField::Temurin(None)));
            Button::new("java-list")
                .label(label)
                .disabled(off)
                .on_click(cx.listener(move |app, _, w, cx| app.act(action.clone(), w, cx)))
        };
        let row = h_flex().gap_2();
        let list = match &self.java_list {
            List::Ready(list) => list,
            List::Loading => return row.child(label).child(muted(i18n::JAVA_LOADING)),
            List::Unread => return row.child(label).child(again(i18n::JAVA_CHANGE, cx)),
            List::Failed(reason) => {
                let reason = div().text_color(rgb(0xff9f92)).child(reason.clone());
                let row = row.child(label).child(again(i18n::RETRY, cx));
                return v_flex().gap_2().child(row).child(reason);
            }
        };
        // The ones that Minecraft asks for come first.
        let mut list = list.clone();
        list.sort_by_key(|version| temurin_major(version) != needed);
        let button = Button::new("java-version")
            .label(label)
            .child(icon("\u{e70d}").text_size(px(10.)));
        if off {
            return row.child(button.disabled(true));
        }
        let (app, chosen) = (cx.weak_entity(), chosen.map(str::to_owned));
        let menu = move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
            let menu = menu.scrollable(true).max_h(px(240.));
            list.iter().fold(menu, |menu, version| {
                let (app, version) = (app.clone(), version.clone());
                let checked = chosen.as_ref() == Some(&version);
                let item = PopupMenuItem::new(version.clone()).checked(checked);
                menu.item(item.on_click(move |_, window, cx| {
                    let _ = app.update(cx, |app, cx| {
                        let field = JavaField::Temurin(Some(version.clone()));
                        app.act(WindowAction::SetDraft(Field::Java(field)), window, cx);
                    });
                }))
            })
        };
        row.child(button.dropdown_menu(menu))
    }

    pub(super) fn asks_java(&self) -> bool {
        self.java_question.is_some()
    }

    /// Only whoever started the Play here is asked. For the others it is a message.
    pub(super) fn ask_java(&mut self, play: &Play, mismatch: Mismatch) {
        let started = self.started.take().filter(|(task, _)| *task == play.task);
        match started {
            Some((_, by)) => {
                self.message.clear();
                self.java_question = Some(Question {
                    by,
                    instance: play.instance,
                    mismatch,
                    focused: false,
                });
            }
            None => self.message = mismatch.message(),
        }
    }

    pub(super) fn focus_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.java_question.as_mut();
        if let Some(question) = question.filter(|question| !question.focused) {
            question.focused = true;
            self.close_focus.focus(window, cx);
        }
    }

    pub(super) fn answer_java(
        &mut self,
        by: &Client,
        yes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        let question = self.java_question.as_ref().ok_or(Refusal::Unavailable)?;
        if !by.owner() && by.id() != question.by.id() {
            return Err(Refusal::FormInUse);
        }
        let (instance, mismatch) = (question.instance, question.mismatch);
        if yes && !by.has(Permission::Instance(instance)) {
            return Err(Refusal::Denied);
        }
        self.java_question = None;
        self.focus.focus(window, cx);
        if yes {
            let item = self.item(instance).ok_or(Refusal::MissingProject)?;
            self.start_with(by, &item, Some(mismatch), cx)?;
        }
        Ok(())
    }

    pub(super) fn java_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let question = self.java_question.as_ref()?;
        let item = self.item(question.instance);
        let name = item.map_or(String::new(), |item| item.name);
        let Mismatch { needed, found } = question.mismatch;
        let answer = |id: &'static str, label, yes, cx: &mut Context<Self>| {
            let action = WindowAction::AnswerJava(yes);
            Button::new(id)
                .label(label)
                .on_click(cx.listener(move |app, _, w, cx| app.act(action.clone(), w, cx)))
        };
        let text = i18n::java_question(&name, needed, found);
        let content = v_flex()
            .child(heading(i18n::JAVA_TITLE))
            .child(div().text_color(rgb(MUTED)).child(text))
            .child(
                v_flex()
                    .gap_2()
                    .child(answer("java-play", i18n::PLAY_ANYWAY, true, cx).primary())
                    .child(answer("java-cancel", i18n::CANCEL, false, cx)),
            );
        Some(self.dialog(content))
    }
}
