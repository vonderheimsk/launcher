//! From an island to the pictures that the window paints.
use super::{
    art::Art,
    plain::{Drawn, Motion, Plain, tint},
    world::{Island, View},
};
use gpui::{Image, ImageFormat, RenderImage, SvgRenderer};
use launcher_core::places::Place;
use std::{sync::Arc, time::Instant};

/// RGBA in, a picture out. The format has only a header before the pixels.
pub(crate) fn picture(w: u32, h: u32, rgba: &[u8], svg: &SvgRenderer) -> Arc<RenderImage> {
    let head =
        format!("P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n");
    let mut bytes = Vec::with_capacity(head.len() + rgba.len());
    bytes.extend_from_slice(head.as_bytes());
    bytes.extend_from_slice(rgba);
    Image::from_bytes(ImageFormat::Pnm, bytes)
        .to_image_data(svg.clone())
        .expect("a header followed by its pixels")
}

/// Every texel becomes `k` × `k` pixels.
fn enlarge(d: &[u8], w: usize, k: usize) -> Vec<u8> {
    if k == 1 {
        return d.to_vec();
    }
    let wide = w * 4 * k;
    let mut out = vec![0; d.len() * k * k];
    for (row, lines) in d.chunks_exact(w * 4).zip(out.chunks_exact_mut(wide * k)) {
        let (first, rest) = lines.split_at_mut(wide);
        for (p, o) in row
            .as_chunks::<4>()
            .0
            .iter()
            .zip(first.chunks_exact_mut(4 * k))
        {
            o.as_chunks_mut::<4>()
                .0
                .iter_mut()
                .for_each(|o| o.copy_from_slice(p));
        }
        rest.chunks_exact_mut(wide)
            .for_each(|o| o.copy_from_slice(first));
    }
    out
}

/// A picture and where it goes, in texels: left, top, width and height.
pub(super) type Layer = (Arc<RenderImage>, [i32; 4]);

/// Side of a tile, in pixels of the screen. Each picture over 512 pixels gets a texture of its
/// own, and one for each step piles up.
const TILE: i32 = 64;

/// Blocks to each side of the center.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Extent {
    Small,
    Medium,
    Large,
}

impl Extent {
    const ALL: [Self; 3] = [Self::Large, Self::Medium, Self::Small];

    pub fn blocks(self) -> i32 {
        match self {
            Self::Small => 3,
            Self::Medium => 5,
            Self::Large => 7,
        }
    }

    /// The lowest layer of ground.
    pub fn low(self) -> i32 {
        if self == Self::Small { -1 } else { -2 }
    }

    /// Of the picture, in texels. What flies around the island needs the margin.
    pub fn picture(self) -> (i32, i32) {
        match self {
            Self::Small => (232, 212),
            Self::Medium => (360, 300),
            Self::Large => (488, 380),
        }
    }

    /// Of the largest island, in texels.
    pub fn needs(self) -> (i32, i32) {
        match self {
            Self::Small => (224, 206),
            Self::Medium => (352, 264),
            Self::Large => (480, 352),
        }
    }

    /// The largest one that fits whole.
    pub fn within(w: i32, h: i32) -> Option<Self> {
        let fits = |extent: &Self| {
            let (wide, high) = extent.needs();
            wide <= w && high <= h
        };
        Self::ALL.into_iter().find(fits)
    }
}

/// What equal islands share.
pub(super) struct Ground {
    kind: Kind,
    /// In texels.
    size: (i32, i32),
    svg: SvgRenderer,
    /// Pixels for each texel.
    k: usize,
    pub still: Layer,
    /// With its margin, in texels.
    pub shadow: (Arc<RenderImage>, i32),
    /// How far down the middle of the ground is, in texels.
    pub base: i32,
}

enum Kind {
    Game { view: View, fresh: Box<Island> },
    Plain(Plain),
}

