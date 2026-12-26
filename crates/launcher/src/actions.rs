use super::*;
use launcher_core::coordinator::{CloseAnswer, Done, Field, JvmField, Permission, WindowArea};
use launcher_platform::window::{Area, normal, place, restore};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// The smallest window, as in `WindowOptions`.
pub(super) const MIN_WIDTH: f32 = 660.;
pub(super) const MIN_HEIGHT: f32 = 565.;

pub(super) fn handle(window: &Window) -> Option<isize> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[cfg(test)]
pub(super) fn is_normal(window: &Window) -> bool {
    normal(handle(window).unwrap())
}

impl Launcher {
    /// For the controls of this window.
    pub(super) fn act(
        &mut self,
        action: WindowAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let order = self.client.order(action);
        let done = order.run(|by, action| self.perform(by, action, window, cx));
        // The others either show their reason in place or come from a control that is gone.
        if let Err(
            refusal @ (Refusal::MissingProject
            | Refusal::NotListed
            | Refusal::InUse
            | Refusal::AccountInUse
            | Refusal::MissingAccount),
        ) = done
        {
            self.fail(refusal.message().into());
        }
        // The list shows new work at once.
        self.sync();
        cx.notify();
    }

    pub(super) fn perform(
        &mut self,
        by: &Client,
        action: WindowAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        use WindowAction::*;
        cx.notify();
        let frame = matches!(
            action,
            ShowWindow
                | CloseWindow
                | AnswerClose(_)
                | Minimize
                | Maximize
                | Restore
                | SetBounds(_)
        );
        let asked = self.leaving.is_some() && !matches!(action, AnswerLeave(_));
        let asked = asked
            || self.accounts.asking() && !matches!(action, AnswerAccount(_) | SetAccountName(_))
            || self.asks() && !matches!(action, AnswerJava(_) | AnswerMemory(_))
            || self.deleting.is_some() && !matches!(action, AnswerDelete(_));
        if !frame && (self.closing.is_some() || asked) {
            return Err(Refusal::Unavailable);
        }
        self.refusal = None;
        // The screen may be a moment behind.
        self.sync();
        self.refresh_screen(window, cx);
        match action {
            FilterLibrary(text) => set_text(&self.search, text, window, cx),
            ArrangeLibrary(layout) => return self.arrange(by, layout, cx),
            OpenLibraryFolder => return self.open_library_folder(by, cx),
            OpenDraft(id) => return self.open_draft(by, id, window, cx),
            SetDraft(field) => return self.set_draft(by, field, window, cx),
            ReloadDraft => return self.reload_draft(by, window, cx),
            DiscardDraft => {
                let form = self.form_for(by, cx)?;
                if form.item.is_some() {
                    if form.stale || !form.changed(cx) {
                        return Err(Refusal::Unavailable);
                    }
                    self.restore_screen(window, cx);
                    return Ok(());
                }
                self.leave_versions();
                self.form = None;
            }
            OpenFolder(id) => return self.open_folder(by, id, window, cx),
            AskDelete(id) => return self.ask_delete(by, id, window, cx),
            AnswerDelete(yes) => return self.answer_delete(by, yes, window, cx),
            SetSettings(field) => return self.set_settings(by, field, window, cx),
            ReloadSettings => return self.drop_settings(by, true, window, cx),
            DiscardSettings => return self.drop_settings(by, false, window, cx),
            AnswerLeave(answer) => return self.answer_leave(by, answer, window, cx),
            AnswerJava(answer) => return self.answer_java(by, answer, window, cx),
            AnswerMemory(yes) => return self.answer_memory(by, yes, window, cx),
            Show(view) => return self.show_view(by, view, window, cx),
            SetAccountName(text) => return self.set_account_name(by, text, window, cx),
            AskAccount(about) => return self.ask_account(by, about, window, cx),
            AnswerAccount(yes) => return self.answer_account(by, yes, window, cx),
            OpenVersions => return self.open_versions(by, window, cx),
            CloseVersions => {
                self.release_check(by, cx)?;
                self.versions.open = false;
            }
            LoadVersions => return self.refresh_versions(by, cx),
            FilterVersions(filter) => return self.filter_versions(by, filter, window, cx),
            PageVersions(turn) => return self.page_versions(by, turn, cx),
            ChooseVersion(id) => {
                if !self.versions.open {
                    return Err(Refusal::Unavailable);
                }
                return self.check_selection(by, id, window, cx);
            }
            SearchCatalog(text) => return self.search_catalog(by, text, window, cx),
            RetrySource(source) => return self.retry_source(by, source, cx),
            FilterCatalog(filter) => return self.filter_catalog(by, filter, cx),
            PageCatalog(turn) => return self.page_catalog(by, turn, cx),
            OpenProject { source, id } => {
                let url = self.project_url(source, &id)?;
                (self.browse)(&url, cx);
            }
            RetryTask(task) => return self.retry(by, task, window, cx),
            ShowTasks(open) => self.show_tasks(by, open, window, cx),
            ExpandTasks(all) => self.monitor.expanded = all,
            ClearTasks(task) => return self.clear_tasks(by, task),
            CloseNotice => {}
            CloseWindow => {
                if !by.owner() {
                    self.guard_accounts(by)?;
                    self.guard_deletion(by)?;
                    self.guard_form(by, cx)?;
                    self.guard_settings(by, cx)?;
                }
                let form = self.form.as_ref();
                let saving = self.settings.saving || form.is_some_and(|form| form.saving);
                let deleting = self.deleting.as_ref().is_some_and(|asked| asked.saving);
                if !deleting {
                    self.end_deletion(window, cx);
                }
                let saving = saving || deleting;
                if saving || !self.ask_to_leave(by, CloseWindow, window, cx)? {
                    self.request_close(window, cx);
                }
            }
            AnswerClose(answer) => {
                if self.closing != Some(closing::Closing::Asking) {
                    return Err(Refusal::Unavailable);
                }
                match answer {
                    CloseAnswer::Keep => self.leave(false, window, cx),
                    CloseAnswer::Cancel => self.leave(true, window, cx),
                    CloseAnswer::Back => self.stay(window, cx),
                }
            }
            Minimize => window.minimize_window(),
            // Does nothing when it is already maximized.
            Maximize => window.zoom_window(),
            Restore => restore(handle(window).ok_or(Refusal::Unavailable)?),
            SetBounds(area) => return set_bounds(area, window, cx),
            // `closing::show` handles it, with or without a window.
            ShowWindow => {}
        }
        Ok(())
    }

