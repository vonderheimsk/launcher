//! The island that travels between the library and the screen of its instance.
use super::{Extent, Islands, Shown, Spot};
use crate::look::eased;
use gpui::{
    AnyElement, App, Bounds, Context, Pixels, Point, Window, canvas, div, point, prelude::*, px,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

const FLIGHT: Duration = Duration::from_millis(420);
/// How long it waits for the island of the other size.
const PATIENCE: Duration = Duration::from_millis(300);

/// The middle of the ground of an island, in the window. `None` out of view.
pub(super) type Place = Rc<Cell<Option<Point<Pixels>>>>;

pub(super) struct Flight {
    from: Point<Pixels>,
    pub to: Spot,
    /// The island it left, when it has another size.
    left: Option<Spot>,
    asked: Instant,
    /// `None` until the island of its destination is ready.
    since: Option<Instant>,
    pub aim: Place,
}

impl Flight {
    pub fn has(&self, spot: Spot) -> bool {
        self.to == spot || self.left == Some(spot)
    }

    pub fn ready(&mut self) {
        self.since.get_or_insert_with(Instant::now);
    }

    #[cfg(test)]
    pub fn started(&self) -> bool {
        self.since.is_some()
    }

    fn part(&self) -> f32 {
        let passed = self
            .since
            .map(|since| since.elapsed().div_duration_f32(FLIGHT));
        passed.unwrap_or(0.).min(1.)
    }
}

impl Islands {
    /// Starts from the first of `from` that is in view. Without one, or without motion, nothing
    /// flies.
    pub fn fly(&mut self, from: &[Spot], to: Spot, cx: &mut Context<Self>) {
        self.flight = None;
        if cx.reduce_motion() {
            return;
        }
        let seen = |spot: &Spot| Some((*spot, self.shown.get(spot)?.at.get()?));
        let Some((spot, from)) = from.iter().find_map(seen) else {
            return;
        };
        let small = |shown: &Shown| shown.key.extent == Extent::Small;
        let top = |spot| matches!(spot, Spot::Top(_));
        let same = !top(spot)
            && !top(to)
            && self.shown.get(&spot).is_some_and(small)
            && self.shown.get(&to).is_none_or(small);
        // The same island goes on, with its animals where they were.
        if same && let Some(shown) = self.shown.remove(&spot) {
            self.wanted.remove(&spot);
            if let Some(old) = self.shown.insert(to, shown) {
                super::drop_layers(old.layers(), cx);
            }
        }
        self.flight = Some(Flight {
            from,
            to,
            left: (!same).then_some(spot),
            asked: Instant::now(),
            since: None,
            aim: Rc::default(),
        });
    }

    pub fn land(&mut self) {
        self.flight = None;
    }

    /// Ends the flight that arrived, or whose destination took too long.
    pub fn settle(&mut self, cx: &App) {
        let over = |flight: &mut Flight| match flight.since {
            _ if cx.reduce_motion() => true,
            Some(since) => since.elapsed() >= FLIGHT,
            None => flight.asked.elapsed() >= PATIENCE,
        };
        self.flight.take_if(over);
    }

    /// Over every screen, while it flies.
    pub fn flying(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let flight = self.flight.as_ref()?;
        window.request_animation_frame();
        let part = eased(flight.part());
        let to = self
            .shown
            .get(&flight.to)
            .filter(|_| flight.since.is_some());
        let left = flight.left.and_then(|spot| self.shown.get(&spot));
        let mut islands = vec![];
        match (left, to) {
            // The larger ground appears or fades around the small island.
            (Some(left), Some(to)) if to.key.extent.blocks() > left.key.extent.blocks() => {
                islands.extend([(to, part), (left, 1.)]);
            }
            (Some(left), Some(to)) => islands.extend([(left, 1. - part), (to, 1.)]),
            (left, to) => islands.extend(left.or(to).map(|shown| (shown, 1.))),
        }
        let islands: Vec<_> = islands
            .into_iter()
            .map(|(shown, opacity)| {
                let island = self.travel(flight, shown, part, window, cx);
                div().absolute().inset_0().opacity(opacity).child(island)
            })
            .collect();
        let all = div().absolute().inset_0().children(islands);
        Some(all.into_any_element())
    }

    fn travel(
        &self,
        flight: &Flight,
        shown: &Shown,
        part: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let scale = window.scale_factor();
        let draw = self.draw(shown, shown.whole(), scale, cx);
        let (from, aim, at) = (flight.from, flight.aim.clone(), shown.at.clone());
        let to_corner = shown.middle(scale);
        let this = cx.weak_entity();
        let paint = move |_: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
            let Some(aim) = aim.get() else {
                // Its destination is out of view.
                cx.defer(move |cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.land();
                        cx.notify();
                    });
                });
                return;
            };
            let now = point(
                from.x + (aim.x - from.x) * part,
                from.y + (aim.y - from.y) * part,
            );
            at.set(Some(now));
            draw(now - to_corner, true, window, cx);
        };
        canvas(|_, _, _| (), paint).size_full()
    }

    /// In place of the island that is still on its way, tells where it lands.
    pub(super) fn wait(&self, shown: Option<&Shown>, lift: f32, scale: f32) -> impl IntoElement {
        let aim = self.flight.as_ref().map(|flight| flight.aim.clone());
        let shape = shown.map(|shown| (shown.size(scale), shown.middle(scale)));
        let paint = move |area: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
            let inside = window.content_mask().bounds.intersects(&area);
            let center = area.center();
            let middle = shape.map_or(center, |(size, middle)| {
                let corner = point(center.x - size.width / 2., center.y - size.height / 2.);
                corner + middle - point(px(0.), px(super::LIFT * lift))
            });
            if let Some(aim) = aim {
                aim.set(inside.then_some(middle));
            }
        };
        canvas(|_, _, _| (), paint).absolute().inset_0()
    }
}
