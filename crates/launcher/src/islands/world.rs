//! An island: blocks seen from a corner, their light, and what lives on them. It follows
//! `docs/design/prototype/iso.js`, texel by texel.
use super::{
    art::{Art, Tex, sides},
    mobs::{self, Dot, Shape, TURN},
};
use launcher_core::places::Place;
use std::{collections::HashMap, f64::consts::PI, sync::Arc};

pub(super) type Rgb = [f64; 3];

/// Always the same number for the same two.
pub(super) fn rnd(a: i32, b: i32) -> f64 {
    let m = |x: u32, y: u32| x.wrapping_mul(y);
    let mut h =
        m(a.wrapping_add(11) as u32, 374_761_393) ^ m(b.wrapping_add(7) as u32, 668_265_263);
    h = m(h ^ (h >> 13), 1_274_126_177);
    f64::from(h ^ (h >> 16)) / 4_294_967_296.
}

pub(super) fn away(x: i32, y: i32, r: i32) -> bool {
    x.abs().max(y.abs()) > r
}

pub(super) fn hill(x: i32, y: i32, s: f64, a: f64) -> i32 {
    if x + y > 0 {
        return 0;
    }
    let (x, y) = (f64::from(x), f64::from(y));
    let v = (x * 0.33 + s).sin() + (y * 0.29 + s * 2.).cos() + ((x + y) * 0.17 + s).sin();
    round(v * a).max(0)
}

#[derive(Clone, Copy)]
pub(super) enum Small {
    /// Raised by this many texels.
    Lantern(i32),
    Torch,
    Post(&'static str),
    Flat(&'static str, i32),
}

#[derive(Clone, Copy, Default)]
pub(super) struct Block {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub n: &'static str,
    pub liquid: bool,
    /// Lava that falls.
    pub fall: bool,
    pub plant: bool,
    pub leaf: bool,
    /// Keeps its own light.
    pub lit: bool,
    /// A texel narrower on each side.
    pub inset: bool,
    pub small: Option<Small>,
    /// The tree or building that this block belongs to, shown whole or not at all.
    pub of: Option<(i32, i32)>,
    pub high: Option<i32>,
    pub faces: Option<[&'static str; 3]>,
    /// Side, then the lit rectangle on it.
    pub glow: Option<(char, [i32; 4])>,
}

pub(super) fn block(n: &'static str) -> Block {
    Block {
        n,
        ..Block::default()
    }
}

pub(super) fn plant(n: &'static str) -> Block {
    Block {
        plant: true,
        ..block(n)
    }
}

pub(super) fn small(small: Small) -> Block {
    Block {
        small: Some(small),
        ..block("")
    }
}

pub(super) fn low(n: &'static str, high: i32) -> Block {
    Block {
        high: Some(high),
        ..block(n)
    }
}

/// Position and reach, and whether it is outside the small island.
pub(super) type Light = ([f64; 4], bool);

/// Height over the ground, reach to each side, and whether it has no corners.
pub(super) type Layers = &'static [(i32, i32, bool)];

#[derive(Clone)]
struct Mob {
    shape: &'static Shape,
    px: f64,
    py: f64,
    yaw: f64,
    to: f64,
    wait: f64,
    go: f64,
    f: f64,
    look: f64,
    look_to: f64,
    look_for: f64,
    /// The last picture and what it shows. One is enough: the poses are too many to keep.
    pose: Option<([i32; 3], Vec<Dot>)>,
}

#[derive(Clone, Copy, Default)]
pub(super) enum Speck {
    #[default]
    Smoke,
    Flame,
    /// Leaps from the lava.
    Drop,
    Petal(usize),
    /// A color and a side.
    Dust(Rgb, i32),
}

/// A particle.
#[derive(Clone, Default)]
pub(super) struct Bit {
    pub p: [f64; 3],
    pub v: [f64; 3],
    pub weight: f64,
    pub n: Speck,
    pub sway: Option<f64>,
    pub a: f64,
    pub age: f64,
    pub max: f64,
    pub floor: f64,
    /// Distance from the center to the tree that it leaves.
    pub from: i32,
}

#[derive(Clone)]
pub(super) struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9) ^ 88_172_645_463_325_252)
    }

    pub fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The textures that move, in the order of `Island::flows`.
pub(super) const FLOWS: [&str; 5] = ["water", "cwater", "lava_still", "lava_flow", "fire_0"];
const LAVA: u8 = 2;
const FALL: u8 = 3;
const FIRE: u8 = 4;

/// A pixel of water, lava or fire, and what is behind it.
struct Wet {
    i: u32,
    u: u8,
    v: u8,
    flow: u8,
    f: f32,
    c: [u8; 4],
    dep: i16,
}

