use super::*;
use crate::home::icon;
use gpui::Div;
use gpui_component::{
    Sizable,
    menu::{DropdownMenu, PopupMenuItem},
};
use launcher_core::{
    catalog::{Category, Listing, Loader, Page, Query, Source, projects},
    coordinator::{Scope, Search, SourceResult, Sources},
    tasks::Work,
};

#[derive(Default)]
struct Feed {
    active: Option<Query>,
    result: Option<Result<Page, &'static str>>,
}

impl Feed {
    fn finish(&mut self, current: &Query, result: SourceResult) {
        if self.active.take().as_ref() == Some(current) {
            self.result = Some(result.map_err(|e| e.message()));
        }
    }

    fn idle(&self) -> bool {
        self.active.is_none() && self.result.is_none()
    }

    fn page(&self) -> Option<&Page> {
        self.result.as_ref()?.as_ref().ok()
    }
    fn items(&self) -> &[Listing] {
        self.page().map_or(&[], |p| &p.items)
    }
}

const SOURCES: [Source; 2] = [Source::Modrinth, Source::CurseForge];

fn slot(source: Source) -> usize {
    match source {
        Source::Modrinth => 0,
        Source::CurseForge => 1,
    }
}

pub(super) struct Discover {
    pub open: bool,
    input: Entity<InputState>,
    query: Query,
    source: Option<Source>,
    feeds: [Feed; 2],
}

impl Discover {
    pub fn new(window: &mut Window, cx: &mut Context<Launcher>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::SEARCH_MODS));
        cx.subscribe_in(&input, window, |app, _, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && app.discover.open {
                app.submit(cx);
            }
        })
        .detach();
        Self {
            open: false,
            input,
            query: Query {
                version: Some(metadata::GAME_VERSION.into()),
                ..Default::default()
            },
            source: None,
            feeds: Default::default(),
        }
    }
    /// The source of this search, while it still matches what Discover shows.
    fn retry_slot(&self, work: &Work) -> Option<usize> {
        let Work::Search { source, query, .. } = work else {
            return None;
        };
        let i = slot(*source);
        let feed = &self.feeds[i];
        (*query == self.query
            && self.includes(i)
            && feed.active.is_none()
            && !matches!(feed.result, Some(Ok(_))))
        .then_some(i)
    }
    pub fn can_retry(&self, work: &Work) -> bool {
        self.retry_slot(work).is_some()
    }
    fn includes(&self, i: usize) -> bool {
        self.source.is_none_or(|s| s == SOURCES[i])
    }
    fn rows(&self, i: usize) -> &[Listing] {
        if self.includes(i) {
            self.feeds[i].items()
        } else {
            &[]
        }
    }
}

impl Launcher {
    pub(super) fn retry_search(&mut self, work: &Work, cx: &mut Context<Self>) {
        if let Some(i) = self.discover.retry_slot(work) {
            self.discover.feeds[i].result = None;
            self.discover.open = true;
            self.fetch_catalog(Priority::Explicit, cx);
        }
    }

    pub(super) fn show_catalog(&mut self, open: bool, cx: &mut Context<Self>) {
        self.discover.open = open;
        self.fetch_catalog(Priority::Automatic, cx);
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        self.restart_query(cx);
        self.refresh_catalog(cx);
    }

    /// Results stay valid when only the visible source changes.
    fn select_source(&mut self, source: Option<Source>, cx: &mut Context<Self>) {
        self.discover.source = source;
        if self.restart_query(cx) {
            self.refresh_catalog(cx);
        } else {
            self.fetch_catalog(Priority::Explicit, cx);
        }
    }

    /// Takes the typed text and the first page. Returns whether the query changed.
    fn restart_query(&mut self, cx: &mut Context<Self>) -> bool {
        let d = &mut self.discover;
        let query = Query {
            text: d.input.read(cx).value().trim().to_owned(),
            page: 0,
            ..d.query.clone()
        };
        let changed = query != d.query;
        d.query = query;
        changed
    }

    fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        for feed in &mut self.discover.feeds {
            feed.result = None;
        }
        self.fetch_catalog(Priority::Explicit, cx);
    }

    // One in-flight request per source. Coalesce intermediate changes to the latest query.
    fn fetch_catalog(&mut self, priority: Priority, cx: &mut Context<Self>) {
        cx.notify();
        let d = &self.discover;
        if !d.open {
            return;
        }
        let idle: Vec<Source> = SOURCES
            .into_iter()
            .enumerate()
            .filter(|&(i, _)| d.includes(i) && d.feeds[i].idle())
            .map(|(_, source)| source)
            .collect();
        let sources = match idle[..] {
            [] => return,
            [source] => Sources::One(source),
            _ => Sources::All,
        };
        let query = d.query.clone();
        let search = Search {
            sources,
            query: query.clone(),
            scope: Scope::Global,
        };
        match self.client.submit(search, priority) {
            Ok((_, parts)) => {
                for (source, reply) in parts {
                    let i = slot(source);
                    self.discover.feeds[i].active = Some(query.clone());
                    cx.spawn(async move |this, cx| {
                        let result = reply.await;
                        let _ = this.update(cx, |app, cx| {
                            let d = &mut app.discover;
                            d.feeds[i].finish(&d.query, result);
                            // Runs again only for a query changed meanwhile.
                            app.fetch_catalog(Priority::Explicit, cx);
                        });
                    })
                    .detach();
                }
            }
            Err(refusal) => {
                for source in idle {
                    self.discover.feeds[slot(source)].result = Some(Err(refusal.message()));
                }
            }
        }
    }

    fn filter<T: Clone + PartialEq + 'static>(
        &self,
        id: &'static str,
        current: T,
        options: Vec<(T, &'static str)>,
        set: fn(&mut Query, T),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let app = cx.weak_entity();
        let label = options
            .iter()
            .find(|(v, _)| *v == current)
            .map_or(id, |(_, name)| *name);
        Button::new(id)
            .small()
            .label(label)
            .child(icon("\u{e70d}").text_size(px(10.)))
            .dropdown_menu(move |mut menu, _, _| {
                for (value, name) in options.clone() {
                    let app = app.clone();
                    let checked = value == current;
                    menu = menu.item(PopupMenuItem::new(name).checked(checked).on_click(
                        move |_, _, cx| {
                            let _ = app.update(cx, |app, cx| {
                                set(&mut app.discover.query, value.clone());
                                app.submit(cx);
                            });
                        },
                    ));
                }
                menu
            })
    }

    pub(super) fn catalog(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = &self.discover;
        let q = &d.query;
        let rows = projects(d.rows(0), d.rows(1));
        let feeds = || d.feeds.iter().enumerate().filter(|(i, _)| d.includes(*i));
        let loading = feeds().any(|(_, f)| f.result.is_none());
        let more = feeds().any(|(_, f)| f.page().is_some_and(|p| p.more));
        let compact = window.viewport_size().width < px(850.);
        let mut body = v_flex()
            .flex_1()
            .min_h_0()
            .px_5()
            .py_4()
            .gap_3()
            .child(
                h_flex()
                    .gap_3()
                    .child(heading(i18n::DISCOVER_MODS))
                    .child(div().flex_1())
                    .children(
                        [
                            (None, i18n::ALL_SOURCES),
                            (Some(Source::Modrinth), "Modrinth"),
                            (Some(Source::CurseForge), "CurseForge"),
                        ]
                        .into_iter()
                        .map(|(source, name)| {
                            Button::new(source.map_or("all-sources", Source::name))
                                .small()
                                .when(source == d.source, |b| b.primary())
                                .label(name)
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.select_source(source, cx);
                                }))
                        }),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(
                        Input::new(&d.input).prefix(icon("\u{e721}").text_color(rgb(MUTED))),
                    ))
                    .child(
                        Button::new("find-mods")
                            .primary()
                            .label(i18n::SEARCH)
                            .on_click(cx.listener(|app, _, _, cx| app.submit(cx))),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        self.filter(
                            "version",
                            q.version.clone(),
                            std::iter::once((None, i18n::ALL_VERSIONS))
                                .chain(
                                    ["1.21.1", "1.21", "1.20.1", "1.19.2"]
                                        .map(|v| (Some(v.into()), v)),
                                )
                                .collect(),
                            |q, v| q.version = v,
                            cx,
                        ),
                    )
                    .child(self.filter(
                        "loader",
                        q.loader,
                        vec![
                            (None, i18n::ALL_LOADERS),
                            (Some(Loader::NeoForge), "NeoForge"),
                            (Some(Loader::Fabric), "Fabric"),
                            (Some(Loader::Forge), "Forge"),
                        ],
                        |q, v| q.loader = v,
                        cx,
                    ))
                    .child(self.filter(
                        "category",
                        q.category,
                        vec![
                            (None, i18n::ALL_CATEGORIES),
                            (Some(Category::Adventure), i18n::ADVENTURE),
                            (Some(Category::Magic), i18n::MAGIC),
                            (Some(Category::Storage), i18n::STORAGE),
                            (Some(Category::Technology), i18n::TECHNOLOGY),
                        ],
                        |q, v| q.category = v,
                        cx,
                    ))
                    .child(div().flex_1())
                    .child(self.filter(
                        "sort",
                        q.downloads,
                        vec![(false, i18n::RANK), (true, i18n::DOWNLOADS)],
                        |q, v| q.downloads = v,
                        cx,
                    )),
            );
        for (i, feed) in feeds() {
            let name = SOURCES[i].name();
            match &feed.result {
                Some(Err(error)) => {
                    body = body.child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(13.))
                                    .text_color(rgb(0xeac489))
                                    .child(format!("{name}  ·  {error}")),
                            )
                            .child(
                                Button::new(("retry", i))
                                    .small()
                                    .label(i18n::RETRY)
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.discover.feeds[i].result = None;
                                        app.fetch_catalog(Priority::Explicit, cx);
                                    })),
                            ),
                    )
                }
                None => body = body.child(muted(i18n::searching(name))),
                _ => {}
            }
        }
        body.child(
            v_flex()
                .id(("mod-results", q.page))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .gap_2()
                .when(
                    !loading && rows.is_empty() && feeds().any(|(_, f)| f.page().is_some()),
                    |el| el.child(div().p_5().child(muted(i18n::NO_MODS))),
                )
                .children(
                    rows.iter()
                        .enumerate()
                        .map(|(i, row)| project_row(i, row, compact)),
                ),
        )
        .child(
            h_flex()
                .gap_3()
                .child(muted(i18n::project_count(rows.len())))
                .child(div().flex_1())
                .child(
                    Button::new("prev")
                        .small()
                        .disabled(q.page == 0)
                        .label(i18n::PREVIOUS)
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.discover.query.page = app.discover.query.page.saturating_sub(1);
                            app.refresh_catalog(cx);
                        })),
                )
                .child(i18n::page(q.page + 1))
                .child(
                    Button::new("next")
                        .small()
                        .disabled(loading || !more)
                        .label(i18n::NEXT)
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.discover.query.page += 1;
                            app.refresh_catalog(cx);
                        })),
                ),
        )
    }
}

