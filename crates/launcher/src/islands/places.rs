//! What each place is made of, and what moves on it.
use super::{
    mobs::{COW, PIG},
    world::{Bit, Block, Island, Layers, Small, Speck, away, block, hill, low, plant, rnd, small},
};
use launcher_core::places::Place;

const BIG_OAK: Layers = &[(2, 2, true), (3, 2, true), (4, 1, false), (5, 1, true)];
const SMALL_OAK: Layers = &[(2, 1, false), (3, 1, false), (4, 0, false), (4, 1, true)];
const CHERRY: Layers = &[(2, 2, true), (3, 2, true), (4, 1, true)];
const FIR: Layers = &[
    (1, 2, true),
    (2, 1, false),
    (3, 1, false),
    (4, 1, true),
    (5, 0, false),
];
const THIN_FIR: Layers = &[(1, 1, false), (2, 1, true), (3, 0, false), (4, 0, false)];
const SHORT_FIR: Layers = &[(1, 1, false), (2, 1, true), (3, 1, true), (4, 0, false)];

const STONE_ORES: &[&str] = &["coal_ore", "iron_ore", "copper_ore", "gravel"];
const NETHER_ORES: &[&str] = &["nether_quartz_ore", "nether_gold_ore"];

#[rustfmt::skip]
const LAVA: [(i32, i32); 21] = [
    (0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1), (3, 1), (0, 2), (1, 2), (2, 2), (3, 2),
    (1, 3), (2, 3), (3, 3), (-1, 1), (-1, 0), (4, 2), (4, 3), (3, 4), (4, 4), (2, 4),
];

/// The front stays open, and what it holds reaches the front corner of the large island.
fn bay(left: i32, right: i32, seed: i32) -> Vec<(i32, i32)> {
    let mut found = vec![];
    for x in 1..=7 {
        for y in 1..=7 {
            let (n, d) = (x + y, x - y);
            let wide = |seed| i32::from(rnd(n, seed) < 0.5);
            let inside = d >= -left - wide(seed) && d <= right + wide(seed + 9);
            if n > 6 && x.max(y) > 3 && inside {
                found.push((x, y));
            }
        }
    }
    found
}

/// The dry blocks around a bay.
fn shore(bay: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut found = vec![];
    for (x, y) in bay {
        for (i, j) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let at = (x + i, y + j);
            let far = at.0.max(at.1);
            if !bay.contains(&at) && far > 3 && far < 8 && !found.contains(&at) {
                found.push(at);
            }
        }
    }
    found
}

/// One of each `step`, from the block `first`.
fn some(list: &[(i32, i32)], step: usize, first: usize) -> impl Iterator<Item = (i32, i32)> {
    list.iter().skip(first).step_by(step).copied()
}

impl Island {
    pub(super) fn height(&self, x: i32, y: i32) -> i32 {
        let far = away(x, y, 5);
        match self.place {
            Place::Workshop if far => hill(x, y, 1., 0.8),
            Place::Cherry if far => hill(x, y, 3., 1.),
            Place::Lake if far => hill(x, y, 5., 1.),
            Place::Nether if far => i32::from(x + y <= 0) + hill(x, y, 2., 1.4),
            Place::Desert if far => hill(x, y, 4., 1.1),
            Place::Igloo if far => hill(x, y, 6., 1.),
            Place::Cherry => i32::from(x <= -2 && y <= -2),
            Place::Lake => i32::from(x + y < -4),
            Place::Nether if x <= -2 && y <= 0 => 2,
            Place::Nether if x <= -1 && y <= -2 => 3,
            Place::Desert => i32::from(x <= -3 && y <= 1),
            _ => 0,
        }
    }

    pub(super) fn build(&mut self) {
        match self.place {
            Place::Workshop => {
                self.ground(["grass", "dirt", "stone"], STONE_ORES);
                self.workshop();
            }
            Place::Cherry => {
                self.ground(["cgrass", "dirt", "stone"], STONE_ORES);
                self.cherry();
            }
            Place::Lake => {
                self.ground(["grass", "dirt", "stone"], STONE_ORES);
                self.lake();
            }
            Place::Nether => {
                self.ground(["netherrack"; 3], NETHER_ORES);
                self.nether();
            }
            Place::Desert => {
                self.ground(["sand", "sand", "sandstone"], &[]);
                self.desert();
            }
            Place::Igloo => {
                self.ground(["grass_block_snow", "dirt", "stone"], STONE_ORES);
                self.igloo();
            }
        }
    }