    /// Another client cannot touch a form that someone else started.
    pub(super) fn guard_form(&self, by: &Client, cx: &gpui::App) -> Done {
        let form = self.form.as_ref().filter(|form| !form.untouched(cx));
        let starter = form.and_then(|form| form.starter);
        if !by.owner() && starter.is_some_and(|starter| starter != by.id()) {
            return Err(Refusal::FormInUse);
        }
        Ok(())
    }

    /// The form, if `by` may change it now.
    pub(super) fn form_for(&mut self, by: &Client, cx: &gpui::App) -> Result<&mut Form, Refusal> {
        self.guard_form(by, cx)?;
        let form = self.form.as_mut().ok_or(Refusal::Unavailable)?;
        if let Some(item) = &form.item
            && !by.has(Permission::Instance(item.id))
        {
            return Err(Refusal::Denied);
        }
        if form.saving {
            return Err(Refusal::Unavailable);
        }
        if by.owner() && form.item.is_none() {
            form.starter.get_or_insert(by.id());
        }
        Ok(form)
    }

    fn open_draft(
        &mut self,
        by: &Client,
        id: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        self.guard_form(by, cx)?;
        let saving = self.form.as_ref().is_some_and(|form| form.saving);
        if saving || !self.ready() {
            return Err(Refusal::Unavailable);
        }
        let item = match id {
            Some(id) => Some(self.item(id).ok_or(Refusal::MissingProject)?),
            None => None,
        };
        let shown = self.form.as_ref().and_then(|form| form.item.as_ref());
        if id.is_some() && shown.map(|item| item.id) == id {
            return Ok(());
        }
        let first = item.is_none() && self.no_account();
        if first && !by.owner() {
            return Err(Refusal::NoAccount);
        }
        if self.ask_to_leave(by, WindowAction::OpenDraft(id), window, cx)? {
            return Ok(());
        }
        if first {
            self.leave_versions();
            self.show_home();
            self.form = None;
            self.accounts.focus_name(window, cx);
            return Err(Refusal::NoAccount);
        }
        self.leave_versions();
        self.show_home();
        // An open screen belongs to nobody until something changes.
        let starter = item.is_none().then(|| by.id());
        self.edit(item.as_ref(), starter, window, cx);
        Ok(())
    }

    pub(super) fn item(&self, id: i64) -> Option<Instance> {
        self.items.iter().find(|item| item.id == id).cloned()
    }