impl Ground {
    /// `off` takes its color, and `blur` is in texels.
    pub fn new(
        (place, off): (Place, bool),
        art: Arc<Art>,
        extent: Extent,
        k: usize,
        blur: f32,
        svg: SvgRenderer,
    ) -> Self {
        let (w, h) = extent.picture();
        let (still, shadow, kind) = if art.dark {
            let plain = Plain::new(place, off, extent);
            let whole = plain.draw(&plain.start(0), 1, None).rgba;
            // Every block may move, so nothing stays under the others.
            let still = picture(1, 1, &[0; 4], &svg);
            (
                still,
                shadow(&whole, (w, h), blur, &svg),
                Kind::Plain(plain),
            )
        } else {
            let mut fresh = Box::new(Island::new(place, art, 0));
            let mut view = fresh.view(w, h, extent.blocks(), extent.low());
            if off {
                dim(&mut view.still);
            }
            fresh.settle();
            let large = enlarge(&view.still, w as usize, k);
            let still = picture(w as u32 * k as u32, h as u32 * k as u32, &large, &svg);
            let shadow = shadow(&view.still, (w, h), blur, &svg);
            (still, shadow, Kind::Game { view, fresh })
        };
        let base = match &kind {
            Kind::Game { view, .. } => view.oy,
            Kind::Plain(plain) => plain.zero[1] as i32,
        };
        Self {
            base,
            kind,
            size: (w, h),
            svg,
            k,
            still: (still, [0, 0, w, h]),
            shadow,
        }
    }

    /// How many phases of the assembly `built` thousandths reach.
    pub fn goal(&self, built: u16) -> usize {
        match &self.kind {
            Kind::Game { .. } => 0,
            Kind::Plain(plain) => plain.goal(built),
        }
    }

    /// Only what differs from the still picture. Each value has `k` pixels to a side.
    fn tiles(&self, now: &[u8], still: Option<&[u8]>, k: usize) -> Vec<Layer> {
        // Pixels of the pictures for each texel.
        let dense = (self.k / k) as i32;
        let (w, h) = (self.size.0 * dense, self.size.1 * dense);
        let side = (TILE / self.k as i32).max(1) * dense;
        let mut out = vec![];
        let corners = (0..h).step_by(side as usize);
        let corners = corners.flat_map(|y| (0..w).step_by(side as usize).map(move |x| (x, y)));
        // Tiles of one size fill the gaps of the old ones, so the textures do not multiply.
        let mut cut = vec![0; (side * side * 4) as usize];
        let nothing = vec![0; (side * 4) as usize];
        for (x, y) in corners {
            let (tw, th) = (side.min(w - x), side.min(h - y));
            let mut any = false;
            cut.fill(0);
            for row in 0..th {
                let a = (((y + row) * w + x) * 4) as usize;
                let line = a..a + (tw * 4) as usize;
                let (new, old) = match still {
                    Some(still) => (&now[line.clone()], &still[line]),
                    None => (&now[line], &nothing[..(tw * 4) as usize]),
                };
                if new == old {
                    continue;
                }
                any = true;
                let to = &mut cut[(row * side * 4) as usize..];
                let texels = new.as_chunks::<4>().0.iter();
                let texels = texels.zip(old.as_chunks::<4>().0.iter());
                for ((p, s), o) in texels.zip(to.as_chunks_mut::<4>().0.iter_mut()) {
                    if p != s {
                        o.copy_from_slice(p);
                    }
                }
            }
            if any {
                let large = enlarge(&cut, side as usize, k);
                let pixels = (side * k as i32) as u32;
                let tile = picture(pixels, pixels, &large, &self.svg);
                let texels = side / dense;
                out.push((tile, [x / dense, y / dense, texels, texels]));
            }
        }
        out
    }
}

fn dim(rgba: &mut [u8]) {
    for [r, g, b, _] in rgba.as_chunks_mut::<4>().0 {
        let [red, green, blue] = [*r, *g, *b].map(f32::from);
        let v = (red * 0.2126 + green * 0.7152 + blue * 0.0722) * 0.62;
        [*r, *g, *b] = [v as u8; 3];
    }
}

/// One island over its ground, with a life of its own.
pub(super) struct Scene {
    ground: Arc<Ground>,
    life: Life,
}