struct Buf {
    w: i32,
    h: i32,
    ox: i32,
    oy: i32,
    c: Vec<u8>,
    z: Vec<i16>,
    wet: Vec<Wet>,
}

fn clamp8(v: f64) -> u8 {
    v.clamp(0., 255.).round_ties_even() as u8
}

fn fast8(v: f64) -> u8 {
    (v + 0.5) as u8
}

type Shade<'a> = Box<dyn Fn(i32, i32) -> Rgb + 'a>;

struct Face<'a> {
    t: Tex,
    f: Shade<'a>,
    wet: Option<u8>,
}

fn face<'a>(t: Tex, f: impl Fn(i32, i32) -> Rgb + 'a) -> Option<Face<'a>> {
    Some(Face {
        t,
        f: Box::new(f),
        wet: None,
    })
}

impl Buf {
    #[allow(clippy::too_many_arguments)]
    fn px(&mut self, x: i32, y: i32, dep: i32, t: &Tex, u: i32, v: i32, f: Rgb, wet: Option<u8>) {
        let (x, y) = (x + self.ox, y + self.oy);
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let i = (y * self.w + x) as usize;
        if dep < self.z[i] as i32 {
            return;
        }
        let o = i * 4;
        if let Some(flow) = wet {
            let c = [self.c[o], self.c[o + 1], self.c[o + 2], self.c[o + 3]];
            self.wet.push(Wet {
                i: i as u32,
                u: u as u8,
                v: v as u8,
                flow,
                f: f[0] as f32,
                c,
                dep: dep as i16,
            });
            // What is behind the flames still counts.
            if flow != FIRE {
                self.z[i] = dep as i16;
            }
            return;
        }
        let s = ((v * t.w + u) * 4) as usize;
        if t.d[s + 3] < 100 {
            return;
        }
        self.z[i] = dep as i16;
        for q in 0..3 {
            self.c[o + q] = clamp8(t.d[s + q] as f64 * f[q]);
        }
        self.c[o + 3] = 255;
    }

    fn cube(&mut self, at: [i32; 3], size: [i32; 3], [t, l, r]: [Option<Face>; 3]) {
        let ([a, b, c], [da, db, dc]) = (at, size);
        let top = c + dc;
        if let Some(q) = t {
            let (a, b) = (a as f64, b as f64);
            let mut y = ((a + b) / 2.).floor() as i32 - top;
            while (y as f64) < (a + b + (da + db) as f64) / 2. - top as f64 {
                for x in (a - b) as i32 - db..(a - b) as i32 + da {
                    let (yf, xf) = (y as f64 + 0.5 + top as f64, (x as f64 + 0.5) / 2.);
                    let (pa, pb) = (yf + xf, yf - xf);
                    if pa >= a && pa < a + da as f64 && pb >= b && pb < b + db as f64 {
                        let (u, v) = ((pa - a) as i32, (pb - b) as i32);
                        self.px(x, y, (pa + pb) as i32 + top, &q.t, u, v, (q.f)(u, v), q.wet);
                    }
                }
                y += 1;
            }
        }
        let half = |v: i32| (v + 1).div_euclid(2);
        if let Some(q) = l {
            for i in 0..da {
                for j in 0..dc {
                    let k = a + i + b + db;
                    self.px(
                        a + i - b - db,
                        half(k) - top + j,
                        k + top - j,
                        &q.t,
                        i,
                        j,
                        (q.f)(i, j),
                        q.wet,
                    );
                }
            }
        }
        if let Some(q) = r {
            for k in 0..db {
                for j in 0..dc {
                    let (s, u) = (a + da + b + k, db - 1 - k);
                    self.px(
                        a + da - b - k - 1,
                        half(s) - top + j,
                        s + top - j,
                        &q.t,
                        u,
                        j,
                        (q.f)(u, j),
                        q.wet,
                    );
                }
            }
        }
    }
}

/// An island at one size, still.
pub(super) struct View {
    pub w: i32,
    pub h: i32,
    ox: i32,
    pub oy: i32,
    /// Blocks to each side of the center.
    n: i32,
    z: Vec<i16>,
    wet: Vec<Wet>,
    lights: Vec<Light>,
    /// RGBA.
    pub still: Vec<u8>,
}

#[derive(Clone)]
pub(super) struct Island {
    pub place: Place,
    art: Arc<Art>,
    at: Arc<HashMap<(i32, i32, i32), usize>>,
    blocks: Arc<Vec<Option<Block>>>,
    pub lights: Vec<Light>,
    pub amb: f64,
    pub dusk: Rgb,
    pub warm: Rgb,
    mobs: Vec<Mob>,
    pub bits: Vec<Bit>,
    flows: [Arc<Tex>; FLOWS.len()],
    pub tick: i64,
    pub rng: Rng,
}

fn mul(l: Rgb, f: f64) -> Rgb {
    l.map(|v| v * f)
}

