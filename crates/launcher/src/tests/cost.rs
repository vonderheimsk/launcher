use super::*;
use crate::{
    islands::{Islands, Spot, Style},
    loader::ArtRoot,
};
use gpui::{Bounds, WindowBounds, WindowOptions, div, point, px, size};
use launcher_core::places::Place;

/// One large island and fourteen small ones, with all six places.
struct Wall {
    islands: Entity<Islands>,
    k: f32,
    /// They are out of view.
    away: bool,
    empty: bool,
}

impl Render for Wall {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let one = |n: i64, w: f32, h: f32, cx: &mut Context<Self>| {
            let area = size(w * self.k, h * self.k);
            let style = Style {
                place: Some(Place::ALL[n as usize % Place::ALL.len()]),
                on: true,
                built: 0,
                live: false,
            };
            let island = self.islands.update(cx, |islands, cx| {
                islands.show(Spot::Card(n), style, area, 0., window, cx)
            });
            div()
                .relative()
                .flex_shrink_0()
                .w(px(area.width))
                .h(px(area.height))
                .children(island)
        };
        let mut all = vec![];
        if !self.empty {
            all.push(one(0, 488., 380., cx));
            all.extend((1..15).map(|n| one(n, 232., 212., cx)));
        }
        let top = if self.away { px(9000.) } else { px(0.) };
        let wall = div().flex().flex_wrap().gap_4().p_4().mt(top);
        div()
            .size_full()
            .overflow_hidden()
            .bg(gpui::rgb(0x0a0a0b))
            .child(wall.children(all))
    }
}

/// The processor and the memory are read from outside, while it is open.
#[test]
#[ignore = "Opens a window to measure, with a data folder in ISLANDS_ROOT"]
fn the_cost_of_the_islands() {
    let value = |name: &str| std::env::var(name).unwrap_or_default();
    let number = |name: &str, or: f32| value(name).parse().unwrap_or(or);
    let run = value("ISLANDS_RUN");
    let (w, h) = (number("ISLANDS_W", 1366.), number("ISLANDS_H", 900.));
    let k = number("ISLANDS_TEXEL", 1.);
    let time = Duration::from_secs_f32(number("ISLANDS_SECONDS", 12.));
    gpui_platform::application().run(move |cx| {
        gpui_component::init(cx);
        cx.set_global(ArtRoot(value("ISLANDS_ROOT").into()));
        cx.set_reduce_motion(run == "reduced");
        let area = Bounds::new(point(px(20.), px(20.)), size(px(w), px(h)));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(area)),
            ..Default::default()
        };
        let empty = run == "still";
        let open = move |window: &mut Window, cx: &mut gpui::App| {
            let islands = cx.new(|_| Islands::new(window));
            cx.new(|_| Wall {
                islands,
                k,
                away: false,
                empty,
            })
        };
        let window = cx.open_window(options, open);
        cx.spawn(async move |cx| {
            let window = window.await.unwrap();
            if run == "away" {
                let warm = Duration::from_secs(3);
                cx.background_executor().timer(warm).await;
                let _ = window.update(cx, |wall, _, cx| {
                    wall.away = true;
                    cx.notify();
                });
            }
            cx.background_executor().timer(time).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