enum Life {
    Still,
    Living(Box<Island>),
    Assembling(Assembly),
}

struct Assembly {
    motion: Motion,
    last: Instant,
    /// Kept only while something moves.
    drawn: Option<Drawn>,
}

impl Scene {
    /// `built` is in thousandths.
    pub fn new(ground: Arc<Ground>, seed: u64, off: bool, built: u16) -> Self {
        let life = match &ground.kind {
            Kind::Plain(plain) => Life::Assembling(Assembly {
                motion: plain.start(plain.goal(built)),
                last: Instant::now(),
                drawn: None,
            }),
            Kind::Game { .. } if off => Life::Still,
            Kind::Game { fresh, .. } => {
                let mut island = fresh.again(seed);
                island.live();
                Life::Living(Box::new(island))
            }
        };
        Self { ground, life }
    }

    /// What moves, over the still picture, or `None` when nothing changed.
    pub fn step(&mut self, goal: usize, live: bool) -> Option<Vec<Layer>> {
        match &mut self.life {
            Life::Still => return None,
            Life::Living(island) => island.step(),
            Life::Assembling(all) => {
                let Kind::Plain(plain) = &self.ground.kind else {
                    return None;
                };
                // Large pictures take longer than a step.
                let passed = all.last.elapsed().as_secs_f32().min(0.1);
                all.last = Instant::now();
                if !all.motion.step(plain, goal, live, passed) {
                    return None;
                }
                let k = self.ground.k as i32;
                let before = all.drawn.take();
                if !all.motion.rests(goal, live) {
                    let drawn = plain.draw(&all.motion, k, before);
                    let layers = self.ground.tiles(&drawn.rgba, None, 1);
                    all.drawn = Some(drawn);
                    return Some(layers);
                }
            }
        }
        Some(self.now())
    }

    /// Nothing moves until the goal changes.
    pub fn rests(&self, goal: usize, live: bool) -> bool {
        match &self.life {
            Life::Still => true,
            Life::Living(_) => false,
            Life::Assembling(all) => all.motion.rests(goal, live),
        }
    }

    pub fn flies(&self) -> bool {
        matches!(&self.life, Life::Assembling(all) if all.motion.flies())
    }

    pub fn now(&mut self) -> Vec<Layer> {
        let ground = &self.ground;
        match (&mut self.life, &ground.kind) {
            (Life::Living(island), Kind::Game { view, .. }) => {
                ground.tiles(&island.draw(view), Some(&view.still), ground.k)
            }
            (Life::Assembling(all), Kind::Plain(plain)) => {
                let drawn = plain.draw(&all.motion, ground.k as i32, None);
                ground.tiles(&drawn.rgba, None, 1)
            }
            _ => vec![],
        }
    }
}

/// The outline of the island, blurred, at a quarter of its size.
fn shadow(
    still: &[u8],
    (w, h): (i32, i32),
    blur: f32,
    svg: &SvgRenderer,
) -> (Arc<RenderImage>, i32) {
    let pad = (blur * 3.).ceil() as i32 / 4 * 4 + 4;
    let (sw, sh) = (((w + pad * 2) / 4) as usize, ((h + pad * 2) / 4) as usize);
    let mut a = vec![0f32; sw * sh];
    for (i, p) in still.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (i as i32 % w, i as i32 / w);
        let at = ((y + pad) / 4) as usize * sw + ((x + pad) / 4) as usize;
        if p[3] > 0 && at < a.len() {
            a[at] += 1. / 16.;
        }
    }
    let s = blur / 4.;
    let r = (s * 3.).ceil() as i32;
    let kernel: Vec<f32> = (-r..=r)
        .map(|i| (-((i * i) as f32) / (2. * s * s)).exp())
        .collect();
    let total: f32 = kernel.iter().sum();
    for (step, count, lines, across) in [(1, sw, sh, sw), (sw, sh, sw, 1)] {
        let from = a.clone();
        for (l, i) in (0..lines).flat_map(|l| (0..count).map(move |i| (l, i))) {
            let near = kernel.iter().zip(i as i32 - r..);
            let near = near.filter(|(_, j)| (0..count as i32).contains(j));
            let sum: f32 = near
                .map(|(k, j)| k * from[l * across + j as usize * step])
                .sum();
            a[l * across + i * step] = sum / total;
        }
    }
    let d = a.iter().flat_map(|v| [0, 0, 0, (v * 0.42 * 255.) as u8]);
    let d: Vec<_> = d.collect();
    (picture(sw as u32, sh as u32, &d, svg), pad)
}