fn round(v: f64) -> i32 {
    (v + 0.5).floor() as i32
}

fn wrap(a: f64) -> f64 {
    a.sin().atan2(a.cos())
}

fn light_at(amb: f64, dusk: Rgb, warm: Rgb, x: f64, y: f64, z: f64, from: &[Light]) -> Rgb {
    if amb >= 1. {
        return [1.; 3];
    }
    let (mut l, mut lit) = (amb, false);
    for ([a, b, c, p], _) in from {
        let d = ((a - x).powi(2) + (b - y).powi(2) + (c - z).powi(2)).sqrt();
        let v = 1. - d * 1.25 / p;
        if v > l {
            (l, lit) = (v, true);
        }
    }
    let k = if lit { (l - amb) / (1. - amb) } else { 0. };
    std::array::from_fn(|i| dusk[i] + (warm[i] - dusk[i]) * k)
}

/// Belongs to an island of `n` blocks to each side. A tree is shown whole or not at all.
fn on(q: &Block, n: i32, low: i32) -> bool {
    let near = q.x.abs() <= n && q.y.abs() <= n && q.z >= low;
    near && !q.of.is_some_and(|(x, y)| {
        let far = x.abs().max(y.abs());
        far > n || n > 3 && far == n
    })
}

impl Island {
    pub fn new(place: Place, art: Arc<Art>, seed: u64) -> Self {
        let mut w = Self {
            place,
            flows: FLOWS.map(|n| art.get(n)),
            art,
            at: Arc::default(),
            blocks: Arc::default(),
            lights: Vec::new(),
            amb: 1.,
            dusk: [1.; 3],
            warm: [1.; 3],
            mobs: Vec::new(),
            bits: Vec::new(),
            tick: -1,
            rng: Rng::new(seed),
        };
        w.build();
        w
    }

    /// The first ten seconds, so that nothing starts at the same place.
    pub fn live(&mut self) {
        (0..200).for_each(|_| self.step());
    }

    /// Keeps only the ground that the animals can reach. No more views after this.
    pub fn settle(&mut self) {
        let near = self.blocks.iter().flatten();
        let near = near.filter(|b| !away(b.x, b.y, 5) && b.z >= -1 && !self.mobs.is_empty());
        let blocks: Vec<_> = near.map(|b| Some(*b)).collect();
        let at = blocks.iter().flatten().enumerate();
        let at = at.map(|(i, b)| ((b.x, b.y, b.z), i)).collect();
        (self.blocks, self.at) = (Arc::new(blocks), Arc::new(at));
    }

    /// The same ground with another life on it.
    pub fn again(&self, seed: u64) -> Self {
        Self {
            rng: Rng::new(seed),
            ..self.clone()
        }
    }

    pub fn get(&self, x: i32, y: i32, z: i32) -> Option<&Block> {
        self.at
            .get(&(x, y, z))
            .and_then(|&i| self.blocks[i].as_ref())
    }

    pub fn set(&mut self, x: i32, y: i32, z: i32, b: Block) {
        let b = Some(Block { x, y, z, ..b });
        match self.at.get(&(x, y, z)) {
            Some(&i) => Arc::make_mut(&mut self.blocks)[i] = b,
            None => {
                Arc::make_mut(&mut self.at).insert((x, y, z), self.blocks.len());
                Arc::make_mut(&mut self.blocks).push(b);
            }
        }
    }

    pub fn fill(&mut self, x: [i32; 2], y: [i32; 2], z: [i32; 2], b: Block) {
        for x in x[0]..=x[1] {
            for y in y[0]..=y[1] {
                for z in z[0]..=z[1] {
                    self.set(x, y, z, b);
                }
            }
        }
    }

    pub fn remove(&mut self, x: i32, y: i32, z: i32) {
        if let Some(i) = Arc::make_mut(&mut self.at).remove(&(x, y, z)) {
            Arc::make_mut(&mut self.blocks)[i] = None;
        }
    }

    pub fn ground(&mut self, [top, mid, deep]: [&'static str; 3], ores: &[&'static str]) {
        for x in -21..=21 {
            for y in -21..=21 {
                let h = self.height(x, y);
                for z in -2..=h {
                    let n = if z == h {
                        top
                    } else if z >= h - 1 {
                        mid
                    } else if !ores.is_empty() && away(x, y, 3) && rnd(x * 31 + z, y) < 0.09 {
                        ores[(rnd(y, x * 17 + z) * ores.len() as f64) as usize]
                    } else {
                        deep
                    };
                    self.set(x, y, z, block(n));
                }
            }
        }
    }

