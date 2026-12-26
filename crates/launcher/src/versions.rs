use super::*;
use gpui_component::Sizable;
use launcher_core::{
    coordinator::{Done, Permission, Turn, VersionFilter},
    queue::Stop,
    versions::{Catalog, Kind, Version},
};
use std::sync::Arc;

const PAGE: usize = 10;

struct Check {
    task: TaskId,
    id: String,
}

pub(super) struct Picker {
    pub open: bool,
    pub search: Entity<InputState>,
    catalog: Option<Arc<Catalog>>,
    error: Option<String>,
    loading: bool,
    checking: Option<Check>,
    kind: Option<Kind>,
    page: usize,
}

impl Picker {
    pub fn can_load(&self) -> bool {
        !self.loading
    }

    pub fn can_check(&self) -> bool {
        self.open && self.checking.is_none()
    }

    pub fn new(window: &mut Window, cx: &mut Context<Launcher>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::SEARCH_VERSIONS));
        cx.subscribe_in(&search, window, |app, input, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                let filter = VersionFilter::Text(input.read(cx).value().to_string());
                app.act(WindowAction::FilterVersions(filter), window, cx);
            }
        })
        .detach();
        Self {
            open: false,
            search,
            catalog: None,
            error: None,
            loading: false,
            checking: None,
            kind: Some(Kind::Release),
            page: 0,
        }
    }
}

impl Launcher {
    pub(super) fn open_versions(
        &mut self,
        by: &Client,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        let vanilla = |form: &&Form| form.item.is_none() && form.config.loader.is_none();
        let form = self.form.as_ref().filter(vanilla);
        if form.is_none_or(|form| form.saving) {
            return Err(Refusal::Unavailable);
        }
        let load = self.versions.catalog.is_none() && self.versions.can_load();
        if load && !by.has(Permission::Versions) {
            return Err(Refusal::Denied);
        }
        if self.ask_to_leave(by, WindowAction::OpenVersions, window, cx)? {
            return Ok(());
        }
        self.versions.open = true;
        self.show_home();
        match load {
            true => self.load_versions(by, Priority::Automatic, cx),
            false => Ok(()),
        }
    }

    pub(super) fn leave_versions(&mut self) {
        self.cancel_check();
        self.versions.open = false;
    }

    /// Leaving a check drops the choice, which belongs to the form.
    pub(super) fn release_check(&mut self, by: &Client, cx: &gpui::App) -> Done {
        if !self.versions.open {
            return Err(Refusal::Unavailable);
        }
        if self.versions.checking.is_some() {
            self.guard_form(by, cx)?;
        }
        self.cancel_check();
        Ok(())
    }

    pub(super) fn refresh_versions(&mut self, by: &Client, cx: &mut Context<Self>) -> Done {
        if !self.versions.open {
            return Err(Refusal::Unavailable);
        }
        self.load_versions(by, Priority::Explicit, cx)
    }

    pub(super) fn filter_versions(
        &mut self,
        by: &Client,
        filter: VersionFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        self.release_check(by, cx)?;
        self.versions.page = 0;
        match filter {
            VersionFilter::Text(text) => {
                actions::set_text(&self.versions.search, text, window, cx);
            }
            VersionFilter::Kind(kind) => self.versions.kind = kind,
        }
        Ok(())
    }

    pub(super) fn page_versions(
        &mut self,
        by: &Client,
        turn: Turn,
        cx: &mut Context<Self>,
    ) -> Done {
        let page = self.versions.page;
        let page = match turn {
            Turn::Previous => page.checked_sub(1),
            Turn::Next => Some(page + 1).filter(|p| p * PAGE < self.version_rows(cx).len()),
        };
        let page = page.ok_or(Refusal::Unavailable)?;
        self.release_check(by, cx)?;
        self.versions.page = page;
        Ok(())
    }

    fn version_rows(&self, cx: &gpui::App) -> Vec<&Version> {
        let picker = &self.versions;
        let query = picker.search.read(cx).value().trim().to_ascii_lowercase();
        let versions = picker.catalog.iter().flat_map(|c| &c.versions);
        versions
            .filter(|v| v.matches(&query, picker.kind))
            .collect()
    }