    /// Stands on the ground, `n` blocks high.
    fn stack(&mut self, x: i32, y: i32, n: i32, b: Block) {
        let h = self.height(x, y);
        self.fill([x, x], [y, y], [h + 1, h + n], b);
    }

    fn lamp_post(&mut self, x: i32, y: i32, log: &'static str) {
        self.set(x, y, 1, small(Small::Post(log)));
        self.set(x, y, 2, small(Small::Lantern(0)));
    }

    fn workshop(&mut self) {
        (self.amb, self.dusk, self.warm) = (0.6, [0.86, 0.77, 0.76], [1.22, 1.06, 0.74]);
        self.mob(&PIG, 2, 3, 0.);
        self.mob(&COW, 3, 0, 1.);
        let planks = block("oak_planks");
        self.fill([-2, 0], [-2, 0], [1, 2], planks);
        for (x, y) in [(-2, 0), (0, -2), (0, 0), (-2, -2)] {
            self.fill([x, x], [y, y], [1, 2], block("oak_log"));
        }
        for (z, door) in [(1, "oak_door_bottom"), (2, "oak_door_top")] {
            let faces = Some(["oak_planks", door, "oak_planks"]);
            self.set(-1, 0, z, Block { faces, ..planks });
        }
        let window = Block {
            faces: Some(["oak_planks", "oak_planks", "pane"]),
            glow: Some(('r', [3, 3, 12, 12])),
            ..planks
        };
        self.set(0, -1, 2, window);
        self.fill([-3, 1], [-3, 1], [3, 3], low("spruce_planks", 8));
        self.fill([-2, 0], [-2, 0], [3, 3], block("spruce_planks"));
        self.set(-1, -1, 4, low("spruce_planks", 8));
        self.set(-2, -3, 3, block("cobblestone"));
        self.set(-2, -3, 4, low("cobblestone", 12));
        self.set(1, -2, 1, block("crafting"));
        let furnace = Block {
            faces: Some(["furnace_top", "furnace_side", "furnace_front_on"]),
            glow: Some(('r', [3, 8, 12, 14])),
            ..block("furnace_side")
        };
        self.set(1, -1, 1, furnace);
        for (x, y, z) in [(-3, 2, 1), (-3, 1, 1), (-3, 2, 2)] {
            self.set(x, y, z, block("hay"));
        }
        self.set(1, 1, 1, small(Small::Lantern(0)));
        self.lamps(
            &[[1., 1., 1., 9.], [2., -1., 1., 7.], [1.4, -1., 2., 6.]],
            false,
        );
        for (x, y) in [(-1, 1), (-1, 2), (0, 2), (1, 2), (-1, 3)] {
            self.set(x, y, 0, low("path", 15));
        }
        self.plants(&[
            (2, -3, "tuft"),
            (3, -2, "poppy"),
            (-3, 3, "tuft"),
            (3, 3, "oxeye_daisy"),
        ]);
        for (x, y) in [(-9, 6), (10, -4), (-6, -12), (12, 5), (3, 13), (-14, 10)] {
            self.tree(x, y, "oak_log", "oakl", 5, BIG_OAK);
        }

        for (x, y) in [(-1, 4), (-1, 5), (0, 5), (0, 6), (0, 7), (-1, 6)] {
            self.set(x, y, 0, low("path", 15));
        }
        for x in 2..=6 {
            for y in [5, 7] {
                self.set(x, y, 0, low("farmland", 15));
                self.set(x, y, 1, plant("wheat_stage7"));
            }
            self.pool(&[(x, 6)], "water", "dirt");
        }
        self.set(7, 4, 1, block("pumpkin"));
        let glow = Some(('l', [2, 4, 13, 13]));
        self.set(
            6,
            3,
            1,
            Block {
                glow,
                ..block("jack")
            },
        );
        self.set(7, 3, 1, block("pumpkin"));
        self.lamp_post(-2, 5, "oak_log");
        self.lamp_post(5, 1, "oak_log");
        for y in [-2, -1] {
            self.fill([5, 6], [y, y], [1, 1], block("oak_lay"));
            self.set(6, y, 2, block("oak_lay"));
        }
        self.tree(-5, 3, "oak_log", "oakl", 4, SMALL_OAK);
        self.tree(5, -5, "oak_log", "oakl", 5, BIG_OAK);
        self.tree(-5, -4, "oak_log", "oakl", 5, BIG_OAK);
        self.lamps(
            &[[-2., 5., 2., 8.], [5., 1., 2., 8.], [6., 4., 1., 6.]],
            true,
        );
        self.plants(&[
            (-5, 6, "tuft"),
            (-4, 7, "poppy"),
            (-3, 5, "oxeye_daisy"),
            (-6, 1, "tuft"),
            (-4, 0, "dandelion"),
            (4, 3, "tuft"),
            (7, 1, "cornflower"),
            (4, 1, "poppy"),
            (7, -1, "tuft"),
            (2, -6, "tuft"),
            (-6, 5, "tuft"),
            (4, -2, "tuft"),
        ]);
    }