    pub fn pool(&mut self, list: &[(i32, i32)], n: &'static str, bed: &'static str) {
        for &(x, y) in list {
            let h = self.height(x, y);
            self.set(
                x,
                y,
                h,
                Block {
                    liquid: true,
                    ..block(n)
                },
            );
            self.set(x, y, h - 1, block(bed));
        }
    }

    pub fn tree(
        &mut self,
        x: i32,
        y: i32,
        log: &'static str,
        leaf: &'static str,
        trunk: i32,
        layers: &[(i32, i32, bool)],
    ) {
        let h = self.height(x, y) + 1;
        let of = Some((x, y));
        for &(dz, r, cut) in layers {
            for i in -r..=r {
                for j in -r..=r {
                    if !(cut && i.abs() == r && j.abs() == r)
                        && self.get(x + i, y + j, h + dz).is_none()
                    {
                        self.set(
                            x + i,
                            y + j,
                            h + dz,
                            Block {
                                leaf: true,
                                of,
                                ..block(leaf)
                            },
                        );
                    }
                }
            }
        }
        for z in 0..trunk {
            self.set(x, y, h + z, Block { of, ..block(log) });
        }
    }

    pub fn plants(&mut self, list: &[(i32, i32, &'static str)]) {
        for &(x, y, n) in list {
            let z = self.height(x, y) + 1;
            self.set(x, y, z, plant(n));
        }
    }

    pub fn lamps(&mut self, list: &[[f64; 4]], far: bool) {
        self.lights.extend(list.iter().map(|l| (*l, far)));
    }

    pub fn mob(&mut self, shape: &'static Shape, x: i32, y: i32, d: f64) {
        let wait = 20. + self.rng.next() * 60.;
        self.mobs.push(Mob {
            shape,
            px: f64::from(x * 16 + 8),
            py: f64::from(y * 16 + 8),
            yaw: d * PI / 2.,
            to: d * PI / 2.,
            wait,
            go: 0.,
            f: 0.,
            look: 0.,
            look_to: 0.,
            look_for: 0.,
            pose: None,
        });
    }

    fn solid(&self, x: i32, y: i32, z: i32) -> bool {
        self.get(x, y, z)
            .is_some_and(|q| !q.liquid && !q.plant && q.small.is_none())
    }

    fn light(&self, x: f64, y: f64, z: f64, from: &[Light]) -> Rgb {
        light_at(self.amb, self.dusk, self.warm, x, y, z, from)
    }

    /// The blocks of an island of `n` to each side, and where its center goes in a height of `h`.
    pub fn within(&self, h: i32, n: i32, low: i32) -> (Vec<&Block>, i32) {
        let on = |q: &&Block| on(q, n, low);
        let list: Vec<&Block> = self.blocks.iter().flatten().filter(on).collect();
        let (mut a, mut b) = (i32::MAX, i32::MIN);
        for q in &list {
            let y = (q.x + q.y) * 8 - q.z * 16;
            a = a.min(y - 16);
            b = b.max(y + 16);
        }
        if b - a > h - 12 && low < -1 {
            return self.within(h, n, -1);
        }
        let mut oy = (6 - a).max(round((h - (b - a)) as f64 / 2. - a as f64));
        if b + oy > h - 6 && 6 - a < oy {
            oy = h - 6 - b;
        }
        (list, oy)
    }

    /// `n` blocks to each side of the center. `low` is the lowest layer of ground.
    pub fn view(&self, w: i32, h: i32, n: i32, low: i32) -> View {
        let (list, oy) = self.within(h, n, low);
        let low = list.iter().map(|q| q.z).min().unwrap_or(low);
        let ox = w / 2;
        let lights: Vec<Light> = self
            .lights
            .iter()
            .filter(|(l, far)| !far || l[0].abs() <= n as f64 && l[1].abs() <= n as f64)
            .copied()
            .collect();
        let size = (w * h) as usize;
        let mut buf = Buf {
            w,
            h,
            ox,
            oy,
            c: vec![0; size * 4],
            z: vec![-9999; size],
            wet: Vec::new(),
        };
        let here = |x, y, z| self.get(x, y, z).filter(|q| on(q, n, low));
        let mut wet = Vec::new();
        for q in &list {
            let (sx, sy) = ((q.x - q.y) * 16 + ox, (q.x + q.y) * 8 - q.z * 16 + oy);
            if sx < -34 || sx > w + 34 || sy < -40 || sy > h + 40 {
                continue;
            }
            if q.liquid || q.n == FLOWS[FIRE as usize] {
                wet.push(*q);
            } else {
                self.put(&mut buf, q, &lights, &here);
            }
        }
        for q in wet {
            self.pour(&mut buf, *q, &lights, &here);
        }
        let Buf { mut wet, z, c, .. } = buf;
        wet.retain(|p| {
            let z = z[p.i as usize];
            p.dep == z || p.flow == FIRE && p.dep > z
        });
        let mut view = View {
            w,
            h,
            ox,
            oy,
            n,
            z,
            wet,
            lights,
            still: c,
        };
        let mut still = std::mem::take(&mut view.still);
        self.pour_now(&view, &mut still);
        view.still = still;
        view
    }

    fn put<'a>(
        &'a self,
        buf: &mut Buf,
        q: &Block,
        lights: &[Light],
        here: &dyn Fn(i32, i32, i32) -> Option<&'a Block>,
    ) {
        let Block { x, y, z, .. } = *q;
        let (xf, yf, zf) = (x as f64, y as f64, z as f64);
        let reach: Vec<Light> = lights
            .iter()
            .filter(|([i, j, k, p], _)| {
                let d = ((i - xf).powi(2) + (j - yf).powi(2) + (k - zf).powi(2)).sqrt();
                d < p * (1. - self.amb) / 1.25 + 1.5
            })
            .copied()
            .collect();
        let up = if q.plant || q.small.is_some() {
            0.
        } else {
            0.5
        };
        let whole = self.light(xf, yf, zf + up, &reach);
        let covered = !q.leaf
            && (1..=6).any(|i| {
                here(x, y, z + i)
                    .is_some_and(|c| c.leaf || !c.plant && c.small.is_none() && !c.liquid)
            });
        let dark = if covered { 0.8 } else { 1. };
        let (a, b, c) = (x * 16, y * 16, z * 16);
        if q.plant {
            let t = self.art.get(q.n);
            let (sx, sy) = ((x - y) * 16 - 8, (x + y) * 8 + 8 - c - 15);
            for j in 0..16 {
                for i in 0..16 {
                    buf.px(
                        sx + i,
                        sy + j,
                        a + b + c + 24 + 15 - j,
                        &t,
                        i,
                        j,
                        mul(whole, dark),
                        None,
                    );
                }
            }
            return;
        }
        if let Some(s) = q.small {
            return self.put_small(buf, s, [a, b, c], whole);
        }
        let texel = |f: f64, i: i32, j: i32, side: char| {
            if self.amb >= 1. || q.lit {
                return [f; 3];
            }
            let (i, j) = (i as f64, j as f64);
            let (dx, dy, dz) = match side {
                't' => ((i + 0.5) / 16., (j + 0.5) / 16., 0.5),
                'l' => ((i + 0.5) / 16., 1., 0.5 - j / 16.),
                _ => (1., (15.5 - i) / 16., 0.5 - j / 16.),
            };
            mul(self.light(xf - 0.5 + dx, yf - 0.5 + dy, zf + dz, &reach), f)
        };
        let open = |i, j, k| match here(x + i, y + j, z + k) {
            None => true,
            Some(o) => {
                o.liquid
                    || o.plant
                    || o.small.is_some()
                    || o.high.is_some()
                    || o.inset
                    || q.high.is_some()
            }
        };
        let names = q.faces.unwrap_or_else(|| sides(q.n));
        if q.inset {
            let f = |i: usize, high, k: f64| {
                let t = self.art.get(names[i]).part(1, i32::from(i == 0), 14, high);
                face(t, move |_, _| mul(whole, k))
            };
            let faces = [f(0, 14, 1.), f(1, 16, 0.8), f(2, 16, 0.6)];
            return buf.cube([a + 1, b + 1, c], [14, 14, 16], faces);
        }
        let hg = q.high.unwrap_or(16);
        let wall =
            |i: i32, j: i32| here(x + i, y + j, z + 1).is_some() && self.solid(x + i, y + j, z + 1);
        let edges = [
            wall(-1, 0),
            false,
            wall(0, -1),
            false,
            wall(-1, -1),
            wall(1, -1),
            wall(-1, 1),
            false,
        ];
        let top = open(0, 0, 1).then(|| {
            face((*self.art.get(names[0])).clone(), move |u, v| {
                let e = [u, 15 - u, v, 15 - v];
                let mut o = 0f64;
                for i in 0..4 {
                    if edges[i] && e[i] < 10 {
                        o = o.max(0.36 - (e[i] >> 1) as f64 * 0.072);
                    }
                }
                for i in 4..8 {
                    let m = e[i % 2].max(e[if i < 6 { 2 } else { 3 }]);
                    if edges[i] && m < 8 {
                        o = o.max(0.26 - (m >> 1) as f64 * 0.065);
                    }
                }
                texel((1. - o) * dark, u, v, 't')
            })
        });
        let side = |k: usize, i: i32, j: i32, s: char, base: f64| {
            open(i, j, 0).then(|| {
                let t = self.art.get(names[k]);
                let t = if hg < 16 {
                    t.part(0, 16 - hg, 16, hg)
                } else {
                    (*t).clone()
                };
                let ground = self.solid(x + i, y + j, z - 1);
                let glow = q.glow.filter(|g| g.0 == s).map(|g| g.1);
                face(t, move |u, v| {
                    if let Some([x0, y0, x1, y1]) = glow
                        && (x0..=x1).contains(&u)
                        && (y0..=y1).contains(&v)
                    {
                        return [0.95; 3];
                    }
                    let foot = if ground && v > hg - 7 {
                        1. - (v - hg + 7) as f64 * 0.035
                    } else {
                        1.
                    };
                    texel(base * foot, u, v, s)
                })
            })
        };
        let faces = [
            top.flatten(),
            side(1, 0, 1, 'l', 0.8).flatten(),
            side(2, 1, 0, 'r', 0.6).flatten(),
        ];
        buf.cube([a, b, c], [16, 16, hg], faces);
    }

    fn put_small(&self, buf: &mut Buf, s: Small, [a, b, c]: [i32; 3], l: Rgb) {
        match s {
            Small::Lantern(dz) => {
                let t = self.art.get("lantern");
                let f = |x, y, w, h, k: f64| face(t.part(x, y, w, h), move |_, _| [k; 3]);
                let c = c + dz;
                buf.cube(
                    [a + 5, b + 5, c],
                    [6, 6, 7],
                    [f(0, 9, 6, 6, 1.), f(0, 2, 6, 7, 1.), f(0, 2, 6, 7, 0.9)],
                );
                buf.cube(
                    [a + 6, b + 6, c + 7],
                    [4, 4, 2],
                    [f(1, 10, 4, 4, 1.), f(1, 0, 4, 2, 1.), f(1, 0, 4, 2, 0.9)],
                );
            }
            Small::Torch => {
                let t = self.art.get("torch");
                let f = |h, k: f64| face(t.part(7, 6, 2, h), move |_, _| [k; 3]);
                buf.cube(
                    [a + 7, b + 7, c],
                    [2, 2, 10],
                    [f(2, 1.), f(10, 1.), f(10, 0.9)],
                );
            }
            Small::Post(n) => {
                let t = self.art.get(n);
                let f = |y, h, k: f64| face(t.part(6, y, 4, h), move |_, _| mul(l, k));
                buf.cube(
                    [a + 6, b + 6, c],
                    [4, 4, 16],
                    [f(6, 4, 1.), f(0, 16, 0.8), f(0, 16, 0.6)],
                );
            }
            Small::Flat(n, dz) => {
                let t = (*self.art.get(n)).clone();
                buf.cube(
                    [a, b, c + dz],
                    [16, 16, 1],
                    [face(t, move |_, _| l), None, None],
                );
            }
        }
    }

    fn pour<'a>(
        &'a self,
        buf: &mut Buf,
        q: Block,
        lights: &[Light],
        here: &dyn Fn(i32, i32, i32) -> Option<&'a Block>,
    ) {
        let Block { x, y, z, .. } = q;
        let (a, b, c) = (x * 16, y * 16, z * 16);
        let flow = FLOWS.iter().position(|n| *n == q.n).unwrap_or_default();
        let t = &self.flows[flow];
        let flow = flow as u8;
        if flow == FIRE {
            let (sx, sy) = ((x - y) * 16 - 8, (x + y) * 8 + 8 - c - 15);
            for j in 0..16 {
                for i in 0..16 {
                    let dep = a + b + c + 24 + 15 - j;
                    buf.px(sx + i, sy + j, dep, t, i, j, [1.; 3], Some(flow));
                }
            }
            return;
        }
        let l = self.light(x as f64, y as f64, z as f64, lights);
        let mean = (l[0] + l[1] + l[2]) / 3.;
        let f = |s: f64, flow: u8| {
            let k = if flow == LAVA || flow == FALL {
                1.
            } else {
                s * mean
            };
            face((**t).clone(), move |_, _| [k; 3]).map(|f| Face {
                wet: Some(flow),
                ..f
            })
        };
        let up = here(x, y, z + 1).is_some_and(|o| o.liquid);
        let falling = if q.fall { FALL } else { flow };
        let side = |i, j, s| {
            let open = here(x + i, y + j, z).is_none_or(|o| o.plant || o.small.is_some());
            open.then(|| f(s, falling)).flatten()
        };
        let top = if up { None } else { f(1., flow) };
        let faces = [top, side(0, 1, 0.8), side(1, 0, 0.65)];
        buf.cube([a, b, c], [16, 16, if up { 16 } else { 14 }], faces);
    }

