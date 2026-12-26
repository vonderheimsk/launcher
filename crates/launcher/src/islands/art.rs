//! The only part that knows the textures of the game. Without them, `plain.rs` draws the shapes.
use gpui::{Image, ImageFormat, SvgRenderer};
use launcher_platform::art;
use std::{collections::HashMap, path::Path, sync::Arc};

#[derive(Clone)]
pub(super) struct Tex {
    pub w: i32,
    pub h: i32,
    /// RGBA.
    pub d: Vec<u8>,
}

/// Those of 16 × 16 in `block/`, with the name that the game gives them.
#[rustfmt::skip]
const BLOCKS: &[&str] = &[
    "basalt_side", "blue_ice", "cactus_side", "cactus_top", "cherry_leaves", "cherry_log",
    "cherry_log_top", "cherry_planks", "chiseled_sandstone", "clay", "coal_ore", "cobblestone",
    "copper_ore", "crafting_table_front", "crafting_table_side", "crafting_table_top",
    "cut_sandstone", "dirt", "dirt_path_side", "dirt_path_top", "farmland_moist",
    "furnace_front_on", "furnace_side", "furnace_top", "glass", "glowstone", "grass_block_side",
    "grass_block_side_overlay", "grass_block_snow", "grass_block_top", "gravel", "hay_block_side",
    "hay_block_top", "iron_ore", "jack_o_lantern", "lantern", "magma", "nether_bricks",
    "nether_gold_ore", "nether_quartz_ore", "netherrack", "oak_door_bottom", "oak_door_top",
    "oak_leaves", "oak_log", "oak_log_top", "oak_planks", "packed_ice", "pumpkin_side",
    "pumpkin_top", "sand", "sandstone", "sandstone_top", "snow", "soul_sand", "spruce_door_bottom",
    "spruce_leaves", "spruce_log", "spruce_log_top", "spruce_planks", "stone", "torch",
];

#[rustfmt::skip]
const PLANTS: &[&str] = &[
    "cornflower", "dandelion", "dead_bush", "fern", "lily_of_the_valley", "lily_pad",
    "oxeye_daisy", "pink_petals", "poppy", "red_tulip", "short_grass", "sugar_cane",
    "wheat_stage7",
];

/// Taller, with one step of the movement below the other.
const FLOWS: [(&str, i32, i32); 4] = [
    ("water_still", 16, 512),
    ("lava_still", 16, 320),
    ("lava_flow", 32, 512),
    ("fire_0", 16, 512),
];

