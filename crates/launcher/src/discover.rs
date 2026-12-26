use super::*;
use crate::home::icon;
use gpui::{AnyElement, Role, ScrollHandle};
use gpui_component::menu::PopupMenuItem;
use launcher_core::{
    catalog::{Category, Listing, Loader, Page, Query, Source, projects},
    coordinator::{CatalogFilter, Done, Permission, Scope, Search, SourceResult, Sources, Turn},
    tasks::Work,
};

#[derive(Default)]
struct Feed {
    active: Option<Query>,
    result: Option<Result<Page, &'static str>>,
    /// The results before the current search, until new ones arrive or every source fails.
    old: Vec<Listing>,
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
    /// Starts over. Results that were on screen stay until an answer arrives.
    fn restart(&mut self) {
        if let Some(Ok(page)) = self.result.take() {
            self.old = page.items;
        }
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
    scroll: ScrollHandle,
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
            scroll: ScrollHandle::new(),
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
    /// The previous results of a source, while they still wait for the current search.
    fn old(&self, i: usize) -> &[Listing] {
        match self.waits() && self.includes(i) {
            true => &self.feeds[i].old,
            false => &[],
        }
    }
    fn waits(&self) -> bool {
        let mut feeds = self.shown();
        self.loading() && feeds.all(|(_, feed)| feed.page().is_none())
    }
    /// One page replaces everything that was on screen.
    fn answered(&mut self) {
        if !self.waits() {
            self.feeds.iter_mut().for_each(|feed| feed.old.clear());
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
        // From the draft itself, the library is the way out. Other screens return to the draft.
        let draft = self.form.as_ref().is_some_and(|form| form.item.is_none());
        if view == View::Home && self.at_home() && draft && !self.items.is_empty() {
            self.form_for(by, cx)?;
            self.leave_versions();
            self.form = None;
        }
        self.form.take_if(|form| form.item.is_some());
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
            d.feeds.iter_mut().for_each(Feed::restart);
            d.scroll.set_offset(Default::default());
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
                            d.answered();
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
                self.discover.answered();
                Err(refusal)
            }
        }
    }