    pub fn step(&mut self) {
        self.tick += 1;
        for i in 0..self.mobs.len() {
            self.walk(i);
        }
        self.life();
        self.bits.retain_mut(|p| {
            for q in 0..3 {
                p.p[q] += p.v[q];
            }
            p.v[2] -= p.weight;
            if let Some(s) = p.sway {
                p.p[0] += ((p.age + s) / 9.).sin() * 0.3;
                p.p[1] += ((p.age + s) / 11.).cos() * 0.3;
            }
            p.age += 1.;
            p.age < p.max && (p.v[2] > 0. || p.p[2] >= p.floor)
        });
    }

    fn free(&self, m: usize, a: f64) -> bool {
        let (c, s) = (a.cos(), a.sin());
        let me = &self.mobs[m];
        for (f, l) in [(15., 0.), (13., 6.), (13., -6.)] {
            let x = ((me.px + c * f - s * l) / 16.).floor() as i32;
            let y = ((me.py + s * f + c * l) / 16.).floor() as i32;
            let blocked = self.get(x, y, 1).is_some_and(|o| !o.n.contains("tuft"));
            if away(x, y, 3)
                || self.get(x, y, 0).is_none_or(|g| g.liquid)
                || self.solid(x, y, 2)
                || blocked
            {
                return false;
            }
        }
        !self.mobs.iter().enumerate().any(|(i, o)| {
            let (dx, dy) = (o.px - me.px, o.py - me.py);
            let e = (dx - c * 4.).hypot(dy - s * 4.);
            i != m && e < 28. && e < dx.hypot(dy)
        })
    }

