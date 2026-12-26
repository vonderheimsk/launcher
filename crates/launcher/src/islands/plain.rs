//! The island before there is a game: smooth blocks in the light of the place. Some are loose, and
//! each one comes home as the download advances.
use super::{
    art::Art,
    picture::Extent,
    world::{Block, Island, Small, rnd},
};
use launcher_core::places::Place;
use std::{num::NonZeroU8, ops::Range, sync::Arc};

type V = [f32; 3];

/// The island while blocks are loose, beside its real size.
const APART: f32 = 0.86;
/// How strongly a block is pulled home, and how soon it stops bouncing.
const STIFF: f32 = 9.;
const DAMP: f32 = 0.45;
/// Seconds of the glow and of the sparks of a block that arrives.
const GLOW: f32 = 0.5;
const DUST: f32 = 0.6;
const SUN: V = [0.27, 0.515, 0.814];
const WARM: V = [1.12, 1., 0.84];
const SKY: V = [0.92, 0.98, 1.12];
/// Of each pixel to a side.
const FINE: i32 = 2;
const PARTS: usize = (FINE * FINE) as usize;

/// The light of a place.
pub(super) fn tint(place: Place) -> [u8; 3] {
    match place {
        Place::Workshop => [255, 194, 75],
        Place::Cherry => [255, 150, 190],
        Place::Lake => [120, 205, 130],
        Place::Nether => [255, 105, 60],
        Place::Desert => [240, 205, 130],
        Place::Igloo => [125, 170, 255],
    }
}

fn linear(place: Place) -> V {
    tint(place).map(|v| (f32::from(v) / 255.).powf(2.2))
}

fn ease(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}

fn each(f: impl Fn(usize) -> f32) -> V {
    [f(0), f(1), f(2)]
}

/// How a block takes the light.
#[derive(Clone, Copy, PartialEq)]
enum Stuff {
    Hard,
    /// Leaves and snow: rounder, and light goes a little through.
    Soft,
    /// Water and ice, with a faint mirror.
    Clear,
    /// Magma.
    Warm,
    /// Lava and lamps, which light what is near.
    Hot,
    Spark,
}

#[derive(Clone, Copy, PartialEq)]
struct Cube {
    lo: V,
    hi: V,
    color: V,
    /// Of the sides, under what covers the top.
    under: Option<V>,
    stuff: Stuff,
    /// It just arrived, from 1 to 0.
    glow: f32,
    /// On its way, so its shadow moves too.
    flies: bool,
}

impl Cube {
    fn around(center: V, side: f32, color: V) -> Self {
        Self {
            lo: center.map(|v| v - side / 2.),
            hi: center.map(|v| v + side / 2.),
            color,
            under: None,
            stuff: Stuff::Hard,
            glow: 0.,
            flies: false,
        }
    }
}

struct Loose {
    from: Cube,
    home: Cube,
    /// The part of the download that brings it home.
    at: f32,
}

/// From 0, loose, to 1, at home. It goes a little too far and comes back.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Spring {
    x: f32,
    v: f32,
}

impl Spring {
    fn pull(&mut self, to: f32, seconds: f32) {
        const TIMES: usize = 8;
        let dt = seconds / TIMES as f32;
        for _ in 0..TIMES {
            self.v += ((to - self.x) * STIFF * STIFF - self.v * STIFF * 2. * DAMP) * dt;
            self.x += self.v * dt;
        }
        if (self.x - to).abs() < 0.004 && self.v.abs() < 0.05 {
            *self = Self { x: to, v: 0. };
        }
    }
}

/// A spark that jumps from a block when it arrives.
#[derive(Clone, Copy)]
struct Dust {
    at: V,
    way: V,
    color: V,
    /// Seconds left.
    left: f32,
}

/// What moves in the assembly.
#[derive(Clone)]
pub(super) struct Motion {
    /// The loose blocks in order, and last the size of the island.
    springs: Vec<Spring>,
    glow: Vec<f32>,
    dust: Vec<Dust>,
    /// How much the loose blocks float, from 0 to 1.
    sway: f32,
    time: f32,
}

impl Motion {
    /// Moves for some seconds towards `goal`, a number of springs. The loose blocks float while
    /// files arrive, which is `live`. `false` when everything already rests.
    pub fn step(&mut self, plain: &Plain, goal: usize, live: bool, seconds: f32) -> bool {
        if self.rests(goal, live) {
            return false;
        }
        self.time += seconds;
        let sway = f32::from(u8::from(live));
        self.sway += (sway - self.sway) * (seconds * 4.).min(1.);
        if (self.sway - sway).abs() < 0.01 {
            self.sway = sway;
        }
        self.glow
            .iter_mut()
            .for_each(|v| *v = (*v - seconds / GLOW).max(0.));
        for one in &mut self.dust {
            one.left -= seconds;
            one.way[2] -= 7. * seconds;
            one.at = each(|i| one.at[i] + one.way[i] * seconds);
        }
        self.dust.retain(|one| one.left > 0.);
        let last = self.springs.len() - 1;
        let near = self.springs[..last].iter().all(|s| (s.x - 1.).abs() < 0.1);
        for (i, spring) in self.springs.iter_mut().enumerate() {
            let to = i < goal && (i < last || near);
            let before = spring.x;
            spring.pull(f32::from(u8::from(to)), seconds);
            // Only the first arrival is this fast.
            if i < last && before < 1. && spring.x >= 1. && spring.v > 1. {
                self.glow[i] = 1.;
                self.dust.extend(plain.dust(i));
            }
        }
        true
    }