    fn cherry(&mut self) {
        self.mob(&PIG, -2, 3, 0.);
        #[rustfmt::skip]
        let pond = [
            (1, 1), (2, 1), (3, 1), (1, 2), (2, 2), (3, 2), (2, 3), (3, 3),
            (1, 0), (2, 0), (4, 1), (4, 2), (4, 3), (3, 4), (4, 4), (2, 4),
        ];
        self.pool(&pond, "cwater", "clay");
        self.tree(-1, -1, "cherry_log", "cherryl", 3, CHERRY);
        let leaves = Block {
            leaf: true,
            ..block("cherryl")
        };
        self.set(-3, 0, 3, leaves);
        self.set(1, -2, 2, leaves);
        for (x, y) in [(-3, 1), (3, -2), (0, 3), (2, -3)] {
            self.set(x, y, 1, plant("ctuft"));
        }
        for (x, y) in [(-9, -3), (10, 3), (3, 12), (-12, 10), (9, -9)] {
            self.tree(x, y, "cherry_log", "cherryl", 4, CHERRY);
        }

        self.pool(&bay(3, 1, 5), "cwater", "clay");
        let of = Some((4, 2));
        let deck = low("cherry_planks", 3);
        self.fill([4, 6], [2, 2], [1, 1], Block { of, ..deck });
        let lantern = small(Small::Lantern(-13));
        self.set(4, 2, 2, Block { of, ..lantern });
        self.tree(-5, 4, "cherry_log", "cherryl", 4, CHERRY);
        self.tree(5, -5, "cherry_log", "cherryl", 4, CHERRY);
        #[rustfmt::skip]
        let petals = [
            (-4, 6), (-3, 6), (-4, 1), (-5, 1), (4, -2), (5, -2), (6, -1), (0, 5), (-2, 7),
        ];
        for (x, y) in petals {
            self.stack(x, y, 1, small(Small::Flat("pink_petals", 0)));
        }
        for (x, y) in [(3, 6), (7, 3)] {
            self.set(x, y, 1, small(Small::Flat("lily", -2)));
        }
        self.plants(&[
            (-6, 2, "ctuft"),
            (-2, 5, "ctuft"),
            (1, 5, "lily_of_the_valley"),
            (5, 0, "ctuft"),
            (7, 0, "ctuft"),
            (-3, 7, "ctuft"),
            (7, -2, "lily_of_the_valley"),
            (4, -3, "ctuft"),
            (-6, -2, "ctuft"),
        ]);
    }