    fn walk(&mut self, i: usize) {
        let mut r = || self.rng.next();
        let m = &mut self.mobs[i];
        m.look_for -= 1.;
        if m.look_for <= 0. {
            m.look_to = if r() < 0.4 { 0. } else { r() * 1.8 - 0.9 };
            m.look_for = 25. + r() * 70.;
        }
        let still = if m.go > 0. { 0.4 } else { 1. };
        m.look += (m.look_to * still - m.look).clamp(-0.09, 0.09);
        let turn = wrap(m.to - m.yaw);
        m.yaw += turn.clamp(-0.13, 0.13);
        if turn.abs() > 0.5 {
            m.f = (m.f + 0.34) % 16.;
            return;
        }
        if m.wait > 0. || m.go <= 0. {
            m.f = if m.f % 8. >= 0.5 {
                (m.f + 0.5) % 16.
            } else {
                0.
            };
        }
        m.wait -= 1.;
        if m.wait + 1. > 0. {
            return;
        }
        m.go -= 1.;
        if m.go + 1. <= 0. {
            if m.go > -2. && r() < 0.5 {
                m.wait = 40. + r() * 160.;
                m.go = -2.;
                return;
            }
            let (yaw, luck) = (m.yaw, [r(), r(), r(), r()]);
            let all: Vec<f64> = (0..8)
                .map(|q| q as f64 * PI / 4.)
                .filter(|a| self.free(i, *a))
                .collect();
            let pick = |l: &[f64], f: &dyn Fn(f64) -> bool| {
                l.iter().copied().filter(|a| f(*a)).collect::<Vec<_>>()
            };
            let on = pick(&all, &|a| wrap(a - yaw).abs() < 1.6);
            let near = if on.is_empty() { all } else { on };
            let straight = pick(&near, &|a| (2. * a).sin().abs() < 0.1);
            let a = if !straight.is_empty() && luck[0] < 0.75 {
                straight
            } else {
                near
            };
            let m = &mut self.mobs[i];
            if a.is_empty() {
                (m.wait, m.go) = (20., 0.);
                return;
            }
            m.to = a[(luck[1] * a.len() as f64) as usize];
            m.go = 30. + luck[2] * 70.;
            return;
        }
        let (to, wait) = (m.to, 6. + r() * 20.);
        let free = self.free(i, to);
        let m = &mut self.mobs[i];
        if !free {
            (m.go, m.wait) = (0., wait);
            return;
        }
        m.px += to.cos() * 0.5;
        m.py += to.sin() * 0.5;
        m.f = (m.f + 0.5) % 16.;
    }