    /// A block is on its way, which needs more pictures than floating.
    pub fn flies(&self) -> bool {
        !self.dust.is_empty() || self.springs.iter().any(|spring| spring.v != 0.)
    }

    pub fn rests(&self, goal: usize, live: bool) -> bool {
        let to = |i| f32::from(u8::from(i < goal));
        let mut springs = self.springs.iter().enumerate();
        let home = springs.all(|(i, spring)| *spring == Spring { x: to(i), v: 0. });
        let calm = self.dust.is_empty() && self.glow.iter().all(|v| *v == 0.);
        home && calm && !live && self.sway == 0.
    }
}

/// A picture and what it takes to change only a part of it.
pub(super) struct Drawn {
    /// RGBA.
    pub rgba: Vec<u8>,
    cubes: Vec<Cube>,
    zoom: f32,
    seen: Vec<Seen>,
}

pub(super) struct Plain {
    solid: Vec<Cube>,
    /// In the order in which they come home.
    loose: Vec<Loose>,
    tint: V,
    size: (i32, i32),
    /// Where the point zero is, in texels.
    pub zero: V2,
    off: bool,
    apart: f32,
}

type V2 = [f32; 2];

impl Plain {
    pub fn new(place: Place, off: bool, extent: Extent) -> Self {
        let island = Island::new(place, Arc::new(Art::dark()), 0);
        let (w, h) = extent.picture();
        let (n, low) = (extent.blocks(), extent.low());
        let (list, oy) = island.within(h, n, low);
        let tint = linear(place);
        let top = list.iter().map(|q| q.z).max().unwrap_or(1).max(1) as f32;
        let (mut solid, mut loose) = (vec![], vec![]);
        for q in list {
            let Some(home) = shape(q, tint) else {
                continue;
            };
            let [i, j, k] = [q.x, q.y, q.z];
            let one = rnd(i * 7 + k * 31, j * 13 - k * 5) as f32;
            let two = rnd(j * 5 + k, i * 11 + k * 3) as f32;
            let edge = i.abs().max(j.abs()) == n;
            let chance = match k {
                _ if home.stuff == Stuff::Hot || q.small.is_some() || q.inset => 0.,
                ..0 if edge => 0.5,
                ..0 => 0.,
                0 if edge => 0.16,
                0 => 0.05,
                _ => 0.06 + 0.34 * (k as f32 / top).powf(1.5),
            };
            if one >= chance {
                solid.push(home);
                continue;
            }
            let (side, up, out) = match k {
                ..0 => (0.3 + 0.45 * two, -0.3 - 1.1 * two, 0.),
                0 => (0.34 + 0.4 * two, 1.1 + 1.4 * two, 0.),
                _ => (0.34 + 0.4 * two, 0.5 + 1.2 * two, 0.5 * two),
            };
            let far = |v: i32| v as f32 + 0.5 + v.signum() as f32 * out;
            let center = [far(i), far(j), k as f32 + 0.5 + up];
            loose.push(Loose {
                from: Cube::around(center, side, home.color),
                home,
                // From the bottom to the top, but not in rows.
                at: k as f32 + 2.5 * rnd(i * 3 - k, j * 17 + k) as f32,
            });
        }
        loose.sort_by(|a, b| a.at.total_cmp(&b.at));
        let count = loose.len() as f32;
        for (i, one) in loose.iter_mut().enumerate() {
            one.at = (i as f32 + 1.) / (count + 1.);
        }
        Self {
            solid,
            loose,
            tint,
            size: (w, h),
            zero: [w as f32 / 2., oy as f32],
            off,
            apart: APART,
        }
    }

    /// A block of eight parts for the small places. One is loose until the game arrives.
    pub fn block(place: Place, off: bool, whole: bool, side: i32) -> Vec<u8> {
        let tint = linear(place);
        let mut solid = vec![];
        for i in 0..8 {
            let at = [i & 1, i >> 1 & 1, i >> 2].map(|v| v as f32);
            let color = ramp(tint, 0.42 + 0.22 * at[2]);
            let center = at.map(|v| v + 0.5);
            solid.push(match (i, whole) {
                (4, false) => Cube::around([0.35, 0.35, 2.15], 0.8, color),
                _ => Cube::around(center, 1., color),
            });
        }
        let u = side as f32;
        let plain = Self {
            solid,
            loose: vec![],
            tint,
            size: (side, side),
            // The loose part makes it taller.
            zero: [u / 2., u / 2. + if whole { 0. } else { 4.8 }],
            off,
            apart: u / if whole { 64. } else { 75. },
        };
        plain.draw(&plain.start(0), 1, None).rgba
    }

