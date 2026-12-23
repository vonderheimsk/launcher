use super::*;
use crate::home::icon;
use gpui::{Div, Stateful};
use gpui_component::{
    Sizable,
    menu::{DropdownMenu, PopupMenuItem},
};
use launcher_core::{
    accounts::{Account, AccountChange, Accounts},
    coordinator::AccountQuestion,
    library::Revision,
};

/// What is confirmed is what was shown, so the accounts stay as they were read.
struct Question {
    by: ClientId,
    about: AccountQuestion,
    seen: Accounts,
}

pub(super) struct Screen {
    pub open: bool,
    /// As last read. `None` before the library opens.
    pub list: Option<Accounts>,
    name: Entity<InputState>,
    /// Who typed the nickname of the new account.
    starter: Option<ClientId>,
    new_name: Entity<InputState>,
    question: Option<Question>,
    pub saving: bool,
    /// Why the last change failed, until something is typed or asked.
    refused: Option<String>,
}

impl Screen {
    pub fn new(window: &mut Window, cx: &mut Context<Launcher>) -> Self {
        let mut field = |enter: fn(&mut Launcher, &mut Window, &mut Context<Launcher>)| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::NICKNAME));
            cx.subscribe_in(&input, window, move |app, _, event, window, cx| {
                match event {
                    InputEvent::Change => app.account_name_typed(app.client.id(), cx),
                    InputEvent::PressEnter { .. } => enter(app, window, cx),
                    _ => {}
                }
                cx.notify();
            })
            .detach();
            input
        };
        Self {
            open: false,
            list: None,
            name: field(|app, window, cx| app.add_account(window, cx)),
            starter: None,
            new_name: field(|app, window, cx| {
                app.act(WindowAction::AnswerAccount(true), window, cx)
            }),
            question: None,
            saving: false,
            refused: None,
        }
    }

    pub fn asking(&self) -> bool {
        self.question.is_some()
    }

    fn renaming(&self) -> bool {
        let question = self.question.as_ref();
        question.is_some_and(|q| matches!(q.about, AccountQuestion::Rename(_)))
    }

    /// `None` when the control for it is off.
    fn change(&self, cx: &gpui::App) -> Option<AccountChange> {
        let question = self.question.as_ref()?;
        Some(match question.about {
            AccountQuestion::Rename(id) => {
                let name = self.new_name.read(cx).value().trim().to_string();
                if name.is_empty() || question.seen.get(id)?.name == name {
                    return None;
                }
                AccountChange::Rename(id, name)
            }
            AccountQuestion::Remove(id) => AccountChange::Remove(id),
            AccountQuestion::SetDefault(id) => AccountChange::SetDefault(id),
        })
    }

    #[cfg(test)]
    pub fn focus_name(&self, window: &mut Window, cx: &mut Context<Launcher>) {
        self.name.update(cx, |input, cx| input.focus(window, cx));
    }

    #[cfg(test)]
    pub fn describe(&self, cx: &gpui::App) -> String {
        let question = self.question.as_ref().map(|question| question.about);
        let (name, new_name) = (self.name.read(cx).value(), self.new_name.read(cx).value());
        let (open, refused) = (self.open, &self.refused);
        format!("{open} {name} {new_name} {question:?} {refused:?}")
    }
}

/// A change with an empty name, to find who it reaches before one is typed.
fn draft_change(about: AccountQuestion) -> (i64, AccountChange) {
    match about {
        AccountQuestion::Rename(id) => (id, AccountChange::Rename(id, String::new())),
        AccountQuestion::Remove(id) => (id, AccountChange::Remove(id)),
        AccountQuestion::SetDefault(id) => (id, AccountChange::SetDefault(id)),
    }
}

fn reason(text: String) -> Div {
    div().text_color(rgb(0xff9f92)).child(text)
}

impl Launcher {
    pub(super) fn at_home(&self) -> bool {
        !self.discover.open && !self.accounts.open && !self.settings.open
    }

    pub(super) fn show_home(&mut self) {
        self.discover.open = false;
        self.accounts.open = false;
        self.settings.open = false;
    }

    /// Nothing can be created before the first account.
    pub(super) fn no_account(&self) -> bool {
        let list = self.accounts.list.as_ref();
        list.is_some_and(|accounts| accounts.list.is_empty())
    }

    fn account_name_typed(&mut self, by: ClientId, cx: &gpui::App) {
        self.accounts.refused = None;
        if self.accounts.name.read(cx).value().is_empty() {
            self.accounts.starter = None;
        } else if !self.accounts.asking() {
            self.accounts.starter.get_or_insert(by);
        }
    }

