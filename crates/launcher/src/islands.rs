//! The living island of each instance: which ones are ready, and when they move.
mod art;
mod flight;
mod mobs;
mod picture;
mod places;
mod plain;
mod world;

use crate::{actions, loader::ArtRoot};
use art::Art;
use flight::Flight;
use gpui::{
    AnyElement, App, Bounds, Context, Corners, Pixels, Point, RenderImage, Size, Task, Window,
    canvas, div, point, prelude::*, px, size,
};
use launcher_core::places::Place;
use launcher_platform::window::covered;
use picture::{Extent, FADE, Ground, Layer, Scene, floor, light};
pub(super) use picture::{Glow, picture};
use plain::Plain;
use std::{
    cell::Cell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

const STEP: Duration = Duration::from_millis(50);
/// While a block is on its way home.
const QUICK: Duration = Duration::from_millis(33);
/// Between two looks for a client that has every texture.
pub(super) const AGAIN: Duration = Duration::from_secs(1);
/// Islands ready at once. Those out of view leave first.
const READY: usize = 12;
/// How long the island of the game takes to cover the other.
const REVEAL: Duration = Duration::from_millis(600);
/// How far the island rises under the pointer, in points.
const LIFT: f32 = 6.;

/// Where an island shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Spot {
    Card(i64),
    /// Beside the settings of an instance.
    Screen(i64),
    /// The large panel, with its instance or for the first one.
    Top(Option<i64>),
    Form,
}

/// What the island and the block of an instance show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Style {
    /// `None` when this build does not know it.
    pub place: Option<Place>,
    /// This build can play it.
    pub on: bool,
    /// Thousandths of its game that are here. Shown only without the textures of the game.
    pub built: u16,
    /// Files are arriving now.
    pub live: bool,
}

impl Style {
    /// Gray and dark.
    pub fn off(self) -> bool {
        !self.on || self.place.is_none()
    }

    pub fn place(self) -> Place {
        self.place.unwrap_or(Place::Lake)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    place: Place,
    off: bool,
    /// Without the textures of the game.
    dark: bool,
    extent: Extent,
    /// Pixels of the screen for each texel.
    k: usize,
}

impl Key {
    fn still(self) -> bool {
        self.off || self.dark
    }
}

/// An island, the blocks to bring home and whether the others float.
type Turn = (Spot, (usize, bool), Arc<Mutex<Scene>>);

struct Shown {
    key: Key,
    ground: Arc<Ground>,
    scene: Arc<Mutex<Scene>>,
    now: Vec<Layer>,
    /// When it was last painted inside the window, and where.
    seen: Rc<Cell<Instant>>,
    at: flight::Place,
    /// Blocks of the assembly to bring home, whether the others float, and whether something
    /// still moves.
    goal: usize,
    live: bool,
    busy: bool,
    flies: bool,
    /// What it replaced, still under it for a moment.
    before: Option<(Vec<Layer>, Instant)>,
}

impl Shown {
    fn moves(&self) -> bool {
        self.busy || self.before.is_some() || !self.key.still()
    }

    fn whole(&self) -> Vec<Layer> {
        let still = std::iter::once(self.ground.still.clone());
        still.chain(self.now.clone()).collect()
    }

    /// In points, as in the next one.
    fn size(&self, scale: f32) -> Size<Pixels> {
        let [_, _, wide, high] = self.ground.still.1;
        let u = self.key.k as f32 / scale;
        size(px(wide as f32 * u), px(high as f32 * u))
    }

    /// The middle of its ground, from its corner.
    fn middle(&self, scale: f32) -> Point<Pixels> {
        let u = self.key.k as f32 / scale;
        let base = px(self.ground.base as f32 * u);
        point(self.size(scale).width / 2., base)
    }