    fn lake(&mut self) {
        self.mob(&COW, -1, 2, 0.);
        self.mob(&PIG, 3, -1, 1.);
        #[rustfmt::skip]
        let pond = [
            (1, 1), (2, 1), (3, 1), (0, 2), (1, 2), (2, 2), (3, 2), (1, 3),
            (2, 3), (3, 3), (4, 2), (4, 3), (2, 4), (3, 4), (4, 4),
        ];
        self.pool(&pond, "water", "sand");
        self.tree(-1, -1, "oak_log", "oakl", 4, SMALL_OAK);
        self.plants(&[
            (-3, 1, "poppy"),
            (-2, 2, "dandelion"),
            (1, -2, "cornflower"),
            (2, -3, "tuft"),
            (0, 0, "tuft"),
            (3, -3, "poppy"),
            (-3, 3, "tuft"),
            (-1, 3, "oxeye_daisy"),
        ]);
        for (x, y) in [(-8, 8), (9, -8), (-11, -4), (11, 6), (-3, 13)] {
            self.tree(x, y, "oak_log", "oakl", 5, BIG_OAK);
        }

        let water = bay(2, 4, 3);
        let beach = shore(&water);
        self.pool(&water, "water", "sand");
        for (x, y) in &beach {
            if rnd(*x, y * 5) < 0.55 {
                self.set(*x, *y, 0, block("sand"));
            }
        }
        for (x, y) in [(5, 4), (6, 5), (4, 6)] {
            self.set(x, y, 1, small(Small::Flat("lily", -2)));
        }
        for (i, (x, y)) in some(&beach, 4, 1).enumerate() {
            let n = 1 + i as i32 * 2 % 3;
            self.fill([x, x], [y, y], [1, n], plant("sugar_cane"));
        }
        self.tree(5, -4, "oak_log", "oakl", 5, BIG_OAK);
        self.tree(-5, 4, "oak_log", "oakl", 4, SMALL_OAK);
        let corner = self.height(-7, -7);
        self.remove(-7, -7, corner);
        self.set(-7, -7, corner - 1, block("grass"));
        self.stack(-6, 0, 1, block("cobblestone"));
        self.stack(-6, 1, 1, low("cobblestone", 8));
        self.stack(-5, 0, 1, low("cobblestone", 8));
        self.plants(&[
            (-4, 6, "poppy"),
            (-3, 5, "dandelion"),
            (-6, 6, "tuft"),
            (-2, 5, "tuft"),
            (-1, 6, "red_tulip"),
            (0, 5, "tuft"),
            (-5, 2, "fern"),
            (4, -1, "oxeye_daisy"),
            (5, -1, "tuft"),
            (7, 0, "cornflower"),
            (6, 0, "tuft"),
            (7, -1, "dandelion"),
            (-2, 7, "cornflower"),
            (2, -5, "tuft"),
            (-3, -5, "fern"),
            (0, 7, "tuft"),
        ]);
    }