    fn filter<T: Clone + PartialEq + 'static>(
        &self,
        (id, name): (&'static str, &'static str),
        current: T,
        options: Vec<(T, &'static str)>,
        set: fn(T) -> CatalogFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<T> {
        let app = cx.weak_entity();
        let label = options
            .iter()
            .find(|(v, _)| *v == current)
            .map_or(id, |(_, name)| *name);
        let trigger = button(id, Kind::Quiet, false, window, cx)
            .h(px(36.))
            .label(label)
            .accessibility_label(format!("{name}: {label}"))
            .child(icon("\u{e70d}").text_size(px(10.)));
        dropdown(id, trigger, move |mut menu| {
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

    fn source_choice(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let sources = [
            (None, i18n::ALL_SOURCES),
            (Some(Source::Modrinth), "Modrinth"),
            (Some(Source::CurseForge), "CurseForge"),
        ];
        let current = self.discover.source;
        let chosen = sources.iter().position(|(source, _)| *source == current);
        let options = sources.map(|(source, name)| {
            let id = source.map_or("all-sources", Source::name);
            segment(id, name, source == current, window, cx).on_click(cx.listener(
                move |app, _, w, cx| {
                    let filter = CatalogFilter::Source(source);
                    app.act(WindowAction::FilterCatalog(filter), w, cx);
                },
            ))
        });
        segments("source", options, chosen.unwrap_or(0), window, cx)
    }

    fn filters(&self, window: &mut Window, cx: &mut Context<Self>) -> [AnyElement; 4] {
        let q = &self.discover.query;
        let version = std::iter::once((None, i18n::ALL_VERSIONS))
            .chain(VERSIONS.map(|v| (Some(v.into()), v)))
            .collect();
        let loader = vec![
            (None, i18n::ALL_LOADERS),
            (Some(Loader::NeoForge), "NeoForge"),
            (Some(Loader::Fabric), "Fabric"),
            (Some(Loader::Forge), "Forge"),
        ];
        let category = vec![
            (None, i18n::ALL_CATEGORIES),
            (Some(Category::Adventure), i18n::ADVENTURE),
            (Some(Category::Magic), i18n::MAGIC),
            (Some(Category::Storage), i18n::STORAGE),
            (Some(Category::Technology), i18n::TECHNOLOGY),
        ];
        let order = vec![(false, i18n::RANK), (true, i18n::DOWNLOADS)];
        use CatalogFilter as Set;
        let version = self.filter(
            ("version", i18n::VERSIONS),
            q.version.clone(),
            version,
            Set::Version,
            window,
            cx,
        );
        let loader = self.filter(
            ("loader", i18n::LOADER),
            q.loader,
            loader,
            Set::Loader,
            window,
            cx,
        );
        let category = self.filter(
            ("category", i18n::CATEGORY),
            q.category,
            category,
            Set::Category,
            window,
            cx,
        );
        let order = self.filter(
            ("sort", i18n::ORDER),
            q.downloads,
            order,
            Set::Downloads,
            window,
            cx,
        );
        [
            version.into_any_element(),
            loader.into_any_element(),
            category.into_any_element(),
            order.into_any_element(),
        ]
    }

    pub(super) fn catalog(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let d = &self.discover;
        let old = projects(d.old(0), d.old(1));
        let dim = !old.is_empty();
        let rows = match dim {
            true => old,
            false => projects(d.rows(0), d.rows(1)),
        };
        let (loading, more) = (d.loading(), d.more());
        let input = Input::new(&d.input)
            .aria_label(i18n::SEARCH_MODS)
            .prefix(icon("\u{e721}").text_color(rgb(MUTED)));
        let input = field("mod-search", input, window, cx);
        let search = button("find-mods", Kind::Main, false, window, cx)
            .h(px(36.))
            .label(i18n::SEARCH)
            .on_click(cx.listener(|app, _, w, cx| app.search_typed(w, cx)));
        let sources = self.source_choice(window, cx);
        let filters = self.filters(window, cx);
        let failed = d.shown().filter_map(|(i, feed)| match &feed.result {
            Some(Err(error)) => {
                let name = SOURCES[i].name();
                let retry = button(("retry", i), Kind::Quiet, false, window, cx)
                    .label(i18n::RETRY)
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.act(WindowAction::RetrySource(SOURCES[i]), w, cx);
                    }));
                let text = small(format!("{name}  ·  {error}"), WARN);
                let line = h_flex().mt_3().gap_3();
                Some(line.child(text.min_w_0()).child(retry))
            }
            _ => None,
        });
        let failed: Vec<_> = failed.collect();
        let answered = d.shown().any(|(_, feed)| feed.page().is_some());
        let none = !loading && rows.is_empty() && answered;
        let wide = (f32::from(window.viewport_size().width) - 48.).min(1312.);
        let columns = ((wide + 12.) / 412.).floor().max(1.) as u16;
        let count = rows.len();
        let cards: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| project_card(i, row, dim, window, cx))
            .collect();
        let first = loading && count == 0;
        let waiting = d.shown().find(|(_, feed)| feed.result.is_none());
        let state = match waiting {
            Some(_) if dim => i18n::SEARCHING_MODS.into(),
            Some((i, _)) => i18n::searching(SOURCES[i].name()),
            None => i18n::project_count(count),
        };
        let mut turn = |id: &'static str, label, off, turn| {
            button(id, Kind::Quiet, off, window, cx)
                .label(label)
                .on_click(cx.listener(move |app, _, w, cx| {
                    app.act(WindowAction::PageCatalog(turn), w, cx);
                }))
        };
        let previous = turn("prev", i18n::PREVIOUS, d.query.page == 0, Turn::Previous);
        let next = turn("next", i18n::NEXT, loading || !more, Turn::Next);
        let content = page(1360., i18n::DISCOVER_MODS, None)
            .child(
                h_flex()
                    .mt_4()
                    .gap_2()
                    .child(input.flex_1().min_w_0())
                    .child(search),
            )
            .child(
                h_flex()
                    .mt_3()
                    .flex_wrap()
                    .gap_2()
                    .child(sources)
                    .child(div().flex_1())
                    .children(filters),
            )
            .children(failed)
            .when(first, |el| {
                el.child(
                    v_flex()
                        .h(px(240.))
                        .items_center()
                        .justify_center()
                        .gap(px(14.))
                        .text_color(rgb(MUTED))
                        .child(self.loader.clone())
                        .child(i18n::SEARCHING_MODS),
                )
            })
            .when(none, |el| {
                el.child(muted(i18n::NO_MODS).p_12().text_center())
            })
            .when(count > 0, |el| {
                el.child(
                    div()
                        .mt_5()
                        .grid()
                        .grid_cols(columns)
                        .gap_3()
                        .when(dim, |el| el.opacity(0.5))
                        .children(cards),
                )
            })
            .when(!first, |el| {
                el.child(
                    h_flex()
                        .mt_4()
                        .gap_2()
                        .child(muted(state))
                        .child(div().flex_1())
                        .child(previous)
                        .child(div().px(px(6.)).child(i18n::page(d.query.page + 1)))
                        .child(next),
                )
            });
        let scroll = div().id("discover-screen").size_full().overflow_y_scroll();
        let scroll = scroll.track_scroll(&d.scroll).child(content);
        enter("discover-enter", 360, 10., scroll)
    }
}