    /// Water, lava and fire at this step.
    fn pour_now(&self, v: &View, d: &mut [u8]) {
        for p in &v.wet {
            d[p.i as usize * 4..][..4].copy_from_slice(&p.c);
        }
        let now = self.tick.max(0);
        let water = ((now >> 1) % 32) as usize * 256;
        let lava = (now >> 1) % 38;
        let lava = (if lava > 19 { 38 - lava } else { lava }) as usize * 256;
        let fire = (now % 32) as usize * 256;
        let fall = (now / 3 % 16) as usize;
        for p in &v.wet {
            let (u, w) = (usize::from(p.u), usize::from(p.v));
            let (at, a) = match p.flow {
                LAVA => (lava + w * 16 + u, 1.),
                FALL => ((w + 32 - fall) % 16 * 32 + u, 1.),
                FIRE => (fire + w * 16 + u, 1.),
                _ => (water + w * 16 + u, if p.c[3] > 0 { 0.72 } else { 0.9 }),
            };
            let s = &self.flows[usize::from(p.flow)].d[at * 4..][..4];
            if p.flow == FIRE && s[3] < 40 {
                continue;
            }
            let o = &mut d[p.i as usize * 4..][..4];
            for q in 0..3 {
                let lit = f64::from(s[q]) * f64::from(p.f);
                o[q] = fast8(f64::from(p.c[q]) * (1. - a) + lit * a);
            }
            o[3] = 255;
        }
    }