    /// The springs already pulled home when `built` thousandths are done.
    pub fn goal(&self, built: u16) -> usize {
        let part = f32::from(built) / 1000.;
        let home = self.loose.iter().filter(|one| one.at <= part).count();
        home + usize::from(built >= 1000)
    }

    pub fn start(&self, goal: usize) -> Motion {
        let count = self.loose.len();
        let x = |i| f32::from(u8::from(i < goal));
        Motion {
            springs: (0..=count).map(|i| Spring { x: x(i), v: 0. }).collect(),
            glow: vec![0.; count],
            dust: vec![],
            sway: 0.,
            time: 0.,
        }
    }

    fn dust(&self, i: usize) -> impl Iterator<Item = Dust> + use<> {
        let Loose { from, home, .. } = self.loose[i];
        // It jumps from the side by which the block came.
        let above = from.hi[2] > home.hi[2];
        let color = self.tint.map(|v| v * 0.5 + 0.5);
        (0..6).map(move |n| {
            let r = |salt: i32| rnd(i as i32 * 37 + n, salt) as f32;
            let side = |axis: usize, r: f32| home.lo[axis] + (home.hi[axis] - home.lo[axis]) * r;
            Dust {
                at: [
                    side(0, r(1)),
                    side(1, r(2)),
                    if above { home.hi[2] } else { home.lo[2] },
                ],
                way: [
                    (r(1) - 0.4) * 3.,
                    (r(2) - 0.4) * 3.,
                    if above { 1.5 + 1.8 * r(3) } else { 0.4 * r(3) },
                ],
                color,
                left: DUST * (0.6 + 0.4 * r(4)),
            }
        })
    }

    /// Where a loose block is now.
    fn placed(&self, i: usize, motion: &Motion) -> Cube {
        let one = &self.loose[i];
        let spring = motion.springs[i];
        let center = |cube: &Cube| each(|i| (cube.lo[i] + cube.hi[i]) / 2.);
        let (from, home) = (center(&one.from), center(&one.home));
        let r = |salt| rnd(i as i32 * 13, salt) as f32;
        let turn = motion.time * (1.7 + 0.9 * r(1)) + 6.3 * r(2);
        let loose = (1. - spring.x).clamp(0., 1.);
        let float = [
            0.05 * (turn * 0.7).cos(),
            0.05 * (turn * 0.6).sin(),
            0.17 * turn.sin(),
        ];
        // By half a pixel, so most of them stay the same from one picture to the next.
        let float = float.map(|v| (v * loose * motion.sway * 32.).round() / 32.);
        // Its size does not bounce, so it never leaves its place.
        let big = ease((spring.x * 1.15).clamp(0., 1.));
        let at = each(|i| from[i] + (home[i] - from[i]) * spring.x + float[i]);
        let half = each(|i| {
            let (from, home) = (
                one.from.hi[i] - one.from.lo[i],
                one.home.hi[i] - one.home.lo[i],
            );
            (from + (home - from) * big) / 2.
        });
        Cube {
            lo: each(|i| at[i] - half[i]),
            hi: each(|i| at[i] + half[i]),
            glow: motion.glow[i],
            flies: spring.v != 0.,
            ..one.home
        }
    }

    /// `k` pixels for each texel. After the picture before, only what changed is drawn.
    pub fn draw(&self, motion: &Motion, k: i32, before: Option<Drawn>) -> Drawn {
        let loose = (0..self.loose.len()).map(|i| match motion.springs[i] {
            Spring { x: 1., v: 0. } if motion.glow[i] == 0. => self.loose[i].home,
            _ => self.placed(i, motion),
        });
        let dust = motion.dust.iter().map(|one| Cube {
            stuff: Stuff::Spark,
            ..Cube::around(one.at, 0.05 + 0.22 * one.left, one.color)
        });
        let cubes = self
            .solid
            .iter()
            .copied()
            .chain(loose)
            .chain(dust)
            .collect();
        let size = motion.springs.last().map_or(0., |spring| spring.x);
        let zoom = self.apart + (1. - self.apart) * size;
        Picture::new(self, cubes, zoom, k).draw(before)
    }
}

/// From the darkest to the palest color of a place.
fn ramp(tint: V, tone: f32) -> V {
    tint.map(|v| {
        let (deep, pure, pale) = (v * 0.16 + 0.008, v * 0.72 + 0.05, v * 0.3 + 0.7);
        match tone < 0.5 {
            true => deep + (pure - deep) * tone * 2.,
            false => pure + (pale - pure) * (tone - 0.5) * 2.,
        }
    })
}

