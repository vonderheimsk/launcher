use super::*;
use launcher_core::coordinator::{
    CloseAnswer, Done, Field, Layout, Permission, Side, View, WindowArea,
};
use launcher_platform::window::{Area, normal, place, restore};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// The smallest window, as in `WindowOptions`.
pub(super) const MIN_WIDTH: f32 = 660.;
pub(super) const MIN_HEIGHT: f32 = 565.;

fn handle(window: &Window) -> Option<isize> {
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
        if let Err(refusal @ (Refusal::MissingProject | Refusal::NotListed)) = done {
            self.fail(refusal.message().into());
        }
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
        if self.closing.is_some() && !frame {
            return Err(Refusal::Unavailable);
        }
        // The screen may be a moment behind.
        self.sync();
        match action {
            FilterLibrary(text) => set_text(&self.search, text, window, cx),
            ArrangeLibrary(layout) => self.list_view = layout == Layout::List,
            OpenDraft(id) => return self.open_draft(by, id, window, cx),
            SetDraft(field) => return self.set_draft(by, field, window, cx),
            ReloadDraft => return self.reload_draft(by, window, cx),
            DiscardDraft => {
                if self.items.is_empty() {
                    return Err(Refusal::Unavailable);
                }
                self.form_for(by)?;
                self.leave_versions();
                self.form = None;
                self.message.clear();
            }
            Show(view) => return self.show_view(by, view == View::Discover, cx),
            OpenVersions => return self.open_versions(by, cx),
            CloseVersions => {
                self.release_check(by)?;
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
            PlaceTasks(side) => self.tasks_top = side == Side::Top,
            CloseWindow => {
                if !by.owner() {
                    self.guard_form(by)?;
                }
                self.request_close(window, cx);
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
    pub(super) fn guard_form(&self, by: &Client) -> Done {
        let starter = self.form.as_ref().and_then(|form| form.starter);
        if !by.owner() && starter.is_some_and(|starter| starter != by.id()) {
            return Err(Refusal::FormInUse);
        }
        Ok(())
    }

    /// The form, if `by` may change it now.
    pub(super) fn form_for(&mut self, by: &Client) -> Result<&mut Form, Refusal> {
        self.guard_form(by)?;
        let form = self.form.as_mut().ok_or(Refusal::Unavailable)?;
        if let Some(target) = form.target
            && !by.has(Permission::Instance(target.instance))
        {
            return Err(Refusal::Denied);
        }
        if form.saving {
            return Err(Refusal::Unavailable);
        }
        if by.owner() {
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
        self.guard_form(by)?;
        let saving = self.form.as_ref().is_some_and(|form| form.saving);
        if saving || self.job.is_some() || !self.ready() {
            return Err(Refusal::Unavailable);
        }
        let item = match id {
            Some(id) => Some(self.item(id).ok_or(Refusal::MissingProject)?),
            None => None,
        };
        self.leave_versions();
        self.discover.open = false;
        self.edit(item.as_ref(), Some(by.id()), window, cx);
        Ok(())
    }

    fn item(&self, id: i64) -> Option<Instance> {
        self.items.iter().find(|item| item.id == id).cloned()
    }

    fn set_draft(
        &mut self,
        by: &Client,
        field: Field,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        let form = self.form_for(by)?;
        match field {
            Field::Name(text) => set_text(&form.name, text, window, cx),
            Field::Player(text) => set_text(&form.player, text, window, cx),
            Field::Pack(pack) => {
                if form.target.is_some() || form.config.minecraft != metadata::GAME_VERSION {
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
        }
        Ok(())
    }

    fn reload_draft(&mut self, by: &Client, window: &mut Window, cx: &mut Context<Self>) -> Done {
        let form = self.form_for(by)?;
        let (starter, target) = (form.starter, form.target);
        if !form.stale {
            return Err(Refusal::Unavailable);
        }
        self.sync();
        let item = target.and_then(|target| self.item(target.instance));
        let item = item.ok_or(Refusal::MissingProject)?;
        self.edit(Some(&item), starter, window, cx);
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
