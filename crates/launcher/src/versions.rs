use super::*;
use gpui_component::Sizable;
use launcher_core::{
    coordinator::Pending,
    queue::Stop,
    versions::{Catalog, Kind},
};

const PAGE: usize = 10;

/// The check whose result may still change the draft.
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
        cx.subscribe_in(&search, window, |app, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                app.cancel_check();
                app.versions.page = 0;
                cx.notify();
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
    pub(super) fn open_versions(&mut self, cx: &mut Context<Self>) {
        self.versions.open = true;
        if self.versions.catalog.is_none() {
            self.load_versions(Priority::Automatic, cx);
        }
        cx.notify();
    }

    /// Its result can no longer change the draft, even if it already arrived.
    pub(super) fn cancel_check(&mut self) {
        if let Some(check) = self.versions.checking.take() {
            self.client.cancel(check.task);
        }
        self.versions.error = None;
    }

    pub(super) fn load_versions(&mut self, priority: Priority, cx: &mut Context<Self>) {
        if self.db.is_none() || !self.versions.can_load() {
            return;
        }
        cx.notify();
        let picker = &mut self.versions;
        let Pending { reply, .. } = match self.client.load_versions(priority) {
            Ok(pending) => pending,
            Err(refusal) => {
                picker.error = Some(refusal.message().into());
                return;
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
                    Err(Stop::Failed(message)) => picker.error = Some(message),
                    // The list already shown stays valid.
                    Err(Stop::Canceled) if picker.catalog.is_some() => {}
                    Err(Stop::Canceled) => picker.error = Some(i18n::LOAD_CANCELED.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Replaces the current check, unless it is already checking this version.
    pub(super) fn check_selection(&mut self, id: String, window: &Window, cx: &mut Context<Self>) {
        let current = self.versions.checking.as_ref();
        if self.db.is_none() || current.is_some_and(|check| check.id == id) {
            return;
        }
        self.cancel_check();
        cx.notify();
        // The check joins this load, so the screen also receives the list.
        if self.versions.catalog.is_none() {
            self.load_versions(Priority::Explicit, cx);
        }
        let Pending { task, reply } = match self.client.check_version(&id, Priority::Explicit) {
            Ok(pending) => pending,
            Err(refusal) => {
                self.versions.error = Some(refusal.message().into());
                return;
            }
        };
        self.versions.checking = Some(Check {
            task,
            id: id.clone(),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = reply.await;
            let _ = this.update_in(cx, |app, w, cx| {
                let picker = &mut app.versions;
                if picker.checking.as_ref().is_none_or(|c| c.task != task) {
                    return;
                }
                picker.checking = None;
                match result {
                    Ok(()) => app.choose(&id, w, cx),
                    Err(Stop::Failed(error)) => picker.error = Some(error),
                    Err(Stop::Canceled) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn choose(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut() else {
            return;
        };
        if form.id.is_some() || form.config.loader.is_some() {
            return;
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
        cx.notify();
    }

    pub(super) fn version_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let picker = &self.versions;
        let query = picker.search.read(cx).value().trim().to_ascii_lowercase();
        let rows: Vec<_> = picker
            .catalog
            .iter()
            .flat_map(|c| &c.versions)
            .filter(|v| v.matches(&query, picker.kind))
            .collect();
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
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.load_versions(Priority::Explicit, cx)
                            })),
                    )
                    .child(
                        Button::new("back-versions")
                            .small()
                            .label(i18n::BACK)
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.cancel_check();
                                app.versions.open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(muted(i18n::COMPATIBILITY_HINT))
            .when_some(picker.error.clone(), |el, message| {
                el.child(div().text_color(rgb(0xff9f92)).child(message))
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
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.cancel_check();
                                app.versions.kind = kind;
                                app.versions.page = 0;
                                cx.notify();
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
                                                app.check_selection(id.clone(), w, cx)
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
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.cancel_check();
                                app.versions.page = app.versions.page.saturating_sub(1);
                                cx.notify();
                            })),
                    )
                    .child(format!("{} / {}", page + 1, count.div_ceil(PAGE).max(1)))
                    .child(
                        Button::new("versions-next")
                            .small()
                            .disabled((page + 1) * PAGE >= count)
                            .label(i18n::NEXT)
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.cancel_check();
                                app.versions.page += 1;
                                cx.notify();
                            })),
                    ),
            )
    }
}