    /// Another client cannot touch a nickname or a question that someone else started.
    pub(super) fn guard_accounts(&self, by: &Client) -> Done {
        let question = self.accounts.question.as_ref().map(|question| question.by);
        let starter = question.or(self.accounts.starter);
        if !by.owner() && starter.is_some_and(|starter| starter != by.id()) {
            return Err(Refusal::FormInUse);
        }
        Ok(())
    }

    pub(super) fn set_account_name(
        &mut self,
        by: &Client,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        let first = self.at_home() && self.no_account() && self.form.is_some();
        let input = if self.accounts.renaming() {
            self.accounts.new_name.clone()
        } else if !self.accounts.asking() && (self.accounts.open || first) {
            self.accounts.name.clone()
        } else {
            return Err(Refusal::Unavailable);
        };
        self.guard_accounts(by)?;
        if self.accounts.saving {
            return Err(Refusal::Unavailable);
        }
        actions::set_text(&input, text, window, cx);
        self.account_name_typed(by.id(), cx);
        Ok(())
    }

    fn reaches_game(&self, accounts: &Accounts, change: &AccountChange) -> bool {
        let playing = self.playing;
        playing.is_some_and(|id| accounts.affected(change).contains(&id))
    }

    pub(super) fn ask_account(
        &mut self,
        by: &Client,
        about: AccountQuestion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        if !self.accounts.open || self.accounts.saving {
            return Err(Refusal::Unavailable);
        }
        let seen = self.accounts.list.clone().ok_or(Refusal::Unavailable)?;
        let (id, change) = draft_change(about);
        let account = seen.get(id).ok_or(Refusal::MissingAccount)?;
        let off = match about {
            AccountQuestion::Rename(_) => false,
            AccountQuestion::Remove(_) => !seen.removable(account),
            AccountQuestion::SetDefault(_) => account.default,
        };
        if off {
            return Err(Refusal::Unavailable);
        }
        if self.reaches_game(&seen, &change) {
            return Err(Refusal::AccountInUse);
        }
        self.accounts.refused = None;
        if matches!(about, AccountQuestion::SetDefault(_)) && seen.affected(&change).is_empty() {
            return self.change_account(by, change, seen.revision, window, cx);
        }
        let name = account.name.clone();
        actions::set_text(&self.accounts.new_name, name, window, cx);
        self.accounts.question = Some(Question {
            by: by.id(),
            about,
            seen,
        });
        if self.accounts.renaming() && by.owner() {
            let input = self.accounts.new_name.clone();
            input.update(cx, |input, cx| input.focus(window, cx));
        } else {
            self.close_focus.focus(window, cx);
        }
        Ok(())
    }

    pub(super) fn answer_account(
        &mut self,
        by: &Client,
        yes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        let question = self.accounts.question.as_ref();
        let revision = question.ok_or(Refusal::Unavailable)?.seen.revision;
        self.guard_accounts(by)?;
        if self.accounts.saving {
            return Err(Refusal::Unavailable);
        }
        if yes {
            let change = self.accounts.change(cx).ok_or(Refusal::Unavailable)?;
            return self.change_account(by, change, revision, window, cx);
        }
        self.end_question(window, cx);
        self.accounts.refused = None;
        Ok(())
    }