/// A project of one source opens with a click. One of both sources has a button for each.
fn project_card(
    index: usize,
    row: &[&Listing],
    dim: bool,
    window: &mut Window,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let item = row[0];
    let single = row.len() == 1;
    let open = |listing: &Listing| {
        let (source, id) = (listing.source, listing.id.clone());
        move |app: &mut Launcher,
              _: &gpui::ClickEvent,
              w: &mut Window,
              cx: &mut Context<Launcher>| {
            let id = id.clone();
            app.act(WindowAction::OpenProject { source, id }, w, cx)
        }
    };
    let line = |text: String, size: f32, ink| {
        div()
            .truncate()
            .text_size(px(size))
            .text_color(rgb(ink))
            .child(text)
    };
    let count = i18n::download_count(item.downloads);
    let by = match single {
        true => i18n::project_origin(&item.author, item.source.name(), &count),
        false => item.author.clone(),
    };
    let links: Vec<_> = row
        .iter()
        .enumerate()
        .filter(|_| !single)
        .map(|(j, listing)| {
            let count = i18n::download_count(listing.downloads);
            let id = ("project", index * 2 + j);
            h_flex().gap_2().child(muted(count)).child(
                button(id, Kind::Quiet, dim, window, cx)
                    .h(px(28.))
                    .px_2()
                    .label(listing.source.name())
                    .child(icon("\u{e8a7}").text_size(px(11.)))
                    .on_click(cx.listener(open(listing))),
            )
        })
        .collect();
    card(("mod", index), single && !dim, window, cx)
        .min_h(px(98.))
        .flex()
        .items_center()
        .gap(px(14.))
        .px_4()
        .py(px(14.))
        .when(single && !dim, |el| {
            el.tab_index(0)
                .role(Role::Link)
                .aria_label(format!("{}, {}", item.title, item.source.name()))
                .on_click(cx.listener(open(item)))
        })
        .child(
            h_flex()
                .flex_shrink_0()
                .justify_center()
                .size(px(48.))
                .rounded(px(10.))
                .bg(white(0.07))
                .text_color(rgb(MUTED))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(18.))
                .child(item.title.chars().take(2).collect::<String>()),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(3.))
                .child(line(item.title.clone(), 15., TEXT).font_weight(FontWeight::SEMIBOLD))
                .child(line(item.summary.clone(), 13., SOFT))
                .child(line(by, 12., MUTED)),
        )
        .when(!single, |el| {
            el.child(v_flex().flex_shrink_0().gap_1().items_end().children(links))
        })
        .into_any_element()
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
        self.check_old_results(page);
    }

    /// They stay, without opening, until new ones arrive or every source fails.
    fn check_old_results(&mut self, empty: Page) {
        let item = Listing {
            source: Source::Modrinth,
            id: "a".into(),
            slug: "a".into(),
            title: "A".into(),
            summary: String::new(),
            author: String::new(),
            downloads: 1,
        };
        let full = Page {
            items: vec![item],
            more: false,
        };
        for last in [Ok(empty), Err("failed")] {
            self.discover.feeds[0].result = Some(Ok(full.clone()));
            assert!(self.project_url(Source::Modrinth, "a").is_ok());
            self.discover.feeds.iter_mut().for_each(Feed::restart);
            self.discover.feeds[1].result = Some(Err("no key"));
            self.discover.answered();
            assert_eq!(self.discover.old(0).len(), 1);
            let refused = self.project_url(Source::Modrinth, "a");
            assert!(matches!(refused, Err(Refusal::NotListed)));
            self.discover.feeds[0].result = Some(last);
            self.discover.answered();
            assert!(self.discover.feeds[0].old.is_empty());
        }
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
            ..Feed::default()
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