    fn layers(self) -> Vec<Layer> {
        let before = self.before.into_iter().flat_map(|(layers, _)| layers);
        self.now.into_iter().chain(before).collect()
    }
}

/// The small block of an instance before the game arrives, as RGBA.
pub(super) fn small(style: Style, side: usize) -> Vec<u8> {
    let whole = style.built >= 1000;
    Plain::block(style.place(), style.off(), whole, side as i32)
}

pub(super) struct Islands {
    art: Option<Arc<Art>>,
    reading: Option<Task<()>>,
    looked: Option<Instant>,
    /// Without every texture the last time.
    useless: Vec<PathBuf>,
    grounds: HashMap<Key, Arc<Ground>>,
    /// Missing, with the blur of the shadow and what is built.
    wanted: HashMap<Spot, (Key, f32, u16)>,
    shown: HashMap<Spot, Shown>,
    lights: HashMap<(Glow, Option<Place>), Arc<RenderImage>>,
    /// The tiles of the floor, and the pixels for each of their texels.
    floor: (usize, Vec<Arc<RenderImage>>),
    making: Option<Task<()>>,
    clock: Option<Task<()>>,
    /// When the last two steps were shown, the older first.
    steps: [Instant; 2],
    seeds: u64,
    flight: Option<Flight>,
    window: Option<isize>,
}

/// Pixels of the screen for each texel.
fn texel(scale: f32) -> usize {
    #[cfg(test)]
    if let Some(k) = tests::texel() {
        return k;
    }
    (scale + 0.01).round().max(1.) as usize
}

/// The smallest area of a card for its island, in points.
pub(super) fn least(window: &Window) -> (f32, f32) {
    let scale = window.scale_factor();
    let k = texel(scale) as f32 / scale;
    let (wide, high) = (Extent::Small.needs().0, Extent::Small.picture().1);
    (wide as f32 * k, high as f32 * k)
}

impl Islands {
    pub fn new(window: &Window) -> Self {
        Self {
            art: None,
            reading: None,
            looked: None,
            useless: vec![],
            grounds: HashMap::new(),
            wanted: HashMap::new(),
            shown: HashMap::new(),
            lights: HashMap::new(),
            floor: (0, vec![]),
            making: None,
            clock: None,
            steps: [Instant::now(); 2],
            seeds: 0,
            flight: None,
            window: actions::handle(window),
        }
    }

    /// The islands show the textures of the game.
    pub fn real(&self) -> bool {
        self.art.as_ref().is_some_and(|art| !art.dark)
    }