    fn end_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.accounts.question.take().is_some() {
            self.focus.focus(window, cx);
        }
    }

    fn change_account(
        &mut self,
        by: &Client,
        change: AccountChange,
        seen: Revision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        let pending = by.change_account(change, seen)?;
        self.follow_change(pending, window, cx);
        Ok(())
    }

    fn add_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.accounts.name.read(cx).value().trim().to_string();
        if name.is_empty() || self.accounts.saving {
            return;
        }
        match self.client.create_account(&name) {
            Ok(pending) => self.follow_change(pending, window, cx),
            Err(refusal) => self.accounts.refused = Some(refusal.message().into()),
        }
        cx.notify();
    }

    fn follow_change(&mut self, pending: Pending<()>, window: &Window, cx: &mut Context<Self>) {
        self.accounts.saving = true;
        self.accounts.refused = None;
        let asked = self.accounts.asking();
        cx.spawn_in(window, async move |this, cx| {
            let result = pending.reply.await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.accounts.saving = false;
                app.sync();
                app.refresh_screen(window, cx);
                match result {
                    Ok(()) if asked => app.end_question(window, cx),
                    Ok(()) => {
                        actions::set_text(&app.accounts.name, String::new(), window, cx);
                        app.accounts.starter = None;
                    }
                    Err(stop) => {
                        app.accounts.refused = Some(stop.message());
                        app.ask_again(window, cx);
                        if app.closing.is_some() {
                            app.stay(window, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows the current accounts in the question, or ends it when it no longer applies.
    fn ask_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(question), Some(now)) = (&mut self.accounts.question, &self.accounts.list) else {
            return;
        };
        let (id, _) = draft_change(question.about);
        let applies = now.get(id).is_some_and(|account| match question.about {
            AccountQuestion::Rename(_) => true,
            AccountQuestion::Remove(_) => now.removable(account),
            AccountQuestion::SetDefault(_) => !account.default,
        });
        question.seen = now.clone();
        if !applies {
            self.end_question(window, cx);
        }
    }

    pub(super) fn names(&self, ids: &[i64]) -> String {
        let names = ids.iter().map(|id| match self.item(*id) {
            Some(item) => item.name,
            None => i18n::unnamed_instance(id),
        });
        names.collect::<Vec<_>>().join(", ")
    }

    fn new_account(&self, cx: &mut Context<Self>) -> Div {
        let screen = &self.accounts;
        let empty = screen.name.read(cx).value().trim().is_empty();
        let refused = screen.refused.clone().filter(|_| !screen.asking());
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&screen.name).disabled(screen.saving)),
                    )
                    .child(
                        Button::new("add-account")
                            .primary()
                            .label(i18n::ADD_ACCOUNT)
                            .disabled(empty || screen.saving)
                            .on_click(cx.listener(|app, _, w, cx| app.add_account(w, cx))),
                    ),
            )
            .map(|el| match refused {
                Some(text) => el.child(reason(text)),
                None => el.child(muted(i18n::NICKNAME_HINT)),
            })
    }

    /// Chooses an account, or adds the first one.
    pub(super) fn account_field(&self, form: &Form, off: bool, cx: &mut Context<Self>) -> Div {
        let field = v_flex().gap_1().child(i18n::ACCOUNT);
        let Some(accounts) = self.accounts.list.as_ref().filter(|a| !a.list.is_empty()) else {
            return field
                .child(muted(i18n::FIRST_ACCOUNT))
                .child(self.new_account(cx));
        };
        let follow = accounts.default().map(|a| i18n::follows_default(&a.name));
        let mut options = vec![(None, follow.unwrap_or_default())];
        options.extend(accounts.list.iter().map(|a| (Some(a.id), a.name.clone())));
        let current = form.account;
        let label = options.iter().find(|(choice, _)| *choice == current);
        let label = label.map_or(i18n::ACCOUNT_MISSING.into(), |(_, label)| label.clone());
        let button = Button::new("account")
            .label(label)
            .child(icon("\u{e70d}").text_size(px(10.)));
        let app = cx.weak_entity();
        let menu =
            move |menu: gpui_component::menu::PopupMenu, _: &mut Window, _: &mut Context<_>| {
                let menu = menu.scrollable(true).max_h(px(240.));
                options.iter().fold(menu, |menu, (choice, label)| {
                    let (app, choice) = (app.clone(), *choice);
                    let item = PopupMenuItem::new(label.clone()).checked(choice == current);
                    menu.item(item.on_click(move |_, window, cx| {
                        let _ = app.update(cx, |app, cx| {
                            let field = Field::Account(choice);
                            app.act(WindowAction::SetDraft(field), window, cx);
                        });
                    }))
                })
            };
        let chosen = match current {
            Some(id) => accounts.get(id),
            None => accounts.default(),
        };
        let other = form.item.as_ref().zip(chosen);
        let other = other.filter(|(item, account)| item.player != account.name);
        field
            .child(
                h_flex()
                    .gap_2()
                    .map(|row| match off {
                        true => row.child(button.disabled(true)),
                        false => row.child(button.dropdown_menu(menu)),
                    })
                    .child(
                        Button::new("manage-accounts")
                            .ghost()
                            .label(i18n::MANAGE_ACCOUNTS)
                            .disabled(form.saving)
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.act(WindowAction::Show(View::Accounts), w, cx)
                            })),
                    ),
            )
            .when_some(other, |el, (_, account)| {
                el.child(muted(i18n::new_player(&account.name)))
            })
    }

    fn account_row(&self, accounts: &Accounts, account: &Account, cx: &mut Context<Self>) -> Div {
        let button =
            |name: &'static str, label, about, shown: bool, cx: &mut Context<Self>| {
                let off = !shown || self.reaches_game(accounts, &draft_change(about).1);
                Button::new((name, account.id as usize))
                    .small()
                    .label(label)
                    .disabled(off || self.accounts.saving)
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.act(WindowAction::AskAccount(about), w, cx)
                    }))
            };
        let id = account.id;
        let users: Vec<_> = account
            .own
            .iter()
            .chain(&account.followers)
            .copied()
            .collect();
        let users = match users.is_empty() {
            true => i18n::NOT_USED.into(),
            false => i18n::used_by(&self.names(&users)),
        };
        h_flex()
            .gap_3()
            .p_3()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(LINE))
            .rounded_xl()
            .child(icon("\u{e77b}").text_color(rgb(if account.default { MINT } else { MUTED })))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(account.name.clone()),
                            )
                            .when(account.default, |row| {
                                row.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(MINT))
                                        .child(i18n::DEFAULT),
                                )
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(rgb(MUTED))
                            .child(users),
                    ),
            )
            .when(!account.default, |row| {
                let about = AccountQuestion::SetDefault(id);
                row.child(button("default", i18n::MAKE_DEFAULT, about, true, cx))
            })
            .child(button(
                "rename",
                i18n::RENAME,
                AccountQuestion::Rename(id),
                true,
                cx,
            ))
            .child(button(
                "remove",
                i18n::REMOVE,
                AccountQuestion::Remove(id),
                accounts.removable(account),
                cx,
            ))
    }

    pub(super) fn accounts_screen(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let accounts = self.accounts.list.as_ref();
        let used = accounts.is_some_and(|accounts| {
            let mut ids = accounts.list.iter().map(|account| account.id);
            ids.any(|id| self.reaches_game(accounts, &AccountChange::Rename(id, String::new())))
        });
        div()
            .id("accounts-screen")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_6()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(840.))
                    .mx_auto()
                    .py_4()
                    .gap_3()
                    .child(heading(i18n::ACCOUNTS))
                    .child(muted(i18n::ACCOUNTS_HINT))
                    .child(self.new_account(cx))
                    .when(used, |el| el.child(muted(i18n::ACCOUNT_IN_USE)))
                    .children(accounts.into_iter().flat_map(|accounts| {
                        let rows = accounts.list.iter();
                        rows.map(|account| self.account_row(accounts, account, cx))
                            .collect::<Vec<_>>()
                    })),
            )
    }

    pub(super) fn account_dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let screen = &self.accounts;
        let Question { about, seen, .. } = screen.question.as_ref()?;
        let (id, change) = draft_change(*about);
        let name = &seen.get(id)?.name;
        let affected = seen.affected(&change);
        let names = self.names(&affected);
        let default = seen.default().map_or("", |account| account.name.as_str());
        let (title, label, warning) = match about {
            AccountQuestion::Rename(_) => (
                i18n::rename_title(name),
                i18n::RENAME,
                i18n::rename_warning(&names),
            ),
            AccountQuestion::Remove(_) => (
                i18n::remove_title(name),
                i18n::REMOVE,
                i18n::change_warning(&names, default),
            ),
            AccountQuestion::SetDefault(_) => (
                i18n::default_title(name),
                i18n::MAKE_DEFAULT,
                i18n::change_warning(&names, name),
            ),
        };
        let warning = match affected.is_empty() {
            true => i18n::NOT_USED.into(),
            false => warning,
        };
        let content = v_flex()
            .child(
                div()
                    .text_size(px(23.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .id("account-warning")
                    .max_h(px(180.))
                    .overflow_y_scroll()
                    .text_color(rgb(MUTED))
                    .child(warning),
            )
            .when(screen.renaming(), |el| {
                el.child(
                    v_flex()
                        .gap_1()
                        .child(Input::new(&screen.new_name).disabled(screen.saving))
                        .child(muted(i18n::NICKNAME_HINT)),
                )
            })
            .children(screen.refused.clone().map(reason))
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        Button::new("account-confirm")
                            .primary()
                            .label(label)
                            .disabled(screen.saving || screen.change(cx).is_none())
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.act(WindowAction::AnswerAccount(true), w, cx)
                            })),
                    )
                    .child(
                        Button::new("account-back")
                            .label(i18n::GO_BACK)
                            .disabled(screen.saving)
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.act(WindowAction::AnswerAccount(false), w, cx)
                            })),
                    ),
            );
        Some(self.dialog(content))
    }
}
