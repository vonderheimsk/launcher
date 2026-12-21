use super::*;
use crate::home::icon;
use gpui::Div;
use gpui_component::{
    Sizable,
    menu::{DropdownMenu, PopupMenuItem},
};
use launcher_core::catalog::{Category, Listing, Loader, Page, Query, Source, projects};

#[derive(Default)]
struct Feed {
    active: Option<Query>,
    result: Option<Result<Page, &'static str>>,
}

impl Feed {
    fn finish(&mut self, current: &Query, result: Result<Page, &'static str>) {
        if self.active.take().as_ref() == Some(current) {
            self.result = Some(result);
        }
    }

    fn page(&self) -> Option<&Page> {
        self.result.as_ref()?.as_ref().ok()
    }
    fn items(&self) -> &[Listing] {
        self.page().map_or(&[], |p| &p.items)
    }
}

const SOURCES: [Source; 2] = [Source::Modrinth, Source::CurseForge];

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
                version: Some(metadata::GAME_VERSION),
                ..Default::default()
            },
            source: None,
            feeds: Default::default(),
        }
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
    pub(super) fn show_catalog(&mut self, open: bool, cx: &mut Context<Self>) {
        self.discover.open = open;
        self.fetch_catalog(cx);
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let d = &mut self.discover;
        d.query.text = d.input.read(cx).value().trim().to_owned();
        d.query.page = 0;
        self.refresh_catalog(cx);
    }

    fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        for feed in &mut self.discover.feeds {
            feed.result = None;
        }
        self.fetch_catalog(cx);
    }

    // One in-flight request per source. Coalesce intermediate changes to the latest query.
    fn fetch_catalog(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if !self.discover.open {
            return;
        }
        for (i, source) in SOURCES.into_iter().enumerate() {
            if !self.discover.includes(i) {
                continue;
            }
            let feed = &mut self.discover.feeds[i];
            if feed.active.is_some() || feed.result.is_some() {
                continue;
            }
            let query = self.discover.query.clone();
            feed.active = Some(query.clone());
            let task = cx
                .background_executor()
                .spawn(async move { launcher_platform::catalog::search(source, &query) });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |app, cx| {
                    let d = &mut app.discover;
                    let feed = &mut d.feeds[i];
                    feed.finish(&d.query, result);
                    app.fetch_catalog(cx);
                });
            })
            .detach();
        }
    }

    fn filter<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        current: T,
        options: &'static [(T, &'static str)],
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
                for &(value, name) in options {
                    let app = app.clone();
                    menu = menu.item(PopupMenuItem::new(name).checked(value == current).on_click(
                        move |_, _, cx| {
                            let _ = app.update(cx, |app, cx| {
                                set(&mut app.discover.query, value);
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
                                    app.discover.source = source;
                                    app.submit(cx);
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
                    .child(self.filter(
                        "version",
                        q.version,
                        &[
                            (None, i18n::ALL_VERSIONS),
                            (Some("1.21.1"), "1.21.1"),
                            (Some("1.21"), "1.21"),
                            (Some("1.20.1"), "1.20.1"),
                            (Some("1.19.2"), "1.19.2"),
                        ],
                        |q, v| q.version = v,
                        cx,
                    ))
                    .child(self.filter(
                        "loader",
                        q.loader,
                        &[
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
                        &[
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
                        &[(false, i18n::RANK), (true, i18n::DOWNLOADS)],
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
                                        app.fetch_catalog(cx);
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
mod tests {
    use super::*;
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
        feed.finish(&current, Err("old error"));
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
