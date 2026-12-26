use super::*;
use crate::home::icon;
use crate::{closing::Dialog, instance::Row};
use gpui::Div;
use gpui_component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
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
        let first = self.at_home() && self.no_account();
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
        let affected = accounts.affected(change);
        affected.into_iter().any(|id| self.in_use(id))
    }

    pub(super) fn ask_account(
        &mut self,
        by: &Client,
        about: AccountQuestion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        // The menu of the header chooses the default from any screen.
        let shown =
            self.accounts.open || self.ready() && matches!(about, AccountQuestion::SetDefault(_));
        if !shown || self.accounts.saving {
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
        self.follow_change(pending, None, window, cx);
        Ok(())
    }

    fn add_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.accounts.name.read(cx).value().trim().to_string();
        if name.is_empty() || self.accounts.saving {
            return;
        }
        match self.client.create_account(&name) {
            Ok(pending) => self.follow_change(pending, Some(name), window, cx),
            Err(refusal) => self.accounts.refused = Some(refusal.message().into()),
        }
        cx.notify();
    }

    /// `added` is the nickname of a new account.
    fn follow_change(
        &mut self,
        pending: Pending<()>,
        added: Option<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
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
                        if app.items.is_empty() && app.at_home() && app.form.is_none() {
                            app.shelf.create.focus(window, cx);
                        }
                        if let Some(name) = added {
                            app.confirm(i18n::account_added(name), cx);
                        }
                    }
                    Err(stop) => {
                        if !asked && !app.accounts.open && added.is_none() {
                            app.fail(stop.clone().message());
                        }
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

    /// In the panel of the empty library.
    pub(super) fn first_account(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let screen = &self.accounts;
        let empty = screen.name.read(cx).value().trim().is_empty();
        let input = Input::new(&screen.name).aria_label(i18n::NICKNAME);
        let input = input.disabled(screen.saving).text_size(px(16.));
        let input = field_of(46., "first-nickname", input, window, cx);
        let off = empty || screen.saving;
        let add = button("first-account", Kind::Main, off, window, cx)
            .h(px(46.))
            .px(px(18.))
            .rounded(px(10.))
            .text_size(px(16.))
            .label(i18n::CREATE_ACCOUNT)
            .on_click(cx.listener(|app, _, w, cx| app.add_account(w, cx)));
        let (text, ink) = match screen.refused.clone() {
            Some(reason) => (reason, WARN),
            None => (i18n::NICKNAME_HINT.into(), MUTED),
        };
        v_flex()
            .w_full()
            .child(small(i18n::NICKNAME_LABEL, SOFT).mb(px(6.)))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .max_w(px(420.))
                    .child(input.flex_1().flex_basis(px(180.)).min_w_0())
                    .child(add),
            )
            .child(small(text, ink).mt_2().min_h(px(40.)))
    }

    fn new_account(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let screen = &self.accounts;
        let empty = screen.name.read(cx).value().trim().is_empty();
        let refused = screen.refused.clone().filter(|_| !screen.asking());
        let off = empty || screen.saving;
        let input = Input::new(&screen.name).aria_label(i18n::NICKNAME);
        let input = field("new-nickname", input.disabled(screen.saving), window, cx);
        let add = button("add-account", Kind::Main, off, window, cx)
            .h(px(36.))
            .label(i18n::ADD_ACCOUNT)
            .on_click(cx.listener(|app, _, w, cx| app.add_account(w, cx)));
        v_flex()
            .gap_2()
            .child(h_flex().gap_2().child(input.flex_1().min_w_0()).child(add))
            .map(|el| match refused {
                Some(text) => el.child(small(text, ERROR)),
                None => el.child(muted(i18n::NICKNAME_HINT)),
            })
    }

    /// The name of the current choice, and the menu with all of them.
    fn account_options(
        &self,
        form: &Form,
        accounts: &Accounts,
        cx: &Context<Self>,
    ) -> (String, impl Fn(PopupMenu) -> PopupMenu + use<>) {
        let follow = accounts.default().map(|a| i18n::follows_default(&a.name));
        let mut options = vec![(None, follow.unwrap_or_default())];
        options.extend(accounts.list.iter().map(|a| (Some(a.id), a.name.clone())));
        let current = form.account;
        let label = options.iter().find(|(choice, _)| *choice == current);
        let label = label.map_or(i18n::ACCOUNT_MISSING.into(), |(_, label)| label.clone());
        let app = cx.weak_entity();
        let menu = move |menu: PopupMenu| {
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
        (label, menu)
    }

    /// The account of an instance on its screen, or the first one.
    pub(super) fn account_choice(
        &self,
        form: &Form,
        off: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Row {
        let accounts = self.accounts.list.as_ref();
        let Some(accounts) = accounts.filter(|a| !a.list.is_empty()) else {
            let new = self.new_account(window, cx);
            return Row::new(i18n::ACCOUNT, i18n::FIRST_ACCOUNT.into(), new);
        };
        let (label, menu) = self.account_options(form, accounts, cx);
        let about = i18n::control(i18n::ACCOUNT, &label);
        let trigger = select("account", label, TEXT, off, window, cx).accessibility_label(about);
        let chosen = match form.account {
            Some(id) => accounts.get(id),
            None => accounts.default(),
        };
        let other = form.item.as_ref().zip(chosen);
        let other = other.filter(|(item, account)| item.player != account.name);
        let other = other.map(|(_, account)| i18n::new_player(&account.name));
        let theirs = self.theirs(form).zip(form.item.as_ref());
        let theirs = theirs.map(|(now, old)| (now.account, old.account));
        let theirs = theirs.filter(|(now, old)| now != old && *now != form.account);
        let theirs = theirs.and_then(|(now, _)| match now {
            Some(id) => Some(accounts.get(id)?.name.clone()),
            None => Some(i18n::follows_default(&accounts.default()?.name)),
        });
        let manage = button("manage-accounts", Kind::Plain, form.saving, window, cx)
            .h(px(30.))
            .ml(px(-13.))
            .text_size(px(13.))
            .label(i18n::MANAGE_ACCOUNTS)
            .on_click(
                cx.listener(|app, _, w, cx| app.act(WindowAction::Show(View::Accounts), w, cx)),
            );
        let controls = v_flex().map(|el| match off {
            true => el.child(trigger),
            false => el.child(dropdown("instance-account", trigger, menu)),
        });
        let hint = match form.account {
            Some(_) => i18n::ONLY_HERE,
            None => i18n::FOLLOWS_DEFAULT,
        };
        let controls = controls.child(h_flex().child(manage));
        Row::new(i18n::ACCOUNT, hint.into(), controls)
            .warn(theirs.map(i18n::changed_to))
            .warn(other)
    }

    /// Chooses an account, or adds the first one.
    pub(super) fn account_field(
        &self,
        form: &Form,
        off: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let field = v_flex().gap_1().child(i18n::ACCOUNT);
        let Some(accounts) = self.accounts.list.as_ref().filter(|a| !a.list.is_empty()) else {
            return field
                .child(muted(i18n::FIRST_ACCOUNT))
                .child(self.new_account(window, cx));
        };
        let current = form.account;
        let (label, menu) = self.account_options(form, accounts, cx);
        let button = Button::new("account")
            .label(label)
            .child(icon("\u{e70d}").text_size(px(10.)));
        let menu = move |all: PopupMenu, _: &mut Window, _: &mut Context<_>| menu(all);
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

    fn account_row(
        &self,
        accounts: &Accounts,
        account: &Account,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut ask =
            |name: &'static str, label, about, shown: bool| {
                let used = self.reaches_game(accounts, &draft_change(about).1);
                let off = !shown || used || self.accounts.saving;
                button((name, account.id as usize), Kind::Quiet, off, window, cx)
                    .label(label)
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
        use AccountQuestion::{Remove, Rename, SetDefault};
        let default =
            (!account.default).then(|| ask("default", i18n::MAKE_DEFAULT, SetDefault(id), true));
        let removable = accounts.removable(account);
        let controls = h_flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .children(default)
            .child(ask("rename", i18n::RENAME, Rename(id), true))
            .child(ask("remove", i18n::REMOVE, Remove(id), removable));
        let name = h_flex()
            .gap_2()
            .child(account.name.clone())
            .when(account.default, |row| {
                row.child(badge(i18n::DEFAULT, TORCH))
            });
        row(name, users, controls)
    }

    pub(super) fn accounts_screen(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let accounts = self.accounts.list.as_ref();
        let used = accounts.is_some_and(|accounts| {
            let mut ids = accounts.list.iter().map(|account| account.id);
            ids.any(|id| self.reaches_game(accounts, &AccountChange::Rename(id, String::new())))
        });
        let rows = accounts.into_iter().flat_map(|accounts| {
            let rows = accounts.list.iter();
            rows.map(|account| self.account_row(accounts, account, window, cx))
                .collect::<Vec<_>>()
        });
        let rows: Vec<_> = rows.collect();
        let new = self.new_account(window, cx);
        let content = page(968., i18n::ACCOUNTS, Some(i18n::ACCOUNTS_HINT))
            .child(new.mt_4())
            .when(used, |el| {
                el.child(small(i18n::ACCOUNT_IN_USE, WARN).mt(px(10.)))
            })
            .map(|el| match rows.is_empty() {
                true => el.child(muted(i18n::FIRST_ACCOUNT).py_12().text_center()),
                false => el.child(panel(rows).mt_6()),
            });
        let scroll = div().id("accounts-screen").size_full();
        enter(
            "accounts-enter",
            360,
            10.,
            scroll.overflow_y_scroll().child(content),
        )
    }

    pub(super) fn account_dialog(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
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
        let renaming = screen.renaming();
        let off = screen.saving || screen.change(cx).is_none();
        let input = renaming.then(|| {
            let input = Input::new(&screen.new_name).aria_label(i18n::NICKNAME);
            let input = field("rename-field", input.disabled(screen.saving), window, cx);
            v_flex()
                .mt_2()
                .gap_2()
                .child(input)
                .child(muted(i18n::NICKNAME_HINT))
        });
        let mut answer = |id: &'static str, kind, off, label, yes| {
            button(id, kind, off, window, cx).label(label).on_click(
                cx.listener(move |app, _, w, cx| app.act(WindowAction::AnswerAccount(yes), w, cx)),
            )
        };
        let saving = screen.saving;
        let mut content = Dialog::new("account", title)
            .text(warning)
            .answer(answer(
                "account-back",
                Kind::Plain,
                saving,
                i18n::GO_BACK,
                false,
            ))
            .answer(answer("account-confirm", Kind::Main, off, label, true));
        if let Some(input) = input {
            content = content.child(input);
        }
        if !saving {
            content = content.back(WindowAction::AnswerAccount(false));
        }
        Some(self.dialog(content.refused(screen.refused.clone()), cx))
    }
}