    /// Looks for a client that has every texture. A download may have brought one.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        if self.real() || self.reading.is_some() {
            return;
        }
        let passed = self.looked.map(|last| last.elapsed());
        if let Some(wait) = passed.and_then(|passed| AGAIN.checked_sub(passed)) {
            self.reading = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    this.reading = None;
                    this.read(cx);
                });
            }));
            return;
        }
        self.looked = Some(Instant::now());
        let root = cx.try_global::<ArtRoot>().map(|root| root.0.clone());
        let svg = cx.svg_renderer();
        let known = self.useless.clone();
        let found = cx.background_executor().spawn(async move {
            let clients = root.map(|root| launcher_platform::art::clients(&root));
            let clients = clients.unwrap_or_default();
            if !known.is_empty() && clients == known {
                return (None, known);
            }
            let art = clients
                .iter()
                .find_map(|client| Art::from_client(client, &svg));
            (art, clients)
        });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let (found, clients) = found.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                if let Some(art) = found {
                    this.art = Some(Arc::new(art));
                    this.useless = vec![];
                } else {
                    this.useless = clients;
                    if this.art.is_some() {
                        return;
                    }
                    this.art = Some(Arc::new(Art::dark()));
                }
                cx.notify();
            });
        }));
    }

    /// Forgets the islands of what is gone.
    pub fn keep(&mut self, mut stays: impl FnMut(Spot) -> bool, cx: &mut Context<Self>) {
        let flight = self.flight.as_ref();
        let mut stays = |spot| flight.is_some_and(|flight| flight.has(spot)) || stays(spot);
        self.wanted.retain(|spot, _| stays(*spot));
        let gone: Vec<_> = self.shown.keys().filter(|s| !stays(**s)).copied().collect();
        for spot in &gone {
            if let Some(old) = self.shown.remove(spot) {
                drop_layers(old.layers(), cx);
            }
        }
        if !gone.is_empty() {
            self.drop_grounds(cx);
        }
    }

    fn drop_grounds(&mut self, cx: &mut Context<Self>) {
        let used: Vec<_> = self.shown.values().map(|shown| shown.key).collect();
        let old = self.grounds.extract_if(|key, _| !used.contains(key));
        for (_, ground) in old {
            cx.drop_image(ground.still.0.clone(), None);
            cx.drop_image(ground.shadow.0.clone(), None);
        }
    }

    /// The largest island that fits whole in `area`, or `None` when none does. `lift` goes from 0
    /// to 1 as the pointer arrives.
    pub fn show(
        &mut self,
        spot: Spot,
        style: Style,
        area: gpui::Size<f32>,
        lift: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let scale = window.scale_factor();
        let k = texel(scale);
        let texels = |points: f32| (points * scale / k as f32 + 0.01) as i32;
        let extent = Extent::within(texels(area.width), texels(area.height))?;
        let Some(art) = &self.art else {
            self.read(cx);
            return Some(div().into_any_element());
        };
        let key = Key {
            place: style.place(),
            off: style.off(),
            dark: art.dark,
            extent,
            k,
        };
        let calm = cx.reduce_motion();
        let mut missing = true;
        if let Some(shown) = self.shown.get_mut(&spot).filter(|shown| shown.key == key) {
            let goal = shown.ground.goal(style.built);
            // Without motion, the next picture has the blocks already in place.
            missing = calm && goal != shown.goal;
            let live = style.live && !calm && shown.key.dark && !shown.key.off;
            if !calm && (goal, live) != (shown.goal, shown.live) {
                (shown.goal, shown.live, shown.busy) = (goal, live, true);
            }
        }
        if matches!(spot, Spot::Top(_)) && self.floor.0 != k {
            let old = std::mem::replace(&mut self.floor, (k, floor(k, &cx.svg_renderer())));
            old.1.into_iter().for_each(|tile| cx.drop_image(tile, None));
        }
        let shown = self.shown.get(&spot);
        let flight = self.flight.as_mut().filter(|flight| flight.to == spot);
        let away = flight.is_some();
        if let Some(flight) = flight.filter(|_| shown.is_some_and(|shown| shown.key == key)) {
            flight.ready();
        }
        // The last blocks come home before the game takes their place.
        missing &= calm || !shown.is_some_and(|shown| shown.key.dark && shown.busy);
        let blur = 14. * scale / k as f32;
        let missing = missing.then_some((spot, (key, blur, style.built)));
        let floor = shown.filter(|_| matches!(spot, Spot::Top(_)));
        let floor = floor.map(|shown| self.lay(shown, scale));
        let wait = away.then(|| self.wait(shown, lift, scale));
        let island = shown.filter(|_| !away);
        let island = island.map(|shown| self.stage(shown, lift, scale, cx));
        let this = cx.weak_entity();
        let ask = move |area: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
            let inside = window.content_mask().bounds.intersects(&area);
            if let Some((spot, wanted)) = missing.filter(|_| inside) {
                cx.defer(move |cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.wanted.insert(spot, wanted);
                        this.make(cx);
                    });
                });
            }
        };
        let ask = canvas(|_, _, _| (), ask).absolute().inset_0();
        let all = div().absolute().inset_0().child(ask);
        Some(
            all.children(floor)
                .children(wait)
                .children(island)
                .into_any_element(),
        )
    }

    /// The light of a place, over the whole parent. Without a place it is gray.
    pub fn light(
        &mut self,
        glow: Glow,
        place: Option<Place>,
        opacity: f32,
        corners: Corners<Pixels>,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let make = || light(glow, place, &cx.svg_renderer());
        let image = self.lights.entry((glow, place)).or_insert_with(make);
        let image = image.clone();
        let paint = move |area: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
            let side = i32::from(image.size(0).width) as f32;
            let edge = area.size.map(|v| v / (side - 2.));
            let whole = Bounds::new(
                area.origin - point(edge.width, edge.height),
                area.size + edge + edge,
            );
            stretch(image, whole, corners, window);
        };
        let light = canvas(|_, _, _| (), paint).size_full();
        div().absolute().inset_0().opacity(opacity).child(light)
    }

    /// The floor around the island, in line with its base. It fades out before the text.
    fn lay(&self, shown: &Shown, scale: f32) -> impl IntoElement + use<> {
        let tiles = self.floor.1.clone();
        let [_, _, _, high] = shown.ground.still.1;
        let u = shown.key.k as f32 / scale;
        let base = shown.ground.base as f32 - high as f32 / 2.;
        let paint = move |area: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
            let on = |v: f32| (v * scale).round() / scale;
            let [left, top] = [area.origin.x, area.origin.y].map(f32::from);
            let [w, h] = [area.size.width, area.size.height].map(f32::from);
            let (x, y) = (on(left + w / 2.), on(top + h / 2.) + base * u);
            let (reach, down) = (w * 0.68, h * 0.95);
            let (wide, tall) = (64. * u, 32. * u);
            let across = (reach / wide).ceil() as i32;
            let (up, under) = ((y - top) / tall, (top + h - y) / tall);
            for j in -up.ceil() as i32..under.ceil() as i32 {
                for i in -across..across {
                    let (tx, ty) = (x + i as f32 * wide, y + j as f32 * tall);
                    let far = (tx + wide / 2. - x) / reach;
                    let far = far.hypot((ty + tall / 2. - top - h * 0.56) / down);
                    let part = ((1. - far) / 0.65).clamp(0., 1.);
                    let Some(step) = ((part * FADE as f32).ceil() as usize).checked_sub(1) else {
                        continue;
                    };
                    let at = Bounds::new(point(px(on(tx)), px(on(ty))), size(px(wide), px(tall)));
                    let tile = tiles[step].clone();
                    let _ = window.paint_image(at, at, Corners::default(), tile, 0, false);
                }
            }
        };
        canvas(|_, _, _| (), paint).absolute().inset_0()
    }

    /// The island in place, on whole pixels of the screen.
    fn stage(
        &self,
        shown: &Shown,
        lift: f32,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let since = shown.before.as_ref();
        let part = since.map_or(1., |(_, since)| since.elapsed().div_duration_f32(REVEAL));
        let under = shown.before.as_ref().map(|(before, _)| before.clone());
        let under = under.map(|before| {
            div()
                .absolute()
                .inset_0()
                .child(self.paint(shown, before, lift, scale, cx))
        });
        let island = self.paint(shown, shown.whole(), lift, scale, cx);
        let island = div().absolute().inset_0().child(island);
        div()
            .absolute()
            .inset_0()
            .children(under)
            .child(island.opacity(part.min(1.)))
    }

    fn paint(
        &self,
        shown: &Shown,
        layers: Vec<Layer>,
        lift: f32,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let draw = self.draw(shown, layers, scale, cx);
        let (whole, middle) = (shown.size(scale), shown.middle(scale));
        let at = shown.at.clone();
        let paint = move |area: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
            let inside = window.content_mask().bounds.intersects(&area);
            let center = area.center();
            let left = center.x - whole.width / 2.;
            let top = center.y - whole.height / 2. - px(LIFT * lift);
            let corner = point(left, top);
            at.set(inside.then_some(corner + middle));
            draw(corner, inside, window, cx);
        };
        canvas(|_, _, _| (), paint).absolute().inset_0()
    }

    /// Paints the island from its corner, on whole pixels of the screen.
    fn draw(
        &self,
        shown: &Shown,
        layers: Vec<Layer>,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> impl FnOnce(Point<Pixels>, bool, &mut Window, &mut App) + use<> {
        let [_, _, wide, high] = shown.ground.still.1;
        let (shadow, pad) = shown.ground.shadow.clone();
        let seen = shown.seen.clone();
        let (moves, resting) = (shown.moves(), self.clock.is_none());
        let u = shown.key.k as f32 / scale;
        let this = cx.weak_entity();
        move |corner: Point<Pixels>, inside: bool, window: &mut Window, cx: &mut App| {
            if inside {
                seen.set(Instant::now());
            }
            if inside && moves && resting && !cx.reduce_motion() && window.is_visible() {
                let this = this.clone();
                window.defer(cx, move |window, cx| {
                    let _ = this.update(cx, |this, cx| this.wake(window, cx));
                });
            }
            let on = |v: Pixels| px((f32::from(v) * scale).round() / scale);
            let corner = point(on(corner.x), on(corner.y));
            let pad = pad as f32;
            let (w, h) = (wide as f32 + pad * 2., high as f32 + pad * 2.);
            let at = corner + point(px(-pad * u), px(16. - pad * u));
            let whole = Bounds::new(at, size(px(w * u), px(h * u)));
            stretch(shadow, whole, Corners::default(), window);
            let mut image = |image, x: f32, y: f32, w: f32, h: f32| {
                let at = corner + point(px(x * u), px(y * u));
                let area = Bounds::new(at, size(px(w * u), px(h * u)));
                let _ = window.paint_image(area, area, Corners::default(), image, 0, false);
            };
            for (layer, at) in layers {
                let [x, y, w, h] = at.map(|v| v as f32);
                image(layer, x, y, w, h);
            }
        }
    }

    /// Makes the pictures that are missing, one at a time and outside the thread of the window.
    fn make(&mut self, cx: &mut Context<Self>) {
        if self.making.is_some() {
            return;
        }
        let next = self.wanted.iter().min_by_key(|(spot, _)| match spot {
            Spot::Form | Spot::Top(_) | Spot::Screen(_) => 0,
            // The newest instances come first in the library.
            Spot::Card(id) => i64::MAX - id,
        });
        let Some((&spot, &(key, blur, built))) = next else {
            return;
        };
        let Some(art) = self.art.clone().filter(|art| art.dark == key.dark) else {
            return;
        };
        self.seeds += 1;
        let (seed, ground) = (self.seeds, self.grounds.get(&key).cloned());
        let svg = cx.svg_renderer();
        let work = cx.background_executor().spawn(async move {
            let make = || {
                let what = (key.place, key.off);
                Arc::new(Ground::new(what, art, key.extent, key.k, blur, svg))
            };
            let ground = ground.unwrap_or_else(make);
            let mut scene = Scene::new(ground.clone(), seed, key.off, built);
            let now = scene.now();
            (ground, scene, now)
        });
        self.making = Some(cx.spawn(async move |this, cx| {
            let (ground, scene, now) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.making = None;
                if this.wanted.get(&spot).is_some_and(|(now, ..)| *now == key) {
                    this.wanted.remove(&spot);
                    this.grounds.insert(key, ground.clone());
                    let old = this.shown.remove(&spot);
                    let arrived = old
                        .as_ref()
                        .is_some_and(|old| old.key.dark && !key.dark && old.key.place == key.place);
                    let before = match old {
                        Some(old) if arrived && !cx.reduce_motion() => {
                            Some((old.layers(), Instant::now()))
                        }
                        Some(old) => {
                            drop_layers(old.layers(), cx);
                            None
                        }
                        None => None,
                    };
                    let new = Shown {
                        key,
                        goal: ground.goal(built),
                        live: false,
                        busy: false,
                        flies: false,
                        before,
                        ground,
                        scene: Arc::new(Mutex::new(scene)),
                        now,
                        seen: Rc::new(Cell::new(Instant::now())),
                        at: Rc::default(),
                    };
                    this.shown.insert(spot, new);
                    this.leave(cx);
                    this.drop_grounds(cx);
                }
                this.make(cx);
                cx.notify();
            });
        }));
    }

    /// Drops the ones that left the screen first when there are too many.
    fn leave(&mut self, cx: &mut Context<Self>) {
        while self.shown.len() > READY {
            let old = self.shown.iter().map(|(spot, s)| (s.seen.get(), *spot));
            let old = old.min_by_key(|(seen, _)| *seen);
            let Some((_, spot)) = old.filter(|(seen, _)| seen.elapsed() > AGAIN) else {
                return;
            };
            if let Some(old) = self.shown.remove(&spot) {
                drop_layers(old.layers(), cx);
            }
        }
    }

    /// Those on the screen now. Two steps without being painted mean that it left.
    fn visible(&self) -> Vec<Turn> {
        let shown = self.shown.iter();
        let shown = shown.filter(|(_, s)| s.moves() && s.seen.get() >= self.steps[0]);
        shown
            .map(|(spot, s)| (*spot, (s.goal, s.live), s.scene.clone()))
            .collect()
    }

    /// Starts the clock, which stops by itself when nothing moves on the screen.
    fn wake(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clock.is_some() {
            return;
        }
        let now = Instant::now();
        self.steps = [now.checked_sub(STEP * 2).unwrap_or(now); 2];
        self.clock = Some(cx.spawn_in(window, async move |this, cx| {
            let mut next = Instant::now();
            loop {
                let hidden =
                    |this: &mut Self, _: &mut Context<Self>| this.window.is_some_and(covered);
                while this.update(cx, hidden).unwrap_or(false) {
                    let wait = Duration::from_millis(500);
                    cx.background_executor().timer(wait).await;
                }
                let quick = |this: &mut Self, _: &mut Context<Self>| {
                    this.shown.values().any(|shown| shown.flies)
                };
                let step = match this.update(cx, quick) {
                    Ok(true) => QUICK,
                    _ => STEP,
                };
                next = (next + step).max(Instant::now());
                let wait = next.saturating_duration_since(Instant::now());
                cx.background_executor().timer(wait).await;
                let scenes = this.update_in(cx, |this, window, cx| {
                    let scenes = this.visible();
                    if scenes.is_empty() || cx.reduce_motion() || !window.is_visible() {
                        this.clock = None;
                        return vec![];
                    }
                    scenes
                });
                let scenes = scenes.unwrap_or_default();
                if scenes.is_empty() {
                    return;
                }
                let work = cx.background_executor().spawn(async move {
                    let step = |(spot, to, scene): Turn| {
                        let mut scene = scene.lock().unwrap_or_else(PoisonError::into_inner);
                        let now = scene.step(to.0, to.1);
                        (spot, to, now, !scene.rests(to.0, to.1), scene.flies())
                    };
                    scenes.into_iter().map(step).collect::<Vec<_>>()
                });
                let done = work.await;
                let shown = this.update(cx, |this, cx| {
                    for (spot, to, now, busy, flies) in done {
                        let Some(shown) = this.shown.get_mut(&spot) else {
                            continue;
                        };
                        if let Some(now) = now {
                            drop_layers(std::mem::replace(&mut shown.now, now), cx);
                        }
                        shown.flies = flies;
                        shown.busy = shown.key.dark && (busy || (shown.goal, shown.live) != to);
                        let over = |(_, since): &mut (_, Instant)| since.elapsed() > REVEAL;
                        if let Some((before, _)) = shown.before.take_if(over) {
                            drop_layers(before, cx);
                        }
                    }
                    this.steps = [this.steps[1], Instant::now()];
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        }));
    }
}

/// Paints all but the outer texels, which mix with other pictures in the memory of the card.
fn stretch(
    image: Arc<RenderImage>,
    whole: Bounds<Pixels>,
    corners: Corners<Pixels>,
    window: &mut Window,
) {
    let texels = image.size(0).map(|v| i32::from(v) as f32);
    let edge = point(
        whole.size.width / texels.width,
        whole.size.height / texels.height,
    );
    let inner = Bounds::from_corners(whole.origin + edge, whole.bottom_right() - edge);
    let _ = window.paint_image(inner, whole, corners, image, 0, false);
}

fn drop_layers(layers: Vec<Layer>, cx: &mut App) {
    for (image, _) in layers {
        cx.drop_image(image, None);
    }
}

#[cfg(test)]
mod tests;
