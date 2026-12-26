use super::*;
use crate::islands::Spot;
use gpui::{Corners, Div, Role, Size, Stateful};
use gpui_component::menu::PopupMenuItem;
use launcher_core::coordinator::{AccountQuestion, Layout};

pub(super) fn icon(code: &'static str) -> Div {
    div()
        .font_family("Segoe MDL2 Assets")
        .text_size(px(15.))
        .child(code)
}

/// The torch of the launcher, two points for each texel.
fn torch() -> impl IntoElement {
    let parts = [
        (3, 5, 2, 7, 0x8a6440),
        (4, 5, 1, 7, 0x6b4b2e),
        (2, 2, 4, 3, TORCH),
        (3, 1, 2, 1, TORCH),
        (3, 3, 2, 2, 0xfff6dc),
    ];
    let parts = parts.map(|(x, y, w, h, color)| {
        let [x, y, w, h] = [x, y, w, h].map(|n: i32| px(n as f32 * 2.));
        div().absolute().left(x).top(y).w(w).h(h).bg(rgb(color))
    });
    div()
        .relative()
        .flex_shrink_0()
        .w(px(16.))
        .h(px(24.))
        .children(parts)
}

impl Launcher {
    /// The two pages, with a mark that slides to the open one.
    fn pages(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let pages = [
            (View::Home, i18n::LIBRARY, 78., self.at_home()),
            (View::Discover, i18n::DISCOVER, 86., self.discover.open),
        ];
        let (left, wide) = match self.discover.open {
            true => (78., 86.),
            false => (0., 78.),
        };
        let shown = if pages.iter().any(|page| page.3) {
            0.1
        } else {
            0.
        };
        let left = transition("page-left", left, 320, window, cx);
        let wide = transition("page-width", wide, 320, window, cx);
        let shown = transition("page-shown", shown, 120, window, cx);
        let mark = div()
            .absolute()
            .top_0()
            .h(px(32.))
            .left(px(left))
            .w(px(wide))
            .rounded(px(8.))
            .bg(white(shown));
        let pages = pages.map(|(view, label, wide, open)| {
            let text = if open { TEXT } else { MUTED };
            button(label, Kind::Plain, false, window, cx)
                .label(label)
                .toggled(open)
                .w(px(wide))
                .h(px(32.))
                .px_0()
                .when(open, |b| b.bg(gpui::transparent_black()))
                .text_color(rgb(text))
                .on_click(
                    cx.listener(move |app, _, w, cx| app.act(WindowAction::Show(view), w, cx)),
                )
        });
        let pages = h_flex().children(pages);
        div().relative().flex_shrink_0().child(mark).child(pages)
    }