const EARTH: f32 = 0.27;

/// The part of the ramp of each block, and how it takes the light.
fn look(n: &str) -> (f32, Stuff) {
    let hard = match n {
        "oakl" => return (0.7, Stuff::Soft),
        "cherryl" => return (0.7, Stuff::Soft),
        "sprucel" => return (0.4, Stuff::Soft),
        "grass_block_snow" => return (0.76, Stuff::Soft),
        "snow" => return (0.84, Stuff::Soft),
        "water" | "cwater" => return (0.5, Stuff::Clear),
        "blue_ice" => return (0.55, Stuff::Clear),
        "packed_ice" => return (0.62, Stuff::Clear),
        "magma" => return (0.6, Stuff::Warm),
        "lava_still" | "lava_flow" | "glowstone" => return (0.5, Stuff::Hot),
        "grass" | "cgrass" => 0.6,
        "dirt" => EARTH,
        "farmland" => 0.22,
        "path" => 0.5,
        "oak_log" | "oak_lay" | "spruce_log" | "spruce_lay" | "cherry_log" => 0.15,
        "oak_planks" => 0.56,
        "spruce_planks" => 0.32,
        "cherry_planks" | "hay" => 0.7,
        "crafting" => 0.42,
        "furnace_side" => 0.3,
        "cobblestone" => 0.34,
        "clay" => 0.46,
        "sand" => 0.72,
        "sandstone" => 0.55,
        "cut_sandstone" => 0.84,
        "cactus" => 0.3,
        "netherrack" | "nether_quartz_ore" | "nether_gold_ore" => 0.31,
        "nether_bricks" => 0.12,
        "basalt" | "soul_sand" => 0.2,
        _ => 0.4,
    };
    (hard, Stuff::Hard)
}

fn shape(q: &Block, tint: V) -> Option<Cube> {
    if q.plant {
        return None;
    }
    let at = [q.x, q.y, q.z].map(|v| v as f32);
    let (tone, stuff) = match q.small {
        Some(Small::Lantern(_) | Small::Torch) => (0.5, Stuff::Hot),
        Some(Small::Post(_)) => (0.15, Stuff::Hard),
        Some(Small::Flat(..)) => (0.7, Stuff::Soft),
        None => look(q.n),
    };
    let color = match stuff {
        Stuff::Hot => tint.map(|v| (v * 1.05 + 0.11).min(1.)),
        _ => ramp(tint, tone),
    };
    let covered = ["grass", "cgrass", "grass_block_snow"].contains(&q.n);
    let under = covered.then(|| ramp(tint, EARTH));
    let (inset, high) = match q.small {
        Some(Small::Lantern(_) | Small::Torch) => (0.34, 0.6),
        Some(Small::Post(_)) => (0.36, 1.),
        Some(Small::Flat(..)) => (0.1, 0.07),
        None if q.liquid => (0., 0.86),
        None => (
            if q.inset { 0.07 } else { 0. },
            q.high.unwrap_or(16) as f32 / 16.,
        ),
    };
    let lo = [at[0] + inset, at[1] + inset, at[2]];
    let hi = [at[0] + 1. - inset, at[1] + 1. - inset, at[2] + high];
    Some(Cube {
        lo,
        hi,
        color,
        under,
        stuff,
        glow: 0.,
        flies: false,
    })
}

/// What a ray looks for, which decides what it goes through.
#[derive(Clone, Copy, PartialEq)]
enum Ray {
    Eye,
    Sky,
    Sun,
}

/// Every pixel keeps some of these, so they are small.
#[derive(Clone, Copy)]
struct Hit {
    at: V,
    cube: u16,
    /// From 1.
    axis: NonZeroU8,
}

impl Hit {
    fn axis(&self) -> usize {
        usize::from(self.axis.get()) - 1
    }
}

/// A side of the picture, so that light spreads only over it: its axis and position.
type Side = (u8, i16);

#[derive(Clone, Copy, Default)]
struct Light {
    side: Side,
    sun: f32,
    sky: V,
    count: f32,
}

impl Light {
    fn add(&mut self, other: &Self) {
        self.side = other.side;
        self.sun += other.sun;
        self.sky = each(|i| self.sky[i] + other.sky[i]);
        self.count += other.count;
    }
}

/// What the parts of a pixel see, and the light on the sides among them.
#[derive(Clone, Default)]
struct Seen {
    hits: [Option<Hit>; PARTS],
    lights: [Light; 3],
}

struct Picture<'a> {
    plain: &'a Plain,
    cubes: Vec<Cube>,
    zoom: f32,
    k: i32,
    /// The cubes that touch each unit of space.
    cells: Vec<Vec<u16>>,
    first: [i32; 3],
    count: [i32; 3],
}

