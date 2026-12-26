use super::*;
use crate::islands::picture::Extent;
use gpui::SvgRenderer;
use std::{fmt::Write, fs, path::Path};

/// The number of texels with something, from the first to the last, on each side.
fn covered(view: &View) -> (i32, i32) {
    let filled = view
        .still
        .as_chunks::<4>()
        .0
        .iter()
        .zip(0..)
        .filter(|(p, _)| p[3] > 0);
    let (mut x, mut y) = ((i32::MAX, 0), (i32::MAX, 0));
    for (_, i) in filled {
        x = (x.0.min(i % view.w), x.1.max(i % view.w));
        y = (y.0.min(i / view.w), y.1.max(i / view.w));
    }
    (x.1 - x.0 + 1, y.1 - y.0 + 1)
}

fn state(island: &Island) -> String {
    let mut out = format!("{{\"tick\":{},\"mobs\":[", island.tick);
    for (i, m) in island.mobs.iter().enumerate() {
        let comma = if i > 0 { "," } else { "" };
        let values = [m.px, m.py, m.yaw, m.look, m.f];
        write!(out, "{comma}{values:?}").unwrap();
    }
    out += "],\"bits\":[";
    for (i, b) in island.bits.iter().enumerate() {
        let comma = if i > 0 { "," } else { "" };
        let (n, k, color, side) = match b.n {
            Speck::Smoke => ("smoke", 0, [0.; 3], 0),
            Speck::Flame => ("flame", 0, [0.; 3], 0),
            Speck::Drop => ("lava", 0, [0.; 3], 0),
            Speck::Petal(k) => ("petal", k, [0.; 3], 0),
            Speck::Dust(color, side) => ("dust", 0, color, side),
        };
        let Bit { p, a, age, max, .. } = b;
        let from = b.from;
        write!(
            out,
            "{comma}{{\"n\":\"{n}\",\"k\":{k},\"c\":{color:?},\"w\":{side},\"p\":{p:?},\"a\":{a:?},\"age\":{age:?},\"max\":{max:?},\"from\":{from}}}"
        )
        .unwrap();
    }
    out + "]}"
}

#[test]
fn no_island_is_cut() {
    let art = Arc::new(Art::dark());
    for place in Place::ALL {
        let island = Island::new(place, art.clone(), 0);
        for extent in [Extent::Small, Extent::Medium, Extent::Large] {
            let ((w, h), (wide, high)) = (extent.picture(), extent.needs());
            let low = if extent == Extent::Small { -1 } else { -2 };
            let view = island.view(w, h, extent.blocks(), low);
            let filled = view
                .still
                .as_chunks::<4>()
                .0
                .iter()
                .zip(0..)
                .filter(|(p, _)| p[3] > 0);
            for (x, y) in filled.map(|(_, i)| (i % w, i / w)) {
                assert!((2 * x + 1 - w).abs() < wide, "{place:?} {extent:?}");
                assert!((2 * y + 1 - h).abs() < high, "{place:?} {extent:?}");
            }
        }
    }
}

#[test]
fn the_animals_stay_on_land() {
    let mut art = Art::dark();
    art.dark = false;
    let art = Arc::new(art);
    for place in [Place::Workshop, Place::Cherry, Place::Lake] {
        for seed in 1..4 {
            let mut island = Island::new(place, art.clone(), 0);
            island.settle();
            let mut island = island.again(seed);
            let started: Vec<_> = island.mobs.iter().map(|m| (m.px, m.py)).collect();
            let mut moved = vec![false; started.len()];
            for _ in 0..4000 {
                island.step();
                for (i, m) in island.mobs.iter().enumerate() {
                    let on = |v: f64| (v / 16.).floor() as i32;
                    let ground = island.get(on(m.px), on(m.py), 0);
                    assert!(ground.is_some_and(|b| !b.liquid), "{place:?} {seed}");
                    moved[i] |= (m.px, m.py) != started[i];
                }
            }
            assert!(moved.iter().all(|moved| *moved), "{place:?} {seed}");
            assert!(island.bits.len() < 400);
        }
    }
}

/// For the comparison with `docs/design/prototype`. The pictures have textures of the game, so
/// they stay in `target`.
#[test]
#[ignore = "Needs a client of the game in ISLANDS_CLIENT"]
fn write_pictures_to_compare() {
    let client = std::env::var("ISLANDS_CLIENT").unwrap();
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/c05/pictures");
    fs::create_dir_all(&out).unwrap();
    let svg = SvgRenderer::new(Arc::new(()));
    let art = Arc::new(Art::from_client(Path::new(&client), &svg).unwrap());
    for place in Place::ALL {
        let mut island = Island::new(place, art.clone(), 7);
        for extent in [Extent::Small, Extent::Medium, Extent::Large] {
            let (w, h) = extent.picture();
            let low = if extent == Extent::Small { -1 } else { -2 };
            let view = island.view(w, h, extent.blocks(), low);
            let name = format!("{}-{extent:?}", place.id());
            println!("{name}: {:?} of {:?}", covered(&view), extent.needs());
            island.live();
            fs::write(out.join(format!("{name}.rgba")), island.draw(&view)).unwrap();
            fs::write(out.join(format!("{name}.json")), state(&island)).unwrap();
        }
    }
}