/// Name, smallest size and where each version of the game keeps it, the newest first.
type Moved = (&'static str, i32, i32, &'static [&'static str]);

const MOVED: [Moved; 4] = [
    (
        "cow",
        64,
        32,
        &["entity/cow/temperate_cow", "entity/cow/cow"],
    ),
    (
        "pig",
        64,
        32,
        &["entity/pig/temperate_pig", "entity/pig/pig"],
    ),
    ("flame", 8, 8, &["particle/flame"]),
    ("drop", 8, 8, &["particle/lava"]),
];

/// As light as the top of a block. The other sides are darker.
const BLACK: [u8; 4] = [40, 40, 45, 255];

fn clamp(v: f64) -> u8 {
    v.clamp(0., 255.).round_ties_even() as u8
}

impl Tex {
    fn map(&self, f: impl Fn(&mut [u8; 4])) -> Self {
        let mut t = self.clone();
        t.d.as_chunks_mut::<4>().0.iter_mut().for_each(f);
        t
    }

    fn tint(&self, rgb: u32, up: f64) -> Self {
        self.map(|p| {
            for (q, v) in p[..3].iter_mut().enumerate() {
                let k = f64::from((rgb >> (16 - 8 * q)) & 255) * up;
                *v = clamp(f64::from(*v) * k / 255.);
            }
        })
    }

    fn over(&self, top: &Self) -> Self {
        let mut t = self.clone();
        for (a, b) in
            t.d.as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(top.d.as_chunks::<4>().0.iter())
        {
            let k = f64::from(b[3]) / 255.;
            for q in 0..3 {
                a[q] = clamp(f64::from(a[q]) * (1. - k) + f64::from(b[q]) * k);
            }
            a[3] = a[3].max(b[3]);
        }
        t
    }

    /// Fills the holes of leaves with half of their mean color.
    fn leafy(&self) -> Self {
        let (mut sum, mut n) = ([0f64; 3], 0.);
        for p in self.d.as_chunks::<4>().0.iter().filter(|p| p[3] > 0) {
            n += 1.;
            for q in 0..3 {
                sum[q] += f64::from(p[q]);
            }
        }
        self.map(|p| {
            if p[3] == 0 {
                for q in 0..3 {
                    p[q] = clamp(sum[q] / n * 0.5);
                }
                p[3] = 255;
            }
        })
    }

    pub fn part(&self, x: i32, y: i32, w: i32, h: i32) -> Self {
        let mut d = Vec::with_capacity((w * h * 4) as usize);
        for j in y..y + h {
            let a = ((j * self.w + x) * 4) as usize;
            d.extend_from_slice(&self.d[a..a + (w * 4) as usize]);
        }
        Self { w, h, d }
    }

    /// A quarter turn, for logs that lie down.
    fn turned(&self) -> Self {
        let mut t = self.clone();
        for j in 0..self.h {
            for i in 0..self.w {
                let a = ((j * self.w + i) * 4) as usize;
                let b = ((i * self.h + self.h - 1 - j) * 4) as usize;
                t.d[b..b + 4].copy_from_slice(&self.d[a..a + 4]);
            }
        }
        t
    }
}

fn decode(png: Vec<u8>, svg: &SvgRenderer) -> Option<Tex> {
    let image = Image::from_bytes(ImageFormat::Png, png);
    let image = image.to_image_data(svg.clone()).ok()?;
    let size = image.size(0);
    let mut d = image.as_bytes(0)?.to_vec();
    d.as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|p| p.swap(0, 2));
    Some(Tex {
        w: i32::from(size.width),
        h: i32::from(size.height),
        d,
    })
}

fn black(w: i32, h: i32) -> Tex {
    clear(w, h).map(|p| *p = BLACK)
}

fn clear(w: i32, h: i32) -> Tex {
    Tex {
        w,
        h,
        d: vec![0; (w * h * 4) as usize],
    }
}

/// The window of the workshop: a warm light behind glass.
fn pane(planks: &Tex, glass: &Tex) -> Tex {
    let mut pane = planks.clone();
    for (x, y) in (2..14).flat_map(|y| (2..14).map(move |x| (x, y))) {
        let o = ((y * 16 + x) * 4) as usize;
        if (3..13).contains(&x) && (3..13).contains(&y) {
            pane.d[o..o + 4].copy_from_slice(&[0xff, 0xd9, 0x8a, 255]);
        }
        let at = |v: i32| ((f64::from(v - 2) + 0.5) * 16. / 12.) as i32;
        let s = ((at(y) * 16 + at(x)) * 4) as usize;
        let k = f64::from(glass.d[s + 3]) / 255.;
        for q in 0..3 {
            let mixed = f64::from(pane.d[o + q]) * (1. - k) + f64::from(glass.d[s + q]) * k;
            pane.d[o + q] = clamp(mixed);
        }
    }
    pane
}

pub(super) struct Art {
    /// There is no client yet, so only the shapes are used.
    pub dark: bool,
    all: HashMap<&'static str, Arc<Tex>>,
    pub smoke: Vec<Arc<Tex>>,
    pub petals: Vec<Arc<Tex>>,
    pub flame: Arc<Tex>,
    pub drop: Arc<Tex>,
}

impl Art {
    /// `None` when this client lacks a texture under every name known here.
    pub fn from_client(client: &Path, svg: &SvgRenderer) -> Option<Self> {
        let block = |name: &str| format!("block/{name}");
        let mut wanted: Vec<(&'static str, i32, i32, Vec<String>)> = vec![];
        for name in BLOCKS.iter().chain(PLANTS) {
            let mut paths = vec![block(name)];
            if *name == "short_grass" {
                paths.push(block("grass"));
            }
            wanted.push((*name, 16, 16, paths));
        }
        for (name, w, h) in FLOWS {
            wanted.push((name, w, h, vec![block(name)]));
        }
        for (name, w, h, paths) in MOVED {
            let paths = paths.iter().map(ToString::to_string).collect();
            wanted.push((name, w, h, paths));
        }
        let fixed = wanted.len();
        for i in 0..12 {
            for name in ["big_smoke", "cherry"] {
                wanted.push((name, 1, 1, vec![format!("particle/{name}_{i}")]));
            }
        }
        let paths: Vec<_> = wanted.iter().map(|(.., paths)| paths.clone()).collect();
        let files = art::textures(client, &paths)?;
        let mut read = vec![];
        for ((name, w, h, _), png) in wanted.into_iter().zip(files) {
            let tex = decode(png, svg)?;
            let known = tex.w == w && tex.h >= h || w == 1;
            read.push((name, known.then_some(tex)?));
        }
        let (mut smoke, mut petals) = (vec![], vec![]);
        for (name, tex) in read.split_off(fixed) {
            match name {
                "cherry" => petals.push(Arc::new(tex)),
                _ => smoke.push(Arc::new(tex)),
            }
        }
        Some(Self::with(read.into_iter().collect(), smoke, petals))
    }

    pub fn dark() -> Self {
        let mut raw = HashMap::new();
        for name in BLOCKS {
            raw.insert(*name, black(16, 16));
        }
        for name in PLANTS {
            raw.insert(*name, clear(16, 16));
        }
        for (name, w, h) in FLOWS {
            let fire = name == "fire_0";
            raw.insert(name, if fire { clear(w, h) } else { black(w, h) });
        }
        for (name, w, h, _) in MOVED {
            raw.insert(name, clear(w, h));
        }
        let none = Arc::new(clear(1, 1));
        let none: Vec<_> = (0..12).map(|_| none.clone()).collect();
        let mut art = Self::with(raw, none.clone(), none);
        for name in [
            "grass", "cgrass", "gtop", "cgtop", "oakl", "sprucel", "pane",
        ] {
            art.all.insert(name, Arc::new(black(16, 16)));
        }
        for name in ["water", "cwater"] {
            art.all.insert(name, Arc::new(black(16, 512)));
        }
        art.dark = true;
        art
    }

    fn with(
        mut raw: HashMap<&'static str, Tex>,
        smoke: Vec<Arc<Tex>>,
        petals: Vec<Arc<Tex>>,
    ) -> Self {
        let tint = |name: &str, rgb, up| raw[name].tint(rgb, up);
        let side = |rgb| {
            let leaf = raw["grass_block_side_overlay"].tint(rgb, 1.);
            raw["grass_block_side"].over(&leaf)
        };
        let made = [
            ("grass", side(0x91bd59)),
            ("cgrass", side(0xb6db61)),
            ("gtop", tint("grass_block_top", 0x91bd59, 1.)),
            ("cgtop", tint("grass_block_top", 0xb6db61, 1.)),
            ("tuft", tint("short_grass", 0x91bd59, 1.)),
            ("ctuft", tint("short_grass", 0xb6db61, 1.)),
            ("fern", tint("fern", 0x91bd59, 1.)),
            ("oakl", tint("oak_leaves", 0x77ab2f, 1.).leafy()),
            ("cherryl", raw["cherry_leaves"].leafy()),
            ("sprucel", tint("spruce_leaves", 0x619961, 1.).leafy()),
            ("water", tint("water_still", 0x3f76e4, 1.35)),
            ("cwater", tint("water_still", 0x5db7ef, 1.25)),
            ("lily", tint("lily_pad", 0x208030, 1.5)),
            ("oak_lay", raw["oak_log"].turned()),
            ("spruce_lay", raw["spruce_log"].turned()),
            ("pane", pane(&raw["oak_planks"], &raw["glass"])),
        ];
        raw.extend(made);
        let mut all: HashMap<_, _> = raw.into_iter().map(|(n, t)| (n, Arc::new(t))).collect();
        let mut one = |name| all.remove(name).unwrap_or_else(|| Arc::new(clear(1, 1)));
        Self {
            dark: false,
            flame: one("flame"),
            drop: one("drop"),
            all,
            smoke,
            petals,
        }
    }

    pub fn get(&self, name: &str) -> Arc<Tex> {
        self.all[name].clone()
    }
}

/// Top, left and right of a block that does not look the same from every side.
pub(super) fn sides(n: &'static str) -> [&'static str; 3] {
    match n {
        "farmland" => ["farmland_moist", "dirt", "dirt"],
        "pumpkin" => ["pumpkin_top", "pumpkin_side", "pumpkin_side"],
        "jack" => ["pumpkin_top", "jack_o_lantern", "pumpkin_side"],
        "path" => ["dirt_path_top", "dirt_path_side", "dirt_path_side"],
        "oak_lay" => ["oak_log", "oak_log_top", "oak_lay"],
        "spruce_lay" => ["spruce_log", "spruce_log_top", "spruce_lay"],
        "grass" => ["gtop", "grass", "grass"],
        "cgrass" => ["cgtop", "cgrass", "cgrass"],
        "grass_block_snow" => ["snow", "grass_block_snow", "grass_block_snow"],
        "oak_log" => ["oak_log_top", "oak_log", "oak_log"],
        "cherry_log" => ["cherry_log_top", "cherry_log", "cherry_log"],
        "spruce_log" => ["spruce_log_top", "spruce_log", "spruce_log"],
        "crafting" => [
            "crafting_table_top",
            "crafting_table_front",
            "crafting_table_side",
        ],
        "hay" => ["hay_block_top", "hay_block_side", "hay_block_side"],
        "sandstone" => ["sandstone_top", "sandstone", "sandstone"],
        "cut_sandstone" => ["sandstone_top", "cut_sandstone", "cut_sandstone"],
        "cactus" => ["cactus_top", "cactus_side", "cactus_side"],
        "basalt" => ["basalt_side"; 3],
        _ => [n; 3],
    }
}