/// A light of the place, stretched over what it fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Glow {
    /// Behind a small island.
    Card,
    /// Behind the large one.
    Stage,
    /// At the top of the page.
    Page,
}

impl Glow {
    /// The middle and the reach, as parts of what it fills.
    fn shape(self) -> [f32; 4] {
        match self {
            Self::Card => [0.5, 0.5, 0.74, 0.5],
            Self::Stage => [0.72, 0.46, 0.72, 1.05],
            Self::Page => [0.6, 0., 0.75, 1.],
        }
    }
}

/// What the panel of the large island takes from its place.
fn shade(place: Option<Place>) -> [u8; 3] {
    match place {
        Some(Place::Workshop) => [0x30, 0x2c, 0x22],
        Some(Place::Cherry) => [0x35, 0x27, 0x2e],
        Some(Place::Lake) => [0x23, 0x2f, 0x26],
        Some(Place::Nether) => [0x38, 0x22, 0x1c],
        Some(Place::Desert) => [0x33, 0x2e, 0x22],
        Some(Place::Igloo) => [0x23, 0x2b, 0x3a],
        None => [0x2a, 0x2a, 0x2e],
    }
}

pub(super) fn light(glow: Glow, place: Option<Place>, svg: &SvgRenderer) -> Arc<RenderImage> {
    const SIDE: u32 = 96;
    let [r, g, b] = match glow {
        Glow::Stage => shade(place),
        _ => place.map_or([150, 150, 156], tint),
    };
    let most = match place {
        _ if glow != Glow::Page => 1.,
        None => 0.05,
        Some(Place::Lake | Place::Desert) => 0.12,
        Some(Place::Workshop | Place::Cherry) => 0.13,
        Some(Place::Nether | Place::Igloo) => 0.14,
    };
    let [x, y, wide, high] = glow.shape();
    let part = |v: u32| (v as f32 + 0.5) / SIDE as f32;
    let d = (0..SIDE * SIDE).flat_map(|i| {
        let (across, down) = (part(i % SIDE) - x, part(i / SIDE) - y);
        let far = (across / wide).hypot(down / high).min(1.);
        let a = match glow {
            Glow::Card if far < 0.55 => 0.24 - 0.11 * far / 0.55,
            Glow::Card => 0.13 * (1. - far) / 0.45,
            Glow::Stage => (1. - far / 0.78).max(0.),
            Glow::Page => most * (1. - far),
        };
        [r, g, b, (a * 255. + 0.5) as u8]
    });
    let d: Vec<_> = d.collect();
    picture(SIDE, SIDE, &d, svg)
}

/// Steps in which the floor fades out.
pub(super) const FADE: usize = 10;

/// One tile of the floor behind the large island, two blocks wide, from the faintest to the full
/// one.
pub(super) fn floor(k: usize, svg: &SvgRenderer) -> Vec<Arc<RenderImage>> {
    let (w, h) = (64, 32);
    let tile = |step: usize| {
        let a = (0.08 * 255. * step as f32 / FADE as f32).round() as u8;
        let mut d = vec![0; w * h * 4];
        for y in 0..h {
            for x in [y * 2, y * 2 + 1, 62 - y * 2, 63 - y * 2] {
                let at = (y * w + x) * 4;
                d[at..at + 4].copy_from_slice(&[255, 255, 255, a]);
            }
        }
        picture((w * k) as u32, (h * k) as u32, &enlarge(&d, w, k), svg)
    };
    (1..=FADE).map(tile).collect()
}

#[cfg(test)]
mod tests;