impl<'a> Picture<'a> {
    fn new(plain: &'a Plain, cubes: Vec<Cube>, zoom: f32, k: i32) -> Self {
        let (mut first, mut end) = ([i32::MAX; 3], [i32::MIN; 3]);
        for cube in &cubes {
            for i in 0..3 {
                first[i] = first[i].min(cube.lo[i].floor() as i32);
                end[i] = end[i].max(cube.hi[i].ceil() as i32);
            }
        }
        let count = [0, 1, 2].map(|i| (end[i] - first[i]).max(1));
        let mut new = Self {
            plain,
            zoom,
            k,
            cells: vec![vec![]; count.iter().product::<i32>() as usize],
            first,
            count,
            cubes: vec![],
        };
        for (n, cube) in cubes.iter().enumerate() {
            let from = cube.lo.map(|v| (v + 1e-4).floor() as i32);
            let to = cube.hi.map(|v| (v - 1e-4).floor() as i32);
            for x in from[0]..=to[0] {
                for y in from[1]..=to[1] {
                    for z in from[2]..=to[2] {
                        if let Some(at) = new.cell([x, y, z]) {
                            new.cells[at].push(n as u16);
                        }
                    }
                }
            }
        }
        new.cubes = cubes;
        new
    }

    fn cell(&self, c: [i32; 3]) -> Option<usize> {
        let [x, y, z] = [0, 1, 2].map(|i| c[i] - self.first[i]);
        let [w, d, h] = self.count;
        let inside = (0..w).contains(&x) && (0..d).contains(&y) && (0..h).contains(&z);
        inside.then_some(((x * d + y) * h + z) as usize)
    }

    fn filled(&self, p: V) -> bool {
        let cell = self.cell(p.map(|v| v.floor() as i32));
        cell.is_some_and(|cell| {
            self.cells[cell].iter().any(|n| {
                let cube = &self.cubes[*n as usize];
                (0..3).all(|i| p[i] >= cube.lo[i] && p[i] <= cube.hi[i])
            })
        })
    }

    /// The first cube on the way, unit by unit of space.
    fn cast(&self, from: V, way: V, far: f32, ray: Ray) -> Option<(Hit, f32)> {
        let back = way.map(|v| 1. / v);
        // Straight to where the blocks are.
        let (mut near, mut end) = (0f32, far);
        for i in 0..3 {
            let a = (self.first[i] as f32 - from[i]) * back[i];
            let b = ((self.first[i] + self.count[i]) as f32 - from[i]) * back[i];
            near = near.max(a.min(b));
            end = end.min(a.max(b));
        }
        if near >= end {
            return None;
        }
        let start = near + 1e-4;
        let mut cell = [0, 1, 2].map(|i| (from[i] + way[i] * start).floor() as i32);
        let step = way.map(|v| if v > 0. { 1 } else { -1 });
        let mut next = each(|i| {
            let edge = cell[i] + i32::from(step[i] > 0);
            (edge as f32 - from[i]) * back[i]
        });
        let mut t = near;
        while t < end {
            let mut best: Option<(u16, usize, f32)> = None;
            for n in &self.cells[self.cell(cell)?] {
                let cube = &self.cubes[*n as usize];
                let light = matches!(cube.stuff, Stuff::Hot | Stuff::Spark);
                if ray == Ray::Sun && light || ray == Ray::Sky && cube.stuff == Stuff::Spark {
                    continue;
                }
                let (mut a, mut b, mut axis) = (f32::MIN, f32::MAX, 0);
                for i in 0..3 {
                    let p = (cube.lo[i] - from[i]) * back[i];
                    let q = (cube.hi[i] - from[i]) * back[i];
                    let (p, q) = (p.min(q), p.max(q));
                    if p > a {
                        (a, axis) = (p, i);
                    }
                    b = b.min(q);
                }
                if a < b && a > 1e-5 && a < best.map_or(end, |best| best.2) {
                    best = Some((*n, axis, a));
                }
            }
            if let Some((cube, axis, t)) = best {
                let at = each(|i| from[i] + way[i] * t);
                let axis = NonZeroU8::MIN.saturating_add(axis as u8);
                return Some((Hit { cube, axis, at }, t));
            }
            let i = match next {
                [a, b, c] if a < b && a < c => 0,
                [_, b, c] if b < c => 1,
                _ => 2,
            };
            t = next[i];
            next[i] += back[i].abs();
            cell[i] += step[i];
        }
        None
    }

    /// From the pixel to the island. The eye looks along the diagonal.
    fn eye(&self, x: i32, y: i32, part: i32) -> Option<Hit> {
        let fine = |v: i32| (v as f32 + 0.5) / FINE as f32;
        let (w, h) = self.plain.size;
        let x = (x as f32 + fine(part % FINE)) / self.k as f32 - w as f32 / 2.;
        let y = (y as f32 + fine(part / FINE)) / self.k as f32 - h as f32 / 2.;
        let x = x / self.zoom + w as f32 / 2. - self.plain.zero[0];
        let y = y / self.zoom + h as f32 / 2. - self.plain.zero[1];
        let top = (self.first[2] + self.count[2]) as f32 + 0.01;
        let (sum, apart) = ((y + top * 16.) / 8., x / 16.);
        let from = [(sum + apart) / 2., (sum - apart) / 2., top];
        let hit = self.cast(from, [-1., -1.00001, -1.00002], 99., Ray::Eye);
        hit.map(|(hit, _)| hit)
    }

