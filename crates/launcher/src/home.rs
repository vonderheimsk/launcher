use super::*;
use gpui::{Bounds, Div, PathBuilder, Pixels, canvas, point};
use gpui_component::menu::PopupMenuItem;
use launcher_core::coordinator::AccountQuestion;

pub(super) fn icon(code: &'static str) -> Div {
    div()
        .font_family("Segoe MDL2 Assets")
        .text_size(px(15.))
        .child(code)
}

/// The logo: a step of blocks, and the last one about to land.
fn logo() -> impl IntoElement {
    const FACES: [(u32, &[(f32, f32)]); 8] = [
        (0xfbfbfd, &[(9., 2.), (15., 5.), (9., 8.), (3., 5.)]),
        (0x7d8190, &[(15., 5.), (9., 8.), (9., 14.), (15., 11.)]),
        (0xfbfbfd, &[(15., 11.), (21., 14.), (15., 17.), (9., 14.)]),
        (0x7d8190, &[(21., 14.), (15., 17.), (15., 23.), (21., 20.)]),
        (
            0xc9ccd6,
            &[
                (3., 5.),
                (9., 8.),
                (9., 14.),
                (15., 17.),
                (15., 23.),
                (3., 17.),
            ],
        ),
        (
            0xffe3a1,
            &[(15., 4.5), (19.5, 6.75), (15., 9.), (10.5, 6.75)],
        ),
        (
            0xc98516,
            &[(19.5, 6.75), (15., 9.), (15., 13.5), (19.5, 11.25)],
        ),
        (
            TORCH,
            &[(10.5, 6.75), (15., 9.), (15., 13.5), (10.5, 11.25)],
        ),
    ];
    let paint = |bounds: Bounds<Pixels>, _, window: &mut Window, _: &mut gpui::App| {
        for (color, points) in FACES {
            let points = points.iter();
            let points = points.map(|&(x, y)| bounds.origin + point(px(x), px(y)));
            let mut path = PathBuilder::fill();
            path.add_polygon(&points.collect::<Vec<_>>(), true);
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        }
    };
    canvas(|_, _, _| (), paint).flex_shrink_0().size(px(24.))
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
            .child(logo())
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
}
