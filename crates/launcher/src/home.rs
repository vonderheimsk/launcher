use super::*;
use gpui::{Div, Role, Stateful};
use launcher_core::coordinator::Layout;

pub(super) fn icon(code: &'static str) -> Div {
    div()
        .font_family("Segoe MDL2 Assets")
        .text_size(px(15.))
        .child(code)
}

pub(super) fn art(item: &Instance) -> Div {
    div()
        .overflow_hidden()
        .rounded_md()
        .child(cover::landscape(item.id as usize - 1))
}

impl Launcher {
    pub(super) fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let status = if self.running {
            i18n::IN_GAME
        } else if self.job.is_some() {
            self.held.unwrap_or(i18n::PREPARING)
        } else {
            i18n::IDLE
        };
        h_flex()
            .h(px(58.))
            .flex_shrink_0()
            .px_5()
            .gap_3()
            .bg(rgb(0x121215))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(icon("\u{e80a}").text_color(rgb(MINT)).text_size(px(22.)))
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::BOLD)
                    .child(metadata::NAME),
            )
            .child(icon("\u{e76c}").text_size(px(10.)).text_color(rgb(MUTED)))
            .children(
                [(View::Home, i18n::HOME), (View::Discover, i18n::DISCOVER)]
                    .into_iter()
                    .map(|(view, label)| {
                        let open = match view {
                            View::Discover => self.discover.open,
                            _ => self.at_home(),
                        };
                        Button::new(label)
                            .ghost()
                            .child(
                                div()
                                    .text_color(rgb(if open { MINT } else { MUTED }))
                                    .child(label),
                            )
                            .on_click(cx.listener(move |app, _, w, cx| {
                                app.act(WindowAction::Show(view), w, cx)
                            }))
                    }),
            )
            .child(div().flex_1())
            .when(self.tasks_top, |row| row.child(self.task_summary(cx)))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .size(px(7.))
                            .rounded_full()
                            .bg(rgb(if self.job.is_some() { MINT } else { MUTED })),
                    )
                    .child(muted(status)),
            )
            .when(self.ready(), |row| {
                let default = self.accounts.list.as_ref().and_then(|list| list.default());
                let player = self.items.first().map(|item| &item.player);
                let player = player.or(default.map(|account| &account.name));
                let label = player.map_or(i18n::ACCOUNTS, |player| player);
                let color = if self.accounts.open { MINT } else { 0xf1f3f5 };
                row.child(div().h(px(23.)).w_px().bg(rgb(LINE)).mx_2())
                    .child(
                        Button::new("accounts")
                            .ghost()
                            .tooltip(i18n::MANAGE_ACCOUNTS)
                            .child(icon("\u{e77b}").text_color(rgb(MINT)))
                            .child(div().text_color(rgb(color)).child(label.to_string()))
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.act(WindowAction::Show(View::Accounts), w, cx)
                            })),
                    )
                    .child(
                        Button::new("settings")
                            .ghost()
                            .tooltip(i18n::SETTINGS)
                            .child(icon("\u{e713}").text_color(rgb(if self.settings.open {
                                MINT
                            } else {
                                MUTED
                            })))
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.act(WindowAction::Show(View::Settings), w, cx)
                            })),
                    )
            })
    }

    fn shortcuts(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .h_full()
            .w(px(68.))
            .flex_shrink_0()
            .items_center()
            .py_4()
            .gap_3()
            .bg(rgb(0x121215))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                icon("\u{e8f1}")
                    .text_color(rgb(MINT))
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
                            .border_color(rgb(if selected { MINT } else { LINE }))
                            .p(px(3.))
                            .child(art(item).size_full())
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
        let busy = self.job.is_some();
        let active = self.playing == Some(item.id);
        let launch = item.clone();
        let label = if !item.config.playable() {
            i18n::UNSUPPORTED
        } else if active {
            if self.running {
                i18n::IN_GAME
            } else {
                self.held.unwrap_or(i18n::PREPARING_ACTION)
            }
        } else {
            i18n::PLAY
        };
        Button::new((id, item.id as usize))
            .primary()
            .disabled(busy || !item.config.playable() || self.unsaved(item.id, cx))
            .child(icon("\u{e768}").text_size(px(13.)))
            .child(label)
            .on_click(cx.listener(move |app, _, _, cx| {
                let client = app.client.clone();
                let _ = app.start(&client, &launch, cx);
            }))
    }

    fn entry(
        &self,
        item: &Instance,
        featured: bool,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = item.id;
        let row = featured || self.list_view;
        let side = if featured { 64. } else { 48. };
        div()
            .id((if featured { "featured" } else { "card" }, id as usize))
            .tab_index(0)
            .role(Role::Button)
            .aria_label(item.name.clone())
            .cursor_pointer()
            .on_click(
                cx.listener(move |app, _, w, cx| app.act(WindowAction::OpenDraft(Some(id)), w, cx)),
            )
            .focus_visible(|el| el.border_color(rgb(MINT)))
            .flex()
            .gap_3()
            .p_3()
            .rounded_xl()
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(PANEL))
            .hover(|el| el.border_color(rgb(0x47474f)))
            .when(row, |d| d.w_full().items_center())
            .when(!row, |d| d.flex_col().w(px(width)))
            .child(
                art(item)
                    .when(row, |el| el.size(px(side)).flex_shrink_0())
                    .when(!row, |el| el.w_full().h(px(width * 0.54))),
            )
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

    pub(super) fn library(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let available = f32::from(window.viewport_size().width) - 68. - 48.;
        let columns = ((available + 16.) / 222.).floor().max(1.);
        let width = ((available + 16.) / columns).floor() - 16.;
        let query = self.search.read(cx).value().trim().to_lowercase();
        let matches: Vec<_> = self
            .items
            .iter()
            .filter(|i| {
                i.name.to_lowercase().contains(&query) || i.player.to_lowercase().contains(&query)
            })
            .collect();
        let busy = self.job.is_some();
        h_flex()
            .flex_1()
            .min_h_0()
            .items_start()
            .child(self.shortcuts(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px_6()
                    .pt_5()
                    .gap_3()
                    .child(heading(i18n::JUMP_IN))
                    .child(self.entry(&self.items[0], true, width, cx))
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
                                    .disabled(busy)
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
                                            if self.list_view == list { MINT } else { MUTED },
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
                            .child(div().flex().flex_wrap().gap_4().pb_2().children(
                                matches.into_iter().map(|i| self.entry(i, false, width, cx)),
                            )),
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