    fn side(&self, hit: &Hit) -> Side {
        let cube = &self.cubes[hit.cube as usize];
        (hit.axis.get(), (cube.hi[hit.axis()] * 256.) as i16)
    }

    /// The sun and the sky that reach a point, with few samples. Its neighbors have others.
    fn light(&self, hit: &Hit, seed: i32) -> Light {
        let mut salt = 0;
        let mut random = || {
            salt += 1;
            rnd(seed, salt) as f32
        };
        let n = hit.axis();
        let (a, b) = ((n + 1) % 3, (n + 2) % 3);
        let mut from = hit.at;
        from[n] += 2e-3;
        let sun = SUN.map(|v| v + (random() - 0.5) * 0.1);
        let sun = self.cast(from, sun, 30., Ray::Sun).is_none();
        let mut sky = [0.; 3];
        // The few pixels of what moves would flicker with less.
        let moves = hit.cube as usize >= self.plain.solid.len();
        let rays = if moves { 6 } else { 3 };
        for _ in 0..rays {
            let (far, turn) = (random(), random() * std::f32::consts::TAU);
            let wide = far.sqrt();
            let mut way = [0.; 3];
            way[n] = (1. - far).sqrt() + 1e-3;
            way[a] = wide * turn.cos() + 1e-5;
            way[b] = wide * turn.sin() + 1e-5;
            let light = match self.cast(from, way, 7., Ray::Sky) {
                None => SKY.map(|v| v * (0.55 + 0.45 * way[2].max(0.))),
                Some((hit, t)) => {
                    let cube = &self.cubes[hit.cube as usize];
                    let shine = match cube.stuff {
                        Stuff::Hot => 5.2 / (1. + 0.35 * t),
                        _ => 0.34 * (t / 3. + 0.3).min(1.),
                    };
                    cube.color.map(|v| v * shine)
                }
            };
            sky = each(|i| sky[i] + light[i] / rays as f32);
        }
        Light {
            side: self.side(hit),
            sun: f32::from(u8::from(sun)),
            sky,
            count: 1.,
        }
    }

    /// Where a point faces, rounder near the edges that meet the air, and how dark it is in the
    /// gap between two blocks.
    fn facing(&self, hit: &Hit) -> (V, f32) {
        let cube = &self.cubes[hit.cube as usize];
        let soft = cube.stuff == Stuff::Soft;
        let wide = if soft { 0.13 } else { 0.075 };
        let (mut to, mut gap) = ([0.; 3], 1.);
        to[hit.axis()] = 1.;
        for i in (0..3).filter(|i| *i != hit.axis()) {
            let sides = [(hit.at[i] - cube.lo[i], -1.), (cube.hi[i] - hit.at[i], 1.)];
            for (far, way) in sides.into_iter().filter(|(far, _)| *far < wide) {
                let mut near = hit.at;
                near[i] += way * (far + 0.04);
                near[hit.axis()] -= 0.04;
                if !self.filled(near) {
                    to[i] += way * 0.95 * (1. - far.max(0.) / wide).powf(0.7);
                } else if far < 0.035 && cube.stuff != Stuff::Clear {
                    gap = if soft { 0.9 } else { 0.78 };
                }
            }
        }
        let long = to.iter().map(|v| v * v).sum::<f32>().sqrt();
        (to.map(|v| v / long), gap)
    }

    /// What water and ice show of the blocks over them.
    fn mirror(&self, hit: &Hit) -> V {
        let mut way = [-1., -1.00001, -1.00002];
        way[hit.axis()] = 1.;
        let mut from = hit.at;
        from[hit.axis()] += 2e-3;
        match self.cast(from, way, 12., Ray::Sky) {
            Some((hit, _)) => {
                let light = [0.55, 0.75, 0.95][hit.axis()];
                self.cubes[hit.cube as usize].color.map(|v| v * light)
            }
            None => each(|i| SKY[i] * 0.4 + self.plain.tint[i] * 0.35),
        }
    }