    fn set_draft(
        &mut self,
        by: &Client,
        field: Field,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        let shown = self.form.as_ref().and_then(|form| form.item.as_ref());
        let used = shown.is_some_and(|item| self.in_use(item.id));
        let form = self.form_for(by, cx)?;
        if form.item.is_some() {
            if used {
                return Err(Refusal::InUse);
            }
            form.release(cx);
            form.starter.get_or_insert(by.id());
        }
        match field {
            Field::Name(text) => set_text(&form.name, text, window, cx),
            Field::Account(choice) => {
                let sees = |id| by.accounts().is_some_and(|list| list.get(id).is_some());
                if choice.is_some_and(|id| !sees(id)) {
                    return Err(Refusal::MissingAccount);
                }
                form.account = choice;
            }
            Field::Pack(pack) => {
                if form.item.is_some() || form.config.minecraft != metadata::GAME_VERSION {
                    return Err(Refusal::Unavailable);
                }
                if pack == form.config.preset.is_some() {
                    return Ok(());
                }
                form.config = Configuration::reference(pack);
                let name = form.name.read(cx).value();
                if name.is_empty()
                    || name == metadata::instance_label()
                    || name == i18n::PACK_DEFAULT_NAME
                {
                    let label = match pack {
                        true => i18n::PACK_DEFAULT_NAME.to_string(),
                        false => metadata::instance_label(),
                    };
                    set_text(&form.name, label, window, cx);
                }
                // The version list is only for Vanilla.
                self.leave_versions();
            }
            Field::Place(place) if form.item.is_some() => form.place = Some(place),
            Field::Place(_) => return Err(Refusal::Unavailable),
            Field::OwnMemory(_) | Field::OwnOptions(_) | Field::Jvm(_) | Field::Java(_)
                if form.item.is_none() || !form.config.playable() =>
            {
                form.release(cx);
                return Err(Refusal::Unavailable);
            }
            Field::Java(field) => {
                if let Err(refusal) = self.set_java(by, field, window, cx) {
                    if let Some(form) = &mut self.form {
                        form.release(cx);
                    }
                    return Err(refusal);
                }
            }
            Field::OwnMemory(own) => self.set_own(true, own, window, cx),
            Field::OwnOptions(own) => self.set_own(false, own, window, cx),
            Field::Jvm(field) => {
                let own = match field {
                    JvmField::Options(_) => form.own_options,
                    JvmField::Minimum(_) | JvmField::Maximum(_) => form.own_memory,
                };
                if !own {
                    form.release(cx);
                    return Err(Refusal::Unavailable);
                }
                form.jvm.set(field, window, cx);
            }
        }
        if let Some(form) = &mut self.form {
            form.release(cx);
        }
        // Text set from here is not typing, so the input does not tell.
        self.settle_name(cx);
        self.forget_refusal();
        Ok(())
    }

    fn reload_draft(&mut self, by: &Client, window: &mut Window, cx: &mut Context<Self>) -> Done {
        if !self.form_for(by, cx)?.stale {
            return Err(Refusal::Unavailable);
        }
        self.restore_screen(window, cx);
        Ok(())
    }
}

/// Setting the same text would move the cursor of whoever is typing.
pub(super) fn set_text(
    input: &Entity<InputState>,
    text: String,
    window: &mut Window,
    cx: &mut Context<Launcher>,
) {
    if input.read(cx).value() != text {
        input.update(cx, |input, cx| input.set_value(text, window, cx));
    }
}

fn set_bounds(area: WindowArea, window: &Window, cx: &mut Context<Launcher>) -> Done {
    let handle = handle(window).ok_or(Refusal::Unavailable)?;
    if !normal(handle) {
        return Err(Refusal::Unavailable);
    }
    let WindowArea {
        x,
        y,
        width,
        height,
    } = area;
    let finite = [x, y, width, height].iter().all(|n| n.is_finite());
    if !finite || width < MIN_WIDTH || height < MIN_HEIGHT {
        return Err(Refusal::InvalidArea);
    }
    let scale = window.scale_factor();
    let [x, y, width, height] = [x, y, width, height].map(|n| (n * scale).round() as i32);
    let area = Area {
        x,
        y,
        width,
        height,
    };
    if !area.on_screen() {
        return Err(Refusal::InvalidArea);
    }
    cx.spawn(async move |_, _| place(handle, area)).detach();
    Ok(())
}