fn project_row(index: usize, row: &[&Listing], compact: bool) -> Div {
    let item = row[0];
    let tint = match item.source {
        Source::Modrinth => MINT,
        Source::CurseForge => 0xff996c,
    };
    h_flex()
        .flex_shrink_0()
        .p_3()
        .gap_3()
        .rounded_lg()
        .bg(rgb(PANEL))
        .border_1()
        .border_color(rgb(LINE))
        .hover(|d| d.border_color(rgb(0x47474f)))
        .when(!compact, |d| {
            d.child(
                h_flex()
                    .justify_center()
                    .size(px(48.))
                    .rounded_lg()
                    .bg(rgb(0x27272d))
                    .text_color(rgb(tint))
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(21.))
                    .child(item.title.chars().take(2).collect::<String>()),
            )
        })
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(16.))
                        .child(item.title.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(MUTED))
                        .text_size(px(13.))
                        .child(item.summary.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(tint))
                        .text_size(px(12.))
                        .child(item.author.clone()),
                ),
        )
        .child(
            v_flex()
                .gap_1()
                .items_end()
                .children(row.iter().enumerate().map(|(j, listing)| {
                    let url = listing.url();
                    h_flex()
                        .gap_2()
                        .child(muted(i18n::download_count(listing.downloads)))
                        .child(
                            Button::new(("project", index * 2 + j))
                                .small()
                                .label(listing.source.name())
                                .child(icon("\u{e8a7}").text_size(px(11.)))
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                })),
        )
}

#[cfg(test)]
impl Launcher {
    /// Fills both feeds, then narrows and widens the source.
    pub(super) fn check_source_switch(&mut self, cx: &mut Context<Self>) {
        let page = Page {
            items: vec![],
            more: true,
        };
        for feed in &mut self.discover.feeds {
            feed.result = Some(Ok(page.clone()));
        }
        self.discover.open = true;
        for source in [Some(Source::Modrinth), None] {
            self.select_source(source, cx);
            assert!(self.discover.feeds.iter().all(|f| f.page().is_some()));
        }
        assert!(self.client.tasks().is_empty());
        self.discover.query.page = 1;
        assert!(self.restart_query(cx) && !self.restart_query(cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::catalog::SourceError;
    #[test]
    fn catalog_ignores_a_late_response_after_filter_changes() {
        let old = Query::default();
        let current = Query {
            loader: Some(Loader::Fabric),
            ..old.clone()
        };
        let mut feed = Feed {
            active: Some(old),
            result: None,
        };
        feed.finish(&current, Err(SourceError::Unreachable));
        assert!(feed.active.is_none() && feed.result.is_none());
        feed.active = Some(current.clone());
        feed.finish(
            &current,
            Ok(Page {
                items: vec![],
                more: false,
            }),
        );
        assert!(feed.page().is_some());
    }
}
