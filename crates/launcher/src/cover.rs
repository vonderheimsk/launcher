use gpui::{Bounds, IntoElement, Styled, canvas, fill, point, px, rgb, size};

// Draw the same original landscape at card and welcome-panel sizes.
pub fn landscape(seed: usize) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let step = (bounds.size.width / 100.).max(px(1.));
            let height = f32::from(bounds.size.height) / f32::from(step);
            let horizon = (height * 0.56).round() as i32;
            let mut rect = |x: i32, y: i32, w: i32, h: i32, c: u32| {
                let origin = bounds.origin + point(step * x as f32, step * (horizon + y) as f32);
                window.paint_quad(fill(
                    Bounds::new(
                        origin,
                        size(step * w as f32 + px(0.5), step * h as f32 + px(0.5)),
                    ),
                    rgb(c),
                ));
            };
            let colors = match seed % 3 {
                1 => [
                    0x312c60, 0x796198, 0xd28299, 0xffb58d, 0x775182, 0x48396b, 0x282444, 0x14172c,
                ],
                2 => [
                    0x193b68, 0x477fbb, 0x81b8df, 0xc3e5ed, 0x5682a2, 0x375783, 0x243958, 0x111d37,
                ],
                _ => [
                    0x112d42, 0x215066, 0x38817f, 0x89c7a3, 0x407978, 0x25585c, 0x133b43, 0x0a222d,
                ],
            };
            let [sky, high, mid, light, far, hill, near, ink] = colors;
            rect(0, -200, 101, 400, sky);
            for (y, c) in [
                (-34, high),
                (-21, mid),
                (-10, light),
                (1, far),
                (5, mid),
                (11, hill),
                (17, near),
                (26, ink),
            ] {
                rect(0, y, 101, 200, c);
            }
            for (x, y) in [
                (8, -29),
                (31, -40),
                (51, -26),
                (81, -32),
                (65, -47),
                (28, -22),
                (89, -51),
                (14, -54),
                (48, -57),
            ] {
                rect(x, y, 1, 1, 0xc8ede1);
            }
            let sun = 0xffedb8;
            rect(65, -17, 10, 14, sun);
            rect(63, -15, 14, 10, sun);
            rect(64, -16, 12, 12, sun);
            for (x, y, w) in [
                (5, -17, 13),
                (11, -19, 5),
                (74, -12, 16),
                (83, -14, 5),
                (37, -9, 15),
                (49, -6, 9),
            ] {
                rect(x, y, w, 1, 0xabe0c6);
            }
            for x in 0i32..100 {
                let top = ((x - 31).abs() * 3 / 4 - 20)
                    .min((x - 53).abs() / 2 - 10)
                    .min((x - 89).abs() / 2 - 12)
                    .min(-2);
                rect(x, top, 1, 2 - top, far);
                if top < -14 {
                    rect(x, top, 1, 1 + (x * 17) % 3, 0xc5e3d5);
                }
                let y = ((x - 12).abs() / 3 - 11).min((x - 97).abs() / 3 - 8).min(1);
                rect(x, y, 1, 3 - y, hill);
            }
            for (x, y, w) in [
                (64, 3, 12),
                (68, 4, 5),
                (63, 6, 9),
                (70, 8, 7),
                (62, 10, 6),
                (68, 13, 5),
                (37, 7, 9),
                (52, 12, 4),
            ] {
                rect(x, y, w, 1, light);
            }
            for (x, y, w, c) in [
                (0, 4, 33, near),
                (0, 7, 44, near),
                (76, 9, 25, near),
                (0, 13, 29, ink),
                (0, 17, 49, ink),
                (64, 19, 37, ink),
                (0, 23, 101, ink),
            ] {
                rect(x, y, w, 160, c);
            }
            for (x, y, s, c) in [
                (27, 6, 1, near),
                (34, 8, 1, near),
                (82, 10, 1, near),
                (96, 10, 2, near),
                (16, 14, 2, ink),
                (6, 14, 3, ink),
                (24, 17, 1, ink),
                (89, 20, 2, ink),
                (98, 21, 3, ink),
                (76, 20, 1, ink),
            ] {
                rect(x, y - 10 * s, s, 11 * s, c);
                for i in 1..5 {
                    rect(x - i * s, y - (10 - i * 2) * s, (2 * i + 1) * s, s * 2, c);
                }
            }
        },
    )
    .size_full()
}