    fn color(&self, hit: &Hit, light: &Light) -> V {
        let cube = &self.cubes[hit.cube as usize];
        let (to, gap) = self.facing(hit);
        let flash = cube.glow * cube.glow * 0.7;
        if matches!(cube.stuff, Stuff::Hot | Stuff::Spark) {
            return cube.color.map(|v| v * (1.02 + 0.1 * to[2].max(0.)));
        }
        let high = (hit.at[2] - cube.lo[2]) / (cube.hi[2] - cube.lo[2]);
        let color = match cube.under {
            Some(under) if hit.axis() < 2 && high < 0.72 => under,
            _ => cube.color,
        };
        let turn: f32 = (0..3).map(|i| to[i] * SUN[i]).sum();
        let (sun, sky) = match cube.stuff {
            Stuff::Soft => (
                (0.18 + 0.82 * light.sun) * (turn + 0.45).max(0.) / 1.45,
                0.72,
            ),
            _ => (light.sun * turn.max(0.), 0.6),
        };
        let mut out = each(|i| color[i] * gap * (WARM[i] * sun * 1.3 + light.sky[i] * sky));
        match cube.stuff {
            Stuff::Warm => out = each(|i| out[i] + color[i] * 0.45),
            Stuff::Clear => {
                let mirror = self.mirror(hit);
                let part = if hit.axis() == 2 { 0.26 } else { 0.1 };
                out = each(|i| out[i] * (1. - part) + mirror[i] * part);
            }
            _ => {}
        }
        each(|i| out[i] * 0.84 + (self.plain.tint[i] * 0.4 + 0.45) * flash)
    }

    /// What a pixel sees, and the light that reaches it. What stays in place may keep the light
    /// that it had.
    fn look(&self, w: i32, i: i32, had: Option<&Seen>) -> Seen {
        let mut seen = Seen::default();
        for part in 0..PARTS as i32 {
            let hit = self.eye(i % w, i / w, part);
            // Half of them are enough, since the neighbors share theirs.
            if let Some(hit) = hit.as_ref().filter(|hit| {
                let new = !seen.lights.iter().any(|l| l.side == self.side(hit));
                new || part == 3
            }) {
                let side = self.side(hit);
                let stays = (hit.cube as usize) < self.plain.solid.len();
                let known = had.filter(|_| stays).map(|had| &had.lights);
                let known = known.and_then(|had| had.iter().find(|l| l.side == side));
                let new = match known {
                    Some(light) if seen.lights.iter().any(|l| l.side == side) => {
                        debug_assert!(light.count > 0.);
                        seen.hits[part as usize] = Some(*hit);
                        continue;
                    }
                    Some(light) => *light,
                    None => self.light(hit, i * PARTS as i32 + part),
                };
                let mut lights = seen.lights.iter_mut();
                if let Some(sum) = lights.find(|l| l.count == 0. || l.side == new.side) {
                    sum.add(&new);
                }
            }
            seen.hits[part as usize] = hit;
        }
        seen
    }

    /// The color of a pixel, with the light that its neighbors on the same side of a block saw.
    fn mix(&self, seen: &[Seen], (w, h): (i32, i32), i: i32) -> [u8; 4] {
        let gather = |side: Side| {
            let mut sum = Light::default();
            let (x, y) = (i % w, i / w);
            for y in (y - 2).max(0)..(y + 3).min(h) {
                for x in (x - 2).max(0)..(x + 3).min(w) {
                    let near = seen[(y * w + x) as usize].lights.iter();
                    let near = near.take_while(|l| l.count > 0.);
                    near.filter(|l| l.side == side).for_each(|l| sum.add(l));
                }
            }
            let count = sum.count.max(1.);
            sum.sun /= count;
            sum.sky = sum.sky.map(|v| v / count);
            sum
        };
        let (mut sum, mut count) = ([0.; 3], 0.);
        let mut known: Option<(Side, Light)> = None;
        for hit in seen[i as usize].hits.iter().flatten() {
            let side = self.side(hit);
            let light = match known {
                Some((of, light)) if of == side => light,
                _ => gather(side),
            };
            known = Some((side, light));
            let color = self.color(hit, &light);
            sum = each(|i| sum[i] + color[i]);
            count += 1.;
        }
        if count == 0. {
            return [0; 4];
        }
        let mut color = sum.map(|v| {
            let v = v / count;
            let soft = match v < 0.7 {
                true => v,
                false => 1. - 0.3 * ((0.7 - v) / 0.3).exp(),
            };
            soft.powf(1. / 2.2) * 255.
        });
        if self.plain.off {
            color = [(color[0] * 0.2126 + color[1] * 0.7152 + color[2] * 0.0722) * 0.62; 3];
        }
        let [r, g, b] = color.map(|v| (v + 0.5) as u8);
        [r, g, b, (count / PARTS as f32 * 255.) as u8]
    }

    /// The pixels that a cube covers, from the first to after the last on each axis.
    fn covers(&self, cube: &Cube) -> [Range<i32>; 2] {
        let (lo, hi) = (cube.lo, cube.hi);
        let (w, h) = self.plain.size;
        let place = |v: f32, zero: f32, side: i32| {
            let half = side as f32 / 2.;
            ((v + zero - half) * self.zoom + half) * self.k as f32
        };
        let x = |v: f32| place(v * 16., self.plain.zero[0], w);
        let y = |v: f32| place(v, self.plain.zero[1], h);
        let top = y((lo[0] + lo[1]) * 8. - hi[2] * 16.);
        let bottom = y((hi[0] + hi[1]) * 8. - lo[2] * 16.);
        let part = |a: f32, b: f32| a.floor() as i32 - 1..b.ceil() as i32 + 1;
        [part(x(lo[0] - hi[1]), x(hi[0] - lo[1])), part(top, bottom)]
    }

