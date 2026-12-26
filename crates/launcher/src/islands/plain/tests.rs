use super::*;
use crate::islands::art::Art;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

const STEP: f32 = 0.033;
const SIZES: [Extent; 3] = [Extent::Small, Extent::Medium, Extent::Large];

#[test]
fn every_block_comes_home() {
    for place in Place::ALL {
        for extent in SIZES {
            let plain = Plain::new(place, false, extent);
            let goals: Vec<_> = (0..=1000).map(|built| plain.goal(built)).collect();
            assert!(goals.is_sorted(), "{place:?}");
            let all = plain.loose.len();
            assert!(all > 5, "{place:?} {extent:?}: {all}");
            assert_eq!([goals[0], goals[999], goals[1000]], [0, all, all + 1]);

            // It rests where it starts, and gets to the same place by itself.
            let mut motion = plain.start(0);
            assert!(motion.rests(0, false) && !motion.step(&plain, 0, false, STEP));
            assert!(!motion.rests(all + 1, false) && !motion.rests(0, true));
            let mut far = 0f32;
            let steps = (0..400).take_while(|_| {
                let moved = motion.step(&plain, all + 1, false, STEP);
                far = motion.springs[..all]
                    .iter()
                    .fold(far, |far, s| far.max(s.x));
                moved
            });
            let time = steps.count() as f32 * STEP;
            assert!((1.0..3.5).contains(&time), "{time}");
            assert!((1.05..1.35).contains(&far), "{far}");
            assert_eq!(motion.springs, plain.start(all + 1).springs);
            // A canceled download sets them loose again.
            assert!((0..400).any(|_| !motion.step(&plain, 0, false, STEP)));
            assert!(motion.rests(0, false));
        }
    }
}

/// Only what changed is drawn, and the result is close to drawing everything.
#[test]
fn a_part_of_the_picture_is_enough() {
    let apart = |one: &[u8], other: &[u8]| {
        let pairs = one.iter().zip(other);
        pairs
            .map(|(a, b)| a.abs_diff(*b))
            .filter(|v| *v > 24)
            .count()
    };
    for place in [Place::Lake, Place::Workshop] {
        let plain = Plain::new(place, false, Extent::Small);
        let mut motion = plain.start(0);
        let mut drawn = plain.draw(&motion, 1, None);
        let goal = plain.goal(500);
        for _ in 0..40 {
            assert!(motion.step(&plain, goal, true, STEP));
            drawn = plain.draw(&motion, 1, Some(drawn));
        }
        let whole = plain.draw(&motion, 1, None);
        let wrong = apart(&drawn.rgba, &whole.rgba);
        // The shadow of what only floats stays behind by a pixel or two.
        assert!(wrong * 200 < whole.rgba.len(), "{place:?}: {wrong}");
        let edges = drawn.rgba.iter().zip(&whole.rgba).skip(3).step_by(4);
        assert!(edges.clone().all(|(a, b)| a == b), "{place:?}");
    }
}

/// So that the island of the game takes its place without a jump.
#[test]
fn the_whole_island_has_the_shape_of_the_real_one() {
    for place in Place::ALL {
        let plain = Plain::new(place, false, Extent::Small);
        let whole = plain.draw(&plain.start(plain.goal(1000)), 1, None).rgba;
        let art = Arc::new(Art::dark());
        let (w, h) = Extent::Small.picture();
        let real = Island::new(place, art, 0).view(w, h, 3, -1).still;
        let texels = whole.as_chunks::<4>().0.iter();
        let texels = texels.zip(real.as_chunks::<4>().0);
        let (mut apart, mut all) = (0, 0);
        for (one, other) in texels {
            all += i32::from(other[3] > 0);
            apart += i32::from((one[3] > 127) != (other[3] > 0));
        }
        assert!(apart * 100 < all * 4, "{place:?}: {apart} of {all}");
    }
}

#[test]
#[ignore = "writes pictures and times to target/c05/plain"]
fn write_the_loose_islands() {
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/c05/plain");
    fs::create_dir_all(&out).unwrap();
    for place in Place::ALL {
        for (extent, k) in [(Extent::Small, 1), (Extent::Small, 2), (Extent::Medium, 1)] {
            let since = Instant::now();
            let plain = Plain::new(place, false, extent);
            let made = since.elapsed();
            let (w, h) = extent.picture();
            for built in [0, 500, 1000] {
                let since = Instant::now();
                let d = plain.draw(&plain.start(plain.goal(built)), k, None).rgba;
                let name = format!("{}-{}-{k}-{built}", place.id(), extent.blocks());
                let loose = plain.loose.len();
                println!(
                    "{name}: {loose} loose, made in {made:?}, drawn in {:?}",
                    since.elapsed()
                );
                fs::write(out.join(format!("{name}-{}x{}.rgba", w * k, h * k)), d).unwrap();
            }
        }
        let plain = Plain::new(place, false, Extent::Small);
        let (mut motion, mut slow, mut all) = (plain.start(0), Duration::ZERO, Duration::ZERO);
        let mut drawn = plain.draw(&motion, 1, None);
        let (w, h) = Extent::Small.picture();
        for n in 0..330u16 {
            // Floating, then a whole download.
            let built = n.saturating_sub(30) * 4;
            motion.step(&plain, plain.goal(built), built < 1000, STEP);
            let since = Instant::now();
            drawn = plain.draw(&motion, 1, Some(drawn));
            slow = slow.max(since.elapsed());
            all += since.elapsed();
            if n == 29 {
                println!("{}: only floating {:?}", place.id(), all / 30);
            }
            if place == Place::Lake || place == Place::Cherry {
                let name = format!("frame-{}-{n:03}-{w}x{h}.rgba", place.id());
                fs::write(out.join(name), &drawn.rgba).unwrap();
            }
        }
        println!(
            "{}: a part in {:?}, at most {slow:?}",
            place.id(),
            all / 330
        );
        for (side, whole) in [(28, false), (42, false), (58, false), (58, true)] {
            let d = Plain::block(place, false, whole, side);
            fs::write(
                out.join(format!("{}-block-{whole}-{side}x{side}.rgba", place.id())),
                d,
            )
            .unwrap();
        }
    }
}

#[test]
fn a_pixel_keeps_little() {
    assert!(size_of::<Seen>() <= 136);
}