    fn nether(&mut self) {
        (self.amb, self.dusk, self.warm) = (0.5, [0.84, 0.67, 0.7], [1.3, 1.08, 0.86]);
        let even = LAVA.iter().filter(|(x, y)| (x + y) % 2 == 0);
        let even: Vec<_> = even
            .map(|(x, y)| [f64::from(*x), f64::from(*y), 0.5, 11.])
            .collect();
        self.lamps(&even, false);
        self.lamps(
            &[
                [-1., 0., 2., 10.],
                [-2., -1., 3., 10.],
                [-3., -1., 3., 11.],
                [-1., -3., 4., 11.],
                [-3., 3., 1., 8.],
                [1., -1., 1., 8.],
                [3., 0., 0., 3.5],
                [-3., 1., 0., 3.5],
            ],
            false,
        );
        self.pool(&LAVA, "lava_still", "netherrack");
        let liquid = |n| Block {
            liquid: true,
            ..block(n)
        };
        let fall = Block {
            fall: true,
            ..liquid("lava_flow")
        };
        self.fill([-1, -1], [0, 0], [1, 2], fall);
        self.set(-2, 0, 2, liquid("lava_still"));
        self.set(-2, -1, 2, liquid("lava_still"));
        let bricks = block("nether_bricks");
        let lit = |n| Block {
            lit: true,
            ..block(n)
        };
        self.fill([2, 3], [-3, -3], [1, 3], bricks);
        self.fill([1, 3], [-3, -2], [4, 4], low("nether_bricks", 8));
        self.fill([3, 3], [-2, -2], [1, 3], bricks);
        self.set(-3, -1, 3, lit("glowstone"));
        self.set(-1, -3, 4, lit("glowstone"));
        self.set(-3, 3, 1, plant("fire_0"));
        self.set(1, -1, 1, plant("fire_0"));
        for (x, y) in [(-3, 1), (3, 0), (3, -1)] {
            self.set(x, y, 0, lit("magma"));
        }

        self.pool(&bay(2, 1, 8), "lava_still", "netherrack");
        self.lamps(
            &[
                [5., 5., 0.5, 11.],
                [7., 7., 0.5, 11.],
                [7., 5., 0.5, 10.],
                [5., 7., 0.5, 10.],
            ],
            true,
        );
        #[rustfmt::skip]
        let columns = [
            (5, -5, 4), (6, -5, 3), (5, -6, 5), (6, -4, 1),
            (4, -5, 2), (-6, 3, 2), (-6, 4, 3), (-7, 4, 1),
        ];
        for (x, y, n) in columns {
            self.stack(x, y, n, block("basalt"));
        }
        self.fill([-4, -4], [5, 5], [1, 3], bricks);
        self.fill([-2, -2], [6, 6], [1, 2], bricks);
        self.set(-3, 5, 1, low("nether_bricks", 8));
        self.set(-4, 6, 1, low("nether_bricks", 8));
        self.set(-4, 5, 4, lit("glowstone"));
        for (x, y) in [(5, 0), (6, 0), (5, 1), (6, 1), (7, 1), (6, -1)] {
            self.set(x, y, 0, block("soul_sand"));
        }
        self.set(6, 0, 1, plant("fire_0"));
        self.set(0, 6, 1, plant("fire_0"));
        for (x, y) in [(4, 1), (1, 4), (0, 5)] {
            self.set(x, y, 0, lit("magma"));
        }
        self.lamps(
            &[[-4., 5., 4., 10.], [6., 0., 1., 9.], [0., 6., 1., 8.]],
            true,
        );
    }

    fn desert(&mut self) {
        let stone = block("sandstone");
        let slab = low("sandstone", 8);
        let cactus = Block {
            inset: true,
            ..block("cactus")
        };
        self.fill([-1, 1], [-1, 1], [0, 0], stone);
        self.fill([-1, 1], [-1, 1], [1, 1], slab);
        self.remove(0, 0, 1);
        self.pool(&[(0, 0)], "water", "sandstone");
        for (x, y) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
            self.fill([x, x], [y, y], [1, 3], block("cut_sandstone"));
        }
        self.fill([-1, 1], [-1, 1], [4, 4], slab);
        self.set(0, 0, 4, stone);
        #[rustfmt::skip]
        let pond = [
            (2, 2), (3, 2), (2, 3), (3, 3), (3, 1), (1, 3), (4, 2), (4, 3), (3, 4), (2, 4),
        ];
        self.pool(&pond, "water", "sand");
        for (x, y) in [(2, 1), (0, 3)] {
            self.fill([x, x], [y, y], [1, 2], plant("sugar_cane"));
        }
        for (x, y) in [(1, 2), (2, 1), (0, 3)] {
            self.set(x, y, 0, block("grass"));
        }
        self.set(1, 2, 1, plant("tuft"));
        for (x, y, n) in [(3, -2, 3), (-2, 3, 2), (-3, 3, 1)] {
            self.fill([x, x], [y, y], [1, n], cactus);
        }
        self.plants(&[
            (-1, 3, "dead_bush"),
            (-3, 2, "dead_bush"),
            (2, -3, "dead_bush"),
        ]);
        for (x, y) in [(-9, 2), (8, 7), (2, 12), (10, -6)] {
            self.stack(x, y, 3, cactus);
        }