    fn cancel_check(&mut self) {
        if let Some(check) = self.versions.checking.take() {
            self.client.cancel(check.task);
        }
        self.versions.error = None;
    }

    pub(super) fn load_versions(
        &mut self,
        by: &Client,
        priority: Priority,
        cx: &mut Context<Self>,
    ) -> Done {
        if !self.ready() || !self.versions.can_load() {
            return Err(Refusal::Unavailable);
        }
        cx.notify();
        let picker = &mut self.versions;
        let Pending { reply, .. } = match by.load_versions(priority) {
            Ok(pending) => pending,
            Err(refusal) => {
                picker.error = Some(refusal.message().into());
                return Err(refusal);
            }
        };
        picker.loading = true;
        picker.error = None;
        cx.spawn(async move |this, cx| {
            let result = reply.await;
            let _ = this.update(cx, |app, cx| {
                let picker = &mut app.versions;
                picker.loading = false;
                match result {
                    Ok(catalog) => {
                        picker.catalog = Some(catalog);
                        picker.page = 0;
                    }
                    Err(Stop::Canceled) if picker.catalog.is_some() => {}
                    Err(Stop::Canceled) => picker.error = Some(i18n::LOAD_CANCELED.into()),
                    Err(stop) => picker.error = Some(stop.message()),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    pub(super) fn check_selection(
        &mut self,
        by: &Client,
        id: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Done {
        let form = self.form_for(by, cx)?;
        if form.item.is_some() || form.config.loader.is_some() || !self.ready() {
            return Err(Refusal::Unavailable);
        }
        let current = self.versions.checking.as_ref();
        if current.is_some_and(|check| check.id == id) {
            return Ok(());
        }
        self.cancel_check();
        cx.notify();
        if self.versions.catalog.is_none() && self.versions.can_load() {
            let _ = self.load_versions(by, Priority::Explicit, cx);
        }
        let Pending { task, reply } = match by.check_version(&id, Priority::Explicit) {
            Ok(pending) => pending,
            Err(refusal) => {
                self.versions.error = Some(refusal.message().into());
                return Err(refusal);
            }
        };
        self.versions.checking = Some(Check {
            task,
            id: id.clone(),
        });
        let by = by.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = reply.await;
            let _ = this.update_in(cx, |app, w, cx| {
                let picker = &mut app.versions;
                if picker.checking.as_ref().is_none_or(|c| c.task != task) {
                    return;
                }
                picker.checking = None;
                match result {
                    // The permission or the form may have changed during the check.
                    Ok(()) if !by.has(Permission::Window) => {}
                    Ok(()) => {
                        let _ = app.choose(&by, &id, w, cx);
                    }
                    Err(Stop::Canceled) => {}
                    Err(stop) => picker.error = Some(stop.message()),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    fn choose(
        &mut self,
        by: &Client,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        let form = self.form_for(by, cx)?;
        if form.item.is_some() || form.config.loader.is_some() {
            return Err(Refusal::Unavailable);
        }
        let name = form.name.read(cx).value();
        let default_name = name.is_empty() || name == form.config.label();
        form.config.minecraft = id.to_owned();
        if default_name {
            form.name.update(cx, |input, cx| {
                input.set_value(form.config.label(), window, cx)
            });
        }
        self.versions.open = false;
        self.settle_name(cx);
        Ok(())
    }

    pub(super) fn version_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let picker = &self.versions;
        let rows = self.version_rows(cx);
        let count = rows.len();
        let origin = if picker.catalog.as_ref().is_some_and(|c| c.cached) {
            i18n::CACHED
        } else {
            "Mojang"
        };
        let page = picker.page;
        let status = if let Some(check) = &picker.checking {
            i18n::checking(&check.id)
        } else if picker.loading {
            i18n::LOADING_VERSIONS.to_string()
        } else {
            i18n::version_count(origin, count)
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_3()
            .py_4()
            .child(
                h_flex()
                    .gap_3()
                    .child(heading(i18n::VERSIONS))
                    .child(div().flex_1())
                    .child(
                        Button::new("refresh-versions")
                            .small()
                            .disabled(picker.loading)
                            .label(i18n::REFRESH)
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.act(WindowAction::LoadVersions, w, cx)
                            })),
                    )
                    .child(
                        Button::new("back-versions")
                            .small()
                            .label(i18n::BACK)
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.act(WindowAction::CloseVersions, w, cx)
                            })),
                    ),
            )
            .child(muted(i18n::COMPATIBILITY_HINT))
            .when_some(picker.error.clone(), |el, message| {
                el.child(div().text_color(rgb(ERROR)).child(message))
            })
            .child(Input::new(&picker.search))
            .child(
                h_flex().flex_wrap().gap_1().children(
                    [
                        None,
                        Some(Kind::Release),
                        Some(Kind::Snapshot),
                        Some(Kind::PreRelease),
                        Some(Kind::Candidate),
                        Some(Kind::Alpha),
                        Some(Kind::Beta),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, kind)| {
                        Button::new(("version-kind", i))
                            .small()
                            .when(picker.kind == kind, |b| b.primary())
                            .label(kind.map_or(i18n::ALL, Kind::label))
                            .on_click(cx.listener(move |app, _, w, cx| {
                                let filter = VersionFilter::Kind(kind);
                                app.act(WindowAction::FilterVersions(filter), w, cx)
                            }))
                    }),
                ),
            )
            .child(
                v_flex()
                    .id(("versions", page))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_1()
                    .children(
                        rows.into_iter()
                            .skip(page * PAGE)
                            .take(PAGE)
                            .enumerate()
                            .map(|(i, version)| {
                                let id = version.id.clone();
                                let selected =
                                    self.form.as_ref().is_some_and(|f| f.config.minecraft == id);
                                h_flex()
                                    .flex_shrink_0()
                                    .px_4()
                                    .py_2()
                                    .rounded_lg()
                                    .gap_3()
                                    .bg(rgb(PANEL))
                                    .child(
                                        div().font_weight(FontWeight::SEMIBOLD).child(id.clone()),
                                    )
                                    .child(muted(version.kind.label()))
                                    .child(div().flex_1())
                                    .child(
                                        Button::new(("choose-version", i))
                                            .small()
                                            .when(selected, |b| b.primary())
                                            .label(if selected {
                                                i18n::SELECTED
                                            } else {
                                                i18n::SELECT
                                            })
                                            .on_click(cx.listener(move |app, _, w, cx| {
                                                app.act(
                                                    WindowAction::ChooseVersion(id.clone()),
                                                    w,
                                                    cx,
                                                )
                                            })),
                                    )
                            }),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(div().flex_1().child(muted(status)))
                    .child(
                        Button::new("versions-prev")
                            .small()
                            .disabled(page == 0)
                            .label(i18n::PREVIOUS)
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.act(WindowAction::PageVersions(Turn::Previous), w, cx)
                            })),
                    )
                    .child(format!("{} / {}", page + 1, count.div_ceil(PAGE).max(1)))
                    .child(
                        Button::new("versions-next")
                            .small()
                            .disabled((page + 1) * PAGE >= count)
                            .label(i18n::NEXT)
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.act(WindowAction::PageVersions(Turn::Next), w, cx)
                            })),
                    ),
            )
    }
}

#[cfg(test)]
impl Picker {
    pub(super) fn describe(&self, cx: &gpui::App) -> String {
        let text = self.search.read(cx).value();
        let listed = self.catalog.as_ref().map_or(0, |c| c.versions.len());
        let checking = self.checking.as_ref().map(|check| &check.id);
        let Self {
            open,
            error,
            loading,
            kind,
            page,
            ..
        } = self;
        format!("{open} {text} {listed} {checking:?} {error:?} {loading} {kind:?} {page}")
    }
}