    /// What may look different from the picture before: what is seen, with `true` for a new
    /// light too, and then every color.
    fn changed(&self, before: &Drawn, (w, h): (i32, i32)) -> (Vec<(i32, bool)>, Vec<i32>) {
        let mut marks = [(); 3].map(|()| vec![false; (w * h) as usize]);
        let mut mark = |cube: &Cube, fresh: bool| {
            let [x, y] = self.covers(cube);
            // Light spreads two pixels.
            let skip = usize::from(!fresh);
            for (marks, wide) in marks.iter_mut().zip([0, 0, 2]).skip(skip) {
                let x = (x.start - wide).max(0)..(x.end + wide).min(w);
                for y in (y.start - wide).max(0)..(y.end + wide).min(h) {
                    if !x.is_empty() {
                        marks[(y * w + x.start) as usize..(y * w + x.end) as usize].fill(true);
                    }
                }
            }
        };
        let stay = self.plain.solid.len() + self.plain.loose.len();
        for n in self.plain.solid.len()..self.cubes.len().max(before.cubes.len()) {
            let pair = [before.cubes.get(n), self.cubes.get(n)];
            if n < stay && pair[0] == pair[1] {
                continue;
            }
            for cube in pair.into_iter().flatten() {
                mark(cube, false);
                if cube.flies {
                    // Its shadow, and the light it takes from what is near.
                    let near = Cube {
                        lo: cube.lo.map(|v| v - 0.8),
                        hi: cube.hi.map(|v| v + 0.8),
                        ..*cube
                    };
                    let far = |v: V| each(|i| v[i] - SUN[i] * 4.);
                    let far = Cube {
                        lo: far(near.lo),
                        hi: far(near.hi),
                        ..near
                    };
                    // And its image on the water.
                    let (mut image, water) = (*cube, 2. * 0.86);
                    (image.lo[2], image.hi[2]) = (water - cube.hi[2], water - cube.lo[2]);
                    mark(&near, true);
                    mark(&far, true);
                    mark(&image, false);
                }
            }
        }
        let [fresh, seen, color] = marks;
        let on = |marks: Vec<bool>| marks.into_iter().zip(0..).filter(|(on, _)| *on);
        let seen = on(seen).map(|(_, i)| (i, fresh[i as usize])).collect();
        (seen, on(color).map(|(_, i)| i).collect())
    }

    fn draw(self, before: Option<Drawn>) -> Drawn {
        let size = (self.plain.size.0 * self.k, self.plain.size.1 * self.k);
        let count = (size.0 * size.1) as usize;
        let same = |b: &Drawn| b.zoom == self.zoom && b.seen.len() == count;
        let (seen, rgba) = match before.filter(same) {
            Some(mut before) => {
                let (look, mix) = self.changed(&before, size);
                let new = shared(look.len(), |n| {
                    let (i, fresh) = look[n];
                    let had = (!fresh).then_some(&before.seen[i as usize]);
                    self.look(size.0, i, had)
                });
                for ((i, _), new) in look.iter().zip(new) {
                    before.seen[*i as usize] = new;
                }
                let new = shared(mix.len(), |i| self.mix(&before.seen, size, mix[i]));
                for (i, new) in mix.iter().zip(new) {
                    before.rgba[*i as usize * 4..][..4].copy_from_slice(&new);
                }
                (before.seen, before.rgba)
            }
            None => {
                let seen = shared(count, |i| self.look(size.0, i as i32, None));
                let rgba = shared(count, |i| self.mix(&seen, size, i as i32));
                (seen, rgba.into_flattened())
            }
        };
        Drawn {
            rgba,
            seen,
            zoom: self.zoom,
            cubes: self.cubes,
        }
    }
}

/// Splits many pixels between a few threads. Each one fills its part of the same memory.
fn shared<T: Clone + Default + Send>(count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2);
    let threads = threads.min(count / 4000).clamp(1, 4);
    let mut all = vec![T::default(); count];
    let (part, work) = (count.div_ceil(threads).max(1), &work);
    std::thread::scope(|scope| {
        let mut parts = all.chunks_mut(part).enumerate();
        let first = parts.next();
        let fill = move |(n, to): (usize, &mut [T])| {
            for (i, to) in to.iter_mut().enumerate() {
                *to = work(n * part + i);
            }
        };
        parts.for_each(|part| drop(scope.spawn(move || fill(part))));
        first.into_iter().for_each(fill);
    });
    all
}

#[cfg(test)]
mod tests;