        let water = bay(1, 3, 12);
        let mut bank = shore(&water);
        bank.retain(|(x, y)| rnd(x * 3, *y) < 0.7);
        self.pool(&water, "water", "sand");
        for (x, y) in &bank {
            self.set(*x, *y, 0, block("grass"));
        }
        for (i, (x, y)) in some(&bank, 3, 0).enumerate() {
            let n = 2 + i as i32 % 2;
            self.fill([x, x], [y, y], [1, n], plant("sugar_cane"));
        }
        for (x, y, n) in [(5, -4, 3), (7, -4, 1), (5, -2, 1)] {
            self.fill([x, x], [y, y], [1, n], block("cut_sandstone"));
        }
        self.set(5, -4, 4, slab);
        self.fill([5, 7], [-3, -3], [0, 0], stone);
        self.set(6, -4, 0, stone);
        self.set(6, -2, 0, stone);
        self.set(6, -3, 1, block("chiseled_sandstone"));
        self.set(7, -2, 1, slab);
        for (x, y, n) in [(-5, 4, 3), (-6, 6, 2), (-3, 6, 1), (7, 0, 2)] {
            self.stack(x, y, n, cactus);
        }
        let tufts: Vec<_> = some(&bank, 3, 1).map(|(x, y)| (x, y, "tuft")).collect();
        self.plants(&tufts);
        self.plants(&[
            (-4, 2, "dead_bush"),
            (-1, 6, "dead_bush"),
            (0, 5, "dead_bush"),
            (5, -1, "dead_bush"),
            (-5, 6, "dead_bush"),
        ]);
    }

    /// A tree with snow over it.
    fn fir(&mut self, x: i32, y: i32, trunk: i32, layers: Layers) {
        self.tree(x, y, "spruce_log", "sprucel", trunk, layers);
        let of = Some((x, y));
        let h = self.height(x, y) + 1;
        for (dz, r, _) in layers {
            for (i, j) in (-r..=*r).flat_map(|i| (-r..=*r).map(move |j| (x + i, y + j))) {
                let leaf = self.get(i, j, h + dz).is_some_and(|b| b.leaf);
                if leaf && self.get(i, j, h + dz + 1).is_none() {
                    self.set(
                        i,
                        j,
                        h + dz + 1,
                        Block {
                            of,
                            ..low("snow", 2)
                        },
                    );
                }
            }
        }
    }

    fn igloo(&mut self) {
        (self.amb, self.dusk, self.warm) = (0.55, [0.52, 0.6, 0.84], [1., 0.92, 0.74]);
        let snow = block("snow");
        self.fill([-2, 1], [-2, 1], [1, 2], snow);
        self.fill([-1, 0], [-1, 0], [3, 3], snow);
        for (x, y) in [(-2, -2), (1, -2), (-2, 1), (1, 1)] {
            self.remove(x, y, 2);
        }
        let door = Block {
            faces: Some(["snow", "spruce_door_bottom", "snow"]),
            ..block("spruce_planks")
        };
        self.set(-1, 1, 1, door);
        self.set(1, 2, 1, small(Small::Lantern(0)));
        self.set(3, -1, 1, small(Small::Torch));
        self.lamps(&[[1., 2., 1., 7.], [3., -1., 1., 6.]], false);
        self.fir(-3, 3, 3, THIN_FIR);
        self.fir(3, -3, 3, SHORT_FIR);
        #[rustfmt::skip]
        let ice = [
            (2, 2), (3, 2), (2, 3), (3, 3), (3, 1), (1, 3), (4, 2), (4, 3), (3, 4),
        ];
        for (x, y) in ice {
            self.set(x, y, 0, block("packed_ice"));
        }
        for (x, y) in [(-9, 6), (10, 2), (2, 11), (-4, -10), (12, -8)] {
            self.fir(x, y, 5, FIR);
        }

        for (x, y) in bay(3, 2, 21) {
            let blue = (x * 3 + y) % 5 == 0;
            self.set(x, y, 0, block(if blue { "blue_ice" } else { "packed_ice" }));
        }
        for (x, y) in [(-5, 4), (5, -5), (-5, -3)] {
            self.fir(x, y, 5, FIR);
        }
        self.lamp_post(0, 5, "spruce_log");
        self.lamp_post(5, 1, "spruce_log");
        self.fill([-2, -1], [5, 5], [1, 1], block("spruce_lay"));
        self.fill([-2, -1], [5, 5], [2, 2], low("snow", 2));
        self.lamps(&[[0., 5., 2., 9.], [5., 1., 2., 9.]], true);
    }

    pub(super) fn life(&mut self) {
        let every = |steps: i64| self.tick % steps == 0;
        let mut r = || self.rng.next();
        let smoke = |p, vx, vz, a, max| Bit {
            p,
            v: [vx, 0., vz],
            a,
            max,
            ..Bit::default()
        };
        let at = |(x, y): (i32, i32), by: i32| [f64::from(x * 16 + by), f64::from(y * 16 + by)];
        match self.place {
            Place::Workshop => {
                if every(16) {
                    let p = [-28. + r() * 3., -40. + r() * 3., 78.];
                    self.bits.push(smoke(p, 0.04, 0.3, 0.6, 80.));
                }
                if every(9) {
                    let p = [31. + r() * 6., -11. + r() * 6., 21. + r() * 4.];
                    self.bits.push(Bit {
                        p,
                        v: [0., 0., 0.12],
                        n: Speck::Flame,
                        a: 1.,
                        max: 14. + r() * 10.,
                        ..Bit::default()
                    });
                }
                if every(26) {
                    let p = [34., -10. + r() * 6., 26.];
                    self.bits.push(smoke(p, 0., 0.3, 0.5, 40.));
                }
            }
            Place::Cherry if every(5) => {
                for (x, y) in [(-1, -1), (-5, 4), (5, -5)] {
                    let mut over = |c: i32| (f64::from(c) - 2. + r() * 5.) * 16.;
                    self.bits.push(Bit {
                        p: [over(x), over(y), 52.],
                        v: [0., 0., -0.32],
                        n: Speck::Petal((r() * 12.) as usize),
                        sway: Some(r() * 60.),
                        a: 1.,
                        max: 200.,
                        floor: 17.,
                        from: i32::abs(x),
                        ..Bit::default()
                    });
                }
            }
            Place::Nether => {
                if every(24) {
                    let [x, y] = at(LAVA[(r() * LAVA.len() as f64) as usize], 8);
                    self.bits.push(Bit {
                        p: [x, y, 15.],
                        v: [r() * 0.8 - 0.4, r() * 0.8 - 0.4, 1.1 + r() * 0.8],
                        weight: 0.07,
                        n: Speck::Drop,
                        a: 1.,
                        max: 60.,
                        floor: 15.,
                        ..Bit::default()
                    });
                }
                if every(18) {
                    let [x, y] = at(if r() < 0.5 { (-3, 3) } else { (1, -1) }, 6);
                    self.bits.push(smoke([x, y, 30.], 0., 0.35, 0.45, 50.));
                }
                if every(11) {
                    let color = match r() < 0.5 {
                        true => [255., 190., 70.],
                        false => [250., 120., 30.],
                    };
                    self.bits.push(Bit {
                        p: [r() * 57.6, r() * 57.6, 14.],
                        v: [(r() - 0.5) * 0.3, 0., 0.45],
                        n: Speck::Dust(color, 1),
                        a: 1.,
                        max: 30. + r() * 40.,
                        ..Bit::default()
                    });
                }
            }
            Place::Desert if every(5) => self.bits.push(Bit {
                p: [-50., r() * 100. - 50., 18. + r() * 6.],
                v: [0.9, 0., 0.01],
                n: Speck::Dust([240., 225., 175.], 1),
                a: 0.8,
                max: 120.,
                ..Bit::default()
            }),
            Place::Igloo => {
                for _ in 0..2 {
                    let p = [(r() * 13. - 6.) * 16., (r() * 13. - 6.) * 16., 110.];
                    let side = if r() < 0.3 { 2 } else { 1 };
                    self.bits.push(Bit {
                        p,
                        v: [0.08, 0., -0.55],
                        n: Speck::Dust([240., 246., 255.], side),
                        a: 0.9,
                        max: 260.,
                        floor: 16.,
                        ..Bit::default()
                    });
                }
            }
            Place::Cherry | Place::Lake | Place::Desert => {}
        }
    }
}