    fn account_menu(
        &self,
        narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let list = self.accounts.list.as_ref();
        let accounts = list.map_or(vec![], |list| {
            let all = list.list.iter();
            all.map(|a| (a.id, a.name.clone(), a.default)).collect()
        });
        let default = accounts.iter().find(|(.., default)| *default);
        let label = default.map_or(i18n::ACCOUNTS.into(), |(_, name, _)| name.clone());
        let about = i18n::control(i18n::ACCOUNT, &label);
        let trigger = button("account-menu", Kind::Plain, false, window, cx)
            .h(px(36.))
            .px(px(10.))
            .accessibility_label(about.clone())
            .child(icon("\u{e77b}").text_color(rgb(TORCH)))
            .when(!narrow, |b| {
                b.child(div().max_w(px(140.)).truncate().child(label))
            });
        if accounts.is_empty() {
            let open = cx.listener(|app, _, w, cx| {
                app.act(WindowAction::Show(View::Accounts), w, cx);
            });
            return tip("account-tip", about, trigger.on_click(open)).into_any_element();
        }
        let app = cx.weak_entity();
        let act = move |action: WindowAction| {
            let app = app.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                let _ = app.update(cx, |app, cx| app.act(action.clone(), window, cx));
            }
        };
        let menu = dropdown("account-menu", trigger, move |menu| {
            let menu = menu.scrollable(true).max_h(px(320.));
            let menu = accounts.iter().fold(menu, |menu, (id, name, default)| {
                let label = match default {
                    true => i18n::default_account(name),
                    false => name.clone(),
                };
                let item = PopupMenuItem::new(label);
                let ask = WindowAction::AskAccount(AccountQuestion::SetDefault(*id));
                menu.item(match default {
                    true => item,
                    false => item.on_click(act(ask)),
                })
            });
            let manage = PopupMenuItem::new(i18n::MANAGE_ACCOUNTS);
            let manage = manage.on_click(act(WindowAction::Show(View::Accounts)));
            menu.separator().item(manage)
        });
        // Over the open menu it would cover the names.
        let open = window.use_keyed_state("account-open", cx, |_, _| false);
        let shown = *open.read(cx);
        let menu = menu.on_open_change(move |now, _, cx| {
            open.update(cx, |open, cx| {
                *open = *now;
                cx.notify();
            })
        });
        div()
            .id("account-tip")
            .when(narrow && !shown, |el| {
                el.tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(about.clone()).build(w, cx)
                })
            })
            .child(menu)
            .into_any_element()
    }

    pub(super) fn header(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let narrow = window.viewport_size().width < px(760.);
        let ready = self.ready();
        let new = button("new-instance", Kind::Quiet, !ready, window, cx)
            .h(px(32.))
            .accessibility_label(i18n::NEW_INSTANCE)
            .child(icon("\u{e710}").text_size(px(12.)))
            .when(!narrow, |b| b.child(i18n::NEW_INSTANCE))
            .on_click(cx.listener(|app, _, w, cx| {
                app.act(WindowAction::OpenDraft(None), w, cx);
            }));
        let settings = ready.then(|| {
            let color = if self.settings.open { TORCH } else { SOFT };
            tool("settings", "\u{e713}", i18n::SETTINGS.into(), window, cx)
                .size(px(36.))
                .text_color(rgb(color))
                .on_click(cx.listener(|app, _, w, cx| {
                    app.act(WindowAction::Show(View::Settings), w, cx);
                }))
        });
        h_flex()
            .h(px(56.))
            .flex_shrink_0()
            .px_5()
            .gap(px(16.))
            .bg(rgb(BG))
            .border_b_1()
            .border_color(white(0.09))
            .child(torch())
            .child(self.pages(window, cx))
            .child(tip("new-tip", i18n::NEW_INSTANCE.into(), new))
            .child(div().flex_1())
            .child(
                h_flex()
                    .gap_1()
                    .flex_shrink_0()
                    .child(self.monitor(window, cx))
                    .when(ready, |row| {
                        row.child(self.account_menu(narrow, window, cx))
                    })
                    .children(settings.map(|b| tip("settings-tip", i18n::SETTINGS.into(), b))),
            )
    }

    fn shortcuts(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .h_full()
            .w(px(68.))
            .flex_shrink_0()
            .items_center()
            .py_4()
            .gap_3()
            .bg(rgb(BG))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                icon("\u{e8f1}")
                    .text_color(rgb(TORCH))
                    .text_size(px(20.))
                    .my_2(),
            )
            .child(div().w(px(36.)).h_px().bg(rgb(LINE)))
            .child(
                v_flex()
                    .id("shortcuts")
                    .overflow_y_scroll()
                    .gap_2()
                    .children(self.items.iter().enumerate().map(|(i, item)| {
                        let id = item.id;
                        let name = item.name.clone();
                        let selected = i == 0;
                        div()
                            .id(("shortcut", id as usize))
                            .size(px(44.))
                            .flex_shrink_0()
                            .rounded_lg()
                            .border_1()
                            .border_color(rgb(if selected { TORCH } else { LINE }))
                            .p(px(3.))
                            .child(self.block(Some(id), 36., window, cx))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(name.clone()).build(w, cx)
                            })
                            .tab_index(0)
                            .role(Role::Button)
                            .aria_label(item.name.clone())
                            .cursor_pointer()
                            .when(!selected, |el| el.hover(|el| el.border_color(rgb(MUTED))))
                            .focus_visible(|el| el.border_color(rgb(0xffffff)))
                            .on_click(cx.listener(move |app, _, w, cx| {
                                app.act(WindowAction::OpenDraft(Some(id)), w, cx)
                            }))
                    })),
            )
    }

    pub(super) fn play_button(
        &self,
        item: &Instance,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Button {
        let play = self.active_play(item.id);
        let launch = item.clone();
        let label = if !item.config.playable() {
            i18n::UNSUPPORTED
        } else if let Some(play) = play {
            match play.progress {
                Progress::Running => i18n::IN_GAME,
                _ => self.hold(play.task).unwrap_or(i18n::PREPARING_ACTION),
            }
        } else {
            i18n::PLAY
        };
        Button::new((id, item.id as usize))
            .primary()
            .disabled(play.is_some() || !item.config.playable() || self.unsaved(item.id, cx))
            .child(icon("\u{e768}").text_size(px(13.)))
            .child(label)
            .on_click(cx.listener(move |app, _, window, cx| {
                let client = app.client.clone();
                let _ = app.start(&client, &launch, cx);
                app.focus_question(window, cx);
            }))
    }

    fn entry(
        &self,
        item: &Instance,
        featured: bool,
        area: Size<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = item.id;
        let row = featured || self.list_view;
        let side = if featured { 64. } else { 48. };
        let (over, follow) = hovered(("card-over", id as usize).into(), window, cx);
        let art = match row {
            true => self.block(Some(id), side, window, cx),
            false => {
                let lift = f32::from(u8::from(over));
                let lift = transition(("card-lift", id as usize), lift, 400, window, cx);
                self.card_island(item, area, lift, window, cx)
            }
        };
        div()
            .id((if featured { "featured" } else { "card" }, id as usize))
            .when(!row, |d| d.on_hover(follow))
            .tab_index(0)
            .role(Role::Button)
            .aria_label(item.name.clone())
            .cursor_pointer()
            .on_click(
                cx.listener(move |app, _, w, cx| app.act(WindowAction::OpenDraft(Some(id)), w, cx)),
            )
            .focus_visible(|el| el.border_color(rgb(TORCH)))
            .flex()
            .gap_3()
            .p_3()
            .rounded_xl()
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(PANEL))
            .hover(|el| el.border_color(rgb(0x47474f)))
            .when(row, |d| d.w_full().items_center())
            .when(!row, |d| d.flex_col().w(px(area.width)))
            .child(art)
            .child(
                v_flex()
                    .gap_1()
                    .min_w_0()
                    .when(row, |el| el.flex_1())
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(if featured { 18. } else { 15. }))
                            .child(item.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(rgb(MUTED))
                            .child(i18n::instance_details(item.config.label(), &item.player)),
                    ),
            )
            .child(
                // A click on a disabled Play must not open the card.
                h_flex()
                    .id("play-area")
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        self.play_button(item, if featured { "jump" } else { "play" }, cx)
                            .when(!row, |b| b.flex_1())
                            .when(featured, |b| b.min_w(px(100.))),
                    ),
            )
    }

    /// Over the padding of its card, up to the border.
    fn card_island(
        &self,
        item: &Instance,
        card: Size<f32>,
        lift: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let area = size(card.width - 2., card.height);
        let style = self.style(item.id);
        let corners = Corners {
            top_left: px(11.),
            top_right: px(11.),
            ..Corners::default()
        };
        let (light, island) = self.islands.update(cx, |islands, cx| {
            let island = islands.show(Spot::Card(item.id), style, area, lift, window, cx);
            let light = islands.light(style, lift, corners, cx);
            (light, island)
        });
        let island = island.unwrap_or_else(|| self.block(Some(item.id), 48., window, cx));
        h_flex()
            .relative()
            .justify_center()
            .mx(px(-12.))
            .mt(px(-12.))
            .h(px(area.height))
            .child(light)
            .child(island)
            .into_any_element()
    }

    pub(super) fn library(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let available = f32::from(window.viewport_size().width) - 68. - 48.;
        let (wide, high) = islands::least(window);
        let columns = ((available + 16.) / (wide + 26. + 16.)).floor().max(1.);
        let width = ((available + 16.) / columns).floor() - 16.;
        let area = size(width, high.max(212.));
        let query = self.search.read(cx).value().trim().to_lowercase();
        let matches: Vec<_> = self
            .items
            .iter()
            .filter(|i| {
                i.name.to_lowercase().contains(&query) || i.player.to_lowercase().contains(&query)
            })
            .collect();
        h_flex()
            .flex_1()
            .min_h_0()
            .items_start()
            .child(self.shortcuts(window, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px_6()
                    .pt_5()
                    .gap_3()
                    .child(heading(i18n::JUMP_IN))
                    .child(self.entry(&self.items[0], true, area, window, cx))
                    .child(
                        h_flex()
                            .mt_2()
                            .gap_3()
                            .child(heading(i18n::LIBRARY))
                            .child(muted(format!("{}", matches.len())))
                            .child(div().flex_1())
                            .child(
                                Button::new("add")
                                    .primary()
                                    .child(icon("\u{e710}"))
                                    .child(i18n::NEW_INSTANCE)
                                    .on_click(cx.listener(|app, _, w, cx| {
                                        app.act(WindowAction::OpenDraft(None), w, cx)
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.search)
                                        .prefix(icon("\u{e721}").text_color(rgb(MUTED))),
                                ),
                            )
                            .children(
                                [
                                    (Layout::Grid, "\u{e80a}", i18n::GRID),
                                    (Layout::List, "\u{e8fd}", i18n::LIST),
                                ]
                                .into_iter()
                                .map(|(layout, glyph, title)| {
                                    let list = layout == Layout::List;
                                    Button::new(if list { "list-view" } else { "grid-view" })
                                        .tooltip(title)
                                        .child(icon(glyph).text_color(rgb(
                                            if self.list_view == list { TORCH } else { MUTED },
                                        )))
                                        .on_click(cx.listener(move |app, _, w, cx| {
                                            app.act(WindowAction::ArrangeLibrary(layout), w, cx)
                                        }))
                                }),
                            ),
                    )
                    .child(
                        div()
                            .id("results")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .when(matches.is_empty(), |d| {
                                d.child(div().py_8().text_center().child(muted(i18n::NO_INSTANCES)))
                            })
                            .child(
                                div().flex().flex_wrap().gap_4().pb_2().children(
                                    matches
                                        .into_iter()
                                        .map(|i| self.entry(i, false, area, window, cx)),
                                ),
                            ),
                    )
                    .child(
                        h_flex()
                            .pb_3()
                            .gap_2()
                            .child(muted(i18n::LICENSE_NOTICE))
                            .child(div().flex_1())
                            .child(muted(format!("v{}", metadata::VERSION))),
                    ),
            )
    }
}
