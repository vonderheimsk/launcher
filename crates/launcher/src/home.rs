use super::*;
use gpui::Div;
use gpui_component::menu::PopupMenuItem;
use launcher_core::coordinator::AccountQuestion;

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
}
