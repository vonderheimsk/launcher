use super::*;

fn svg() -> SvgRenderer {
    SvgRenderer::new(Arc::new(()))
}

/// Back from the order of the graphics card.
fn rgba(image: &RenderImage) -> Vec<u8> {
    let mut d = image.as_bytes(0).unwrap().to_vec();
    d.as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|p| p.swap(0, 2));
    d
}

#[test]
fn a_picture_keeps_every_pixel() {
    let d: Vec<u8> = (0..3 * 2 * 4).map(|v| v * 9).collect();
    let image = picture(3, 2, &d, &svg());
    assert_eq!(image.size(0).map(i32::from), gpui::size(3, 2));
    assert_eq!(rgba(&image), d);

    let large = enlarge(&d, 3, 2);
    assert_eq!(large.len(), d.len() * 4);
    for (i, p) in large.as_chunks::<4>().0.iter().enumerate() {
        let from = (i / 6 / 2 * 3 + i % 6 / 2) * 4;
        assert_eq!(p, &d[from..from + 4]);
    }
}

#[test]
fn the_tiles_complete_the_still_picture() {
    let mut art = Art::dark();
    art.dark = false;
    let art = Arc::new(art);
    for (place, k) in [(Place::Lake, 1), (Place::Desert, 2)] {
        let ground = Ground::new((place, false), art.clone(), Extent::Small, k, 14., svg());
        let Kind::Game { view, fresh } = &ground.kind else {
            panic!()
        };
        let mut island = fresh.again(3);
        island.live();
        for _ in 0..20 {
            island.step();
            let whole = island.draw(view);
            let (w, mut now) = (view.w, view.still.clone());
            for (tile, [x, y, tw, th]) in ground.tiles(&whole, Some(&view.still), k) {
                assert_eq!((tw * k as i32, th * k as i32), (TILE, TILE));
                let d = rgba(&tile);
                for (i, p) in d
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p[3] > 0)
                {
                    let (i, j) = (i as i32 % TILE / k as i32, i as i32 / TILE / k as i32);
                    let at = (((y + j) * w + x + i) * 4) as usize;
                    now[at..at + 4].copy_from_slice(p);
                }
            }
            assert!(now == whole, "{place:?}");
        }
    }
}

#[test]
fn the_largest_whole_island_is_chosen() {
    assert_eq!(Extent::within(480, 352), Some(Extent::Large));
    assert_eq!(Extent::within(479, 400), Some(Extent::Medium));
    assert_eq!(Extent::within(900, 263), Some(Extent::Small));
    assert_eq!(Extent::within(224, 206), Some(Extent::Small));
    assert_eq!(Extent::within(223, 900), None);
}

#[test]
fn only_what_cannot_be_played_loses_its_color() {
    for dark in [true, false] {
        let mut art = Art::dark();
        art.dark = dark;
        let art = Arc::new(art);
        let gray = |off| {
            let what = (Place::Lake, off);
            let ground = Ground::new(what, art.clone(), Extent::Small, 1, 14., svg());
            let ground = Arc::new(ground);
            let mut layers = Scene::new(ground.clone(), 1, true, 0).now();
            layers.push(ground.still.clone());
            let layers: Vec<_> = layers.iter().map(|(image, _)| rgba(image)).collect();
            let texels = || layers.iter().flat_map(|d| d.as_chunks::<4>().0);
            assert!(texels().any(|p| p[3] > 0));
            texels().all(|[r, g, b, _]| r == g && g == b)
        };
        assert!(gray(true) && !gray(false), "{dark}");
    }
}
