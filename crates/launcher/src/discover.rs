use super::*;
use crate::home::icon;
use gpui::Div;
use gpui_component::{
    Sizable,
    menu::{DropdownMenu, PopupMenuItem},
};
use launcher_core::{
    catalog::{Category, Listing, Loader, Page, Query, Source, projects},
    coordinator::{CatalogFilter, Done, Permission, Scope, Search, SourceResult, Sources, Turn},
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

const VERSIONS: [&str; 4] = ["1.21.1", "1.21", "1.20.1", "1.19.2"];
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
    /// Who asked for the current query. Its permissions cover the searches.
    by: Option<Client>,
}

impl Discover {
    pub fn new(window: &mut Window, cx: &mut Context<Launcher>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::SEARCH_MODS));
        cx.subscribe_in(&input, window, |app, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                app.search_typed(window, cx);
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
            by: None,
        }
    }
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
    fn shown(&self) -> impl Iterator<Item = (usize, &Feed)> {
        let feeds = self.feeds.iter().enumerate();
        feeds.filter(|(i, _)| self.includes(*i))
    }
    fn loading(&self) -> bool {
        self.shown().any(|(_, feed)| feed.result.is_none())
    }
    fn more(&self) -> bool {
        self.shown()
            .any(|(_, feed)| feed.page().is_some_and(|p| p.more))
    }
    /// The controls exist only on this screen.
    fn visible(&self) -> Done {
        match self.open {
            true => Ok(()),
            false => Err(Refusal::Unavailable),
        }
    }
    fn typed(&self, cx: &gpui::App) -> Query {
        Query {
            text: self.input.read(cx).value().trim().to_owned(),
            page: 0,
            ..self.query.clone()
        }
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
    pub(super) fn retry_search(
        &mut self,
        by: &Client,
        source: Source,
        cx: &mut Context<Self>,
    ) -> Done {
        let d = &mut self.discover;
        d.feeds[slot(source)].result = None;
        d.open = true;
        let (query, source) = (d.query.clone(), d.source);
        self.request_catalog(by, query, source, false, cx)
    }

    pub(super) fn retry_source(
        &mut self,
        by: &Client,
        source: Source,
        cx: &mut Context<Self>,
    ) -> Done {
        let d = &self.discover;
        let i = slot(source);
        if !d.open || !d.includes(i) || !matches!(d.feeds[i].result, Some(Err(_))) {
            return Err(Refusal::Unavailable);
        }
        self.retry_search(by, source, cx)
    }

    pub(super) fn show_view(
        &mut self,
        by: &Client,
        view: View,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        let discover = view == View::Discover;
        if matches!(view, View::Accounts | View::Settings) && !self.ready() {
            return Err(Refusal::Unavailable);
        }
        let search = discover && self.discover.shown().any(|(_, feed)| feed.idle());
        if search && !by.has(Permission::Search) {
            return Err(Refusal::Denied);
        }
        if view == View::Settings && self.settings.open {
            return Ok(());
        }
        if self.ask_to_leave(by, WindowAction::Show(view), window, cx)? {
            return Ok(());
        }
        self.form.take_if(|form| form.item.is_some());
        if self.stuck {
            self.clear_message();
        }
        if search {
            self.discover.by = Some(by.clone());
        }
        self.discover.open = discover;
        self.accounts.open = view == View::Accounts;
        self.settings.open = view == View::Settings;
        self.fetch_catalog(Priority::Automatic, cx)
    }

    fn search_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.discover.input.read(cx).value().to_string();
        self.act(WindowAction::SearchCatalog(text), window, cx);
    }

    pub(super) fn search_catalog(
        &mut self,
        by: &Client,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Done {
        self.discover.visible()?;
        actions::set_text(&self.discover.input, text, window, cx);
        let (query, source) = (self.discover.typed(cx), self.discover.source);
        self.request_catalog(by, query, source, true, cx)
    }

    pub(super) fn filter_catalog(
        &mut self,
        by: &Client,
        filter: CatalogFilter,
        cx: &mut Context<Self>,
    ) -> Done {
        self.discover.visible()?;
        let mut query = self.discover.typed(cx);
        let mut source = self.discover.source;
        let mut refresh = true;
        match filter {
            CatalogFilter::Source(only) => {
                source = only;
                refresh = query != self.discover.query;
            }
            CatalogFilter::Version(version) => {
                let listed = |v: &str| VERSIONS.contains(&v);
                if !version.as_deref().is_none_or(listed) {
                    return Err(Refusal::Unavailable);
                }
                query.version = version;
            }
            CatalogFilter::Loader(loader) => query.loader = loader,
            CatalogFilter::Category(category) => query.category = category,
            CatalogFilter::Downloads(downloads) => query.downloads = downloads,
        }
        self.request_catalog(by, query, source, refresh, cx)
    }

    pub(super) fn page_catalog(&mut self, by: &Client, turn: Turn, cx: &mut Context<Self>) -> Done {
        let d = &self.discover;
        d.visible()?;
        let page = match turn {
            Turn::Previous => d.query.page.checked_sub(1),
            Turn::Next => (!d.loading() && d.more()).then_some(d.query.page + 1),
        };
        let query = Query {
            page: page.ok_or(Refusal::Unavailable)?,
            ..d.query.clone()
        };
        self.request_catalog(by, query, d.source, true, cx)
    }

    pub(super) fn project_url(&self, source: Source, id: &str) -> Result<String, Refusal> {
        let d = &self.discover;
        d.visible()?;
        let row = d.rows(slot(source)).iter().find(|item| item.id == id);
        Ok(row.ok_or(Refusal::NotListed)?.url())
    }

    /// Changes nothing if it needs a search that `by` may not start.
    fn request_catalog(
        &mut self,
        by: &Client,
        query: Query,
        source: Option<Source>,
        refresh: bool,
        cx: &mut Context<Self>,
    ) -> Done {
        let d = &mut self.discover;
        let starts = SOURCES.iter().zip(&d.feeds).any(|(name, feed)| {
            source.is_none_or(|source| source == *name) && (refresh || feed.idle())
        });
        if starts {
            if !by.has(Permission::Search) {
                return Err(Refusal::Denied);
            }
            d.by = Some(by.clone());
        }
        d.query = query;
        d.source = source;
        if refresh {
            for feed in &mut d.feeds {
                feed.result = None;
            }
        }
        self.fetch_catalog(Priority::Explicit, cx)
    }

    fn fetch_catalog(&mut self, priority: Priority, cx: &mut Context<Self>) -> Done {
        cx.notify();
        let d = &self.discover;
        if !d.open {
            return Ok(());
        }
        let idle: Vec<Source> = SOURCES
            .into_iter()
            .enumerate()
            .filter(|&(i, _)| d.includes(i) && d.feeds[i].idle())
            .map(|(_, source)| source)
            .collect();
        let sources = match idle[..] {
            [] => return Ok(()),
            [source] => Sources::One(source),
            _ => Sources::All,
        };
        let query = d.query.clone();
        let search = Search {
            sources,
            query: query.clone(),
            scope: Scope::Global,
        };
        let by = d.by.as_ref().unwrap_or(&self.client);
        // A later search is a new step, so the window permission still counts.
        let started = match by.has(Permission::Window) {
            true => by.submit(search, priority),
            false => Err(Refusal::Denied),
        };
        match started {
            Ok((_, parts)) => {
                for (source, reply) in parts {
                    let i = slot(source);
                    self.discover.feeds[i].active = Some(query.clone());
                    cx.spawn(async move |this, cx| {
                        let result = reply.await;
                        let _ = this.update(cx, |app, cx| {
                            let d = &mut app.discover;
                            d.feeds[i].finish(&d.query, result);
                            let _ = app.fetch_catalog(Priority::Explicit, cx);
                        });
                    })
                    .detach();
                }
                Ok(())
            }
            Err(refusal) => {
                for source in idle {
                    self.discover.feeds[slot(source)].result = Some(Err(refusal.message()));
                }
                Err(refusal)
            }
        }
    }

    fn filter<T: Clone + PartialEq + 'static>(
        &self,
        id: &'static str,
        current: T,
        options: Vec<(T, &'static str)>,
        set: fn(T) -> CatalogFilter,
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
                        move |_, window, cx| {
                            let _ = app.update(cx, |app, cx| {
                                let filter = set(value.clone());
                                app.act(WindowAction::FilterCatalog(filter), window, cx);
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
        let (loading, more) = (d.loading(), d.more());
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
                                .on_click(cx.listener(move |app, _, w, cx| {
                                    let filter = CatalogFilter::Source(source);
                                    app.act(WindowAction::FilterCatalog(filter), w, cx);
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
                            .on_click(cx.listener(|app, _, w, cx| app.search_typed(w, cx))),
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
                                .chain(VERSIONS.map(|v| (Some(v.into()), v)))
                                .collect(),
                            CatalogFilter::Version,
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
                        CatalogFilter::Loader,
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
                        CatalogFilter::Category,
                        cx,
                    ))
                    .child(div().flex_1())
                    .child(self.filter(
                        "sort",
                        q.downloads,
                        vec![(false, i18n::RANK), (true, i18n::DOWNLOADS)],
                        CatalogFilter::Downloads,
                        cx,
                    )),
            );
        for (i, feed) in d.shown() {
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
                                    .on_click(cx.listener(move |app, _, w, cx| {
                                        app.act(WindowAction::RetrySource(SOURCES[i]), w, cx);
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
                    !loading && rows.is_empty() && d.shown().any(|(_, f)| f.page().is_some()),
                    |el| el.child(div().p_5().child(muted(i18n::NO_MODS))),
                )
                .children(
                    rows.iter()
                        .enumerate()
                        .map(|(i, row)| project_row(i, row, compact, cx)),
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
                        .on_click(cx.listener(|app, _, w, cx| {
                            app.act(WindowAction::PageCatalog(Turn::Previous), w, cx);
                        })),
                )
                .child(i18n::page(q.page + 1))
                .child(
                    Button::new("next")
                        .small()
                        .disabled(loading || !more)
                        .label(i18n::NEXT)
                        .on_click(cx.listener(|app, _, w, cx| {
                            app.act(WindowAction::PageCatalog(Turn::Next), w, cx);
                        })),
                ),
        )
    }
}

fn project_row(index: usize, row: &[&Listing], compact: bool, cx: &mut Context<Launcher>) -> Div {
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
                    let (source, id) = (listing.source, listing.id.clone());
                    h_flex()
                        .gap_2()
                        .child(muted(i18n::download_count(listing.downloads)))
                        .child(
                            Button::new(("project", index * 2 + j))
                                .small()
                                .label(listing.source.name())
                                .child(icon("\u{e8a7}").text_size(px(11.)))
                                .on_click(cx.listener(move |app, _, w, cx| {
                                    let id = id.clone();
                                    app.act(WindowAction::OpenProject { source, id }, w, cx)
                                })),
                        )
                })),
        )
}

#[cfg(test)]
impl Discover {
    pub(super) fn found(&self, source: Source) -> Option<Vec<Listing>> {
        self.feeds[slot(source)].page().map(|p| p.items.clone())
    }

    pub(super) fn describe(&self, cx: &gpui::App) -> String {
        let feeds = self.feeds.each_ref().map(|feed| match &feed.result {
            Some(Ok(page)) => format!("{} {}", page.items.len(), page.more),
            Some(Err(error)) => error.to_string(),
            None => "none".into(),
        });
        let text = self.input.read(cx).value();
        let Self {
            open,
            query,
            source,
            ..
        } = self;
        format!("{open} {text} {query:?} {source:?} {feeds:?}")
    }
}

#[cfg(test)]
impl Launcher {
    pub(super) fn check_source_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = Page {
            items: vec![],
            more: true,
        };
        for feed in &mut self.discover.feeds {
            feed.result = Some(Ok(page.clone()));
        }
        self.discover.open = true;
        for source in [Some(Source::Modrinth), None] {
            let filter = CatalogFilter::Source(source);
            self.act(WindowAction::FilterCatalog(filter), window, cx);
            assert!(self.discover.feeds.iter().all(|f| f.page().is_some()));
        }
        assert!(self.client.tasks().is_empty());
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