    /// The island of now, in RGBA.
    pub fn draw(&mut self, v: &View) -> Vec<u8> {
        let mut d = v.still.clone();
        self.pour_now(v, &mut d);
        let mut dot = |x: i32, y: i32, dep: f64, c: Rgb, a: f64| {
            let (x, y) = (x + v.ox, y + v.oy);
            if x < 0 || y < 0 || x >= v.w || y >= v.h {
                return;
            }
            let i = (y * v.w + x) as usize;
            if dep < v.z[i] as f64 {
                return;
            }
            let o = &mut d[i * 4..i * 4 + 4];
            if o[3] == 0 {
                o.copy_from_slice(&[fast8(c[0]), fast8(c[1]), fast8(c[2]), fast8(a * 255.)]);
                return;
            }
            for q in 0..3 {
                o[q] = fast8(o[q] as f64 + (c[q] - o[q] as f64) * a);
            }
            o[3] = o[3].max(fast8(a * 255.));
        };
        for m in &mut self.mobs {
            let key = [
                round(m.yaw / TURN).rem_euclid(32),
                round(m.look / TURN),
                m.f as i32,
            ];
            if m.pose.as_ref().is_none_or(|p| p.0 != key) {
                let t = self.art.get(m.shape.tex);
                m.pose = Some((key, mobs::sprite(m.shape, &t, key[0], key[1], key[2])));
            }
            let s = &m.pose.as_ref().unwrap().1;
            let up = 16;
            let x = round(m.px - m.py);
            let y = ((m.px + m.py) / 2.).floor() as i32 - up;
            let dep = m.px + m.py + up as f64;
            let (lx, ly) = (m.px / 16. - 0.5, m.py / 16. - 0.5);
            let l = light_at(self.amb, self.dusk, self.warm, lx, ly, 1., &v.lights);
            let cell = ((m.px / 16.).floor() as i32, (m.py / 16.).floor() as i32);
            let roof = [4, 5].iter().any(|k| {
                self.at
                    .get(&(cell.0, cell.1, *k))
                    .is_some_and(|&i| self.blocks[i].is_some())
            });
            let shade = if roof { 0.85 } else { 1. };
            for r in -4..=4 {
                for c in -9..=9 {
                    if (c * c) as f64 / 81. + (r * r) as f64 / 20. <= 1. {
                        dot(x + c, y + r, dep + (2 * r + 2) as f64, [0.; 3], 0.22);
                    }
                }
            }
            for p in s.iter() {
                let c = std::array::from_fn(|q| p.c[q] * l[q] * shade);
                dot(x + p.x, y + p.y, dep + p.dep + 2., c, 1.);
            }
        }
        for p in &self.bits {
            let [px, py, pz] = p.p;
            let edge = (v.n * 16 + 9) as f64;
            if p.from >= v.n && p.from > 0 || (px - 8.).abs() > edge || (py - 8.).abs() > edge {
                continue;
            }
            let (x, y) = (round(px - py), round((px + py) / 2. - pz));
            let dep = px + py + pz + 8.;
            let (t, z) = match p.n {
                Speck::Dust(c, side) => {
                    for (i, j) in (0..side).flat_map(|j| (0..side).map(move |i| (i, j))) {
                        dot(x + i, y + j, dep, c, p.a);
                    }
                    continue;
                }
                Speck::Smoke => (&self.art.smoke[11 - (p.age / p.max * 12.) as usize], 2),
                Speck::Petal(k) => (&self.art.petals[k], 1),
                Speck::Flame | Speck::Drop => {
                    let fire = matches!(p.n, Speck::Flame);
                    let t = if fire {
                        &self.art.flame
                    } else {
                        &self.art.drop
                    };
                    (t, if p.age < p.max * 0.6 { 2 } else { 4 })
                }
            };
            for j in (0..t.h).step_by(z) {
                for i in (0..t.w).step_by(z) {
                    let s = ((j * t.w + i) * 4) as usize;
                    if t.d[s + 3] > 100 {
                        let c = [t.d[s] as f64, t.d[s + 1] as f64, t.d[s + 2] as f64];
                        dot(x + i / z as i32, y + j / z as i32, dep, c, p.a);
                    }
                }
            }
        }
        d
    }
}

#[cfg(test)]
mod tests;
