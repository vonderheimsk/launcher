use super::*;
use gpui_component::Sizable;
use launcher_core::{
    tasks::{State, Work},
    versions::Kind,
};
use launcher_platform::versions::Catalog;

const PAGE: usize = 10;

fn outcome<T>(result: &Result<T, String>) -> State {
    match result {
        Ok(_) => State::Succeeded,
        Err(e) => State::Failed(e.clone()),
    }
}

pub(super) struct Picker {
    pub open: bool,
    search: Entity<InputState>,
    catalog: Option<Catalog>,
    error: Option<String>,
    loading: bool,
    checking: Option<String>,
    revision: u64,
    kind: Option<Kind>,
    page: usize,
}

impl Picker {
    fn cancel_selection(&mut self) {
        self.revision += 1;
        self.error = None;
    }

    pub fn can_load(&self) -> bool {
        !self.loading && self.checking.is_none()
    }

    pub fn can_check(&self) -> bool {
        self.open && !self.loading && self.checking.is_none()
    }

    pub fn new(window: &mut Window, cx: &mut Context<Launcher>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::SEARCH_VERSIONS));
        cx.subscribe_in(&search, window, |app, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                app.versions.cancel_selection();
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
            revision: 0,
            kind: Some(Kind::Release),
            page: 0,
        }
    }
}

impl Launcher {
    pub(super) fn open_versions(&mut self, cx: &mut Context<Self>) {
        self.versions.open = true;
        if self.versions.catalog.is_none() {
            self.load_versions(cx);
        }
        cx.notify();
    }

    pub(super) fn load_versions(&mut self, cx: &mut Context<Self>) {
        let Some(db) = &self.db else { return };
        if !self.versions.can_load() {
            return;
        }
        let root = db.root().to_owned();
        let tracked = match self.client.track(Work::LoadVersions, None) {
            Ok(tracked) => tracked,
            Err(refusal) => {
                self.versions.error = Some(refusal.message().into());
                cx.notify();
                return;
            }
        };
        self.versions.loading = true;
        self.versions.error = None;
        let task = cx.background_executor().spawn(async move {
            let result = launcher_platform::versions::catalog(&root).map_err(|e| e.to_string());
            tracked.finish(outcome(&result));
            result
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                let picker = &mut app.versions;
                picker.loading = false;
                match result {
                    Ok(catalog) => {
                        picker.catalog = Some(catalog);
                        picker.page = 0;
                    }
                    Err(message) => picker.error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn check_selection(&mut self, id: String, window: &Window, cx: &mut Context<Self>) {
        let Some(db) = &self.db else { return };
        let picker = &mut self.versions;
        if picker.checking.is_some() || picker.loading {
            return;
        }
        let tracked = match self.client.track(Work::CheckVersion(id.clone()), None) {
            Ok(tracked) => tracked,
            Err(refusal) => {
                picker.error = Some(refusal.message().into());
                cx.notify();
                return;
            }
        };
        picker.checking = Some(id.clone());
        picker.error = None;
        let revision = picker.revision;
        let root = db.root().to_owned();
        let task = cx.background_executor().spawn(async move {
            let result = launcher_platform::check_version(&root, &id).map_err(|e| e.to_string());
            tracked.finish(outcome(&result));
            (id, result)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (id, result) = task.await;
            let _ = this.update_in(cx, |app, w, cx| {
                let picker = &mut app.versions;
                picker.checking = None;
                if picker.open && picker.revision == revision {
                    match result {
                        Ok(()) => app.choose(&id, w, cx),
                        Err(error) => picker.error = Some(error),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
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
        let busy = picker.loading || picker.checking.is_some();
        let status = if let Some(id) = &picker.checking {
            i18n::checking(id)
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
                            .disabled(busy)
                            .label(i18n::REFRESH)
                            .on_click(cx.listener(|app, _, _, cx| app.load_versions(cx))),
                    )
                    .child(
                        Button::new("back-versions")
                            .small()
                            .label(i18n::BACK)
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.versions.cancel_selection();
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
                                app.versions.cancel_selection();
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
                                            .disabled(busy)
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
                                app.versions.cancel_selection();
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
                                app.versions.cancel_selection();
                                app.versions.page += 1;
                                cx.notify();
                            })),
                    ),
            )
    }
}
