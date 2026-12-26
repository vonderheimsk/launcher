//! A bar of blocks for a known progress. Each block forms from the bottom, texel by texel.
use crate::{
    loader::{Side, noise},
    look::{ERROR_INK, GOLD, white},
};
use gpui::{Hsla, IntoElement, Rgba, bounds, canvas, fill, point, prelude::*, px, size};

const CELL: usize = 12;
const GAP: usize = 1;
/// Darker blocks are lifted to this average light, or they vanish on the panel.
const LIGHT: f32 = 88.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    On,
    Held,
    Failed,
}

fn gray([r, g, b]: [f32; 3]) -> f32 {
    r * 0.3 + g * 0.59 + b * 0.11
}

/// The texel of a block that is `part` done, or `None` where it did not form yet.
fn texel(face: &[[f32; 3]], lift: f32, tone: Tone, part: f32, at: [usize; 3]) -> Option<Hsla> {
    let [x, y, block] = at;
    let when = 0.62 * (1. - (y + 1) as f32 / CELL as f32) + 0.36 * noise(x, y, block);
    if part <= when {
        return None;
    }
    let mut ink = face[y * 16 + x].map(|v| (v * lift).min(255.));
    let light = gray(ink);
    match tone {
        Tone::Held => ink = [light * 0.75 + 30.; 3],
        Tone::Failed => ink = ERROR_INK.map(|v| v * (0.35 + light / 255. * 0.65)),
        Tone::On if part < 1. && part - when < 0.09 => {
            ink = [0, 1, 2].map(|q| ink[q] * 0.3 + GOLD[q] * 0.7);
        }
        Tone::On => {}
    }
    let edge = if y == 0 { 0.38 } else { 0. };
    let dark = if y == CELL - 1 { 0.72 } else { 1. };
    let [r, g, b] = ink.map(|v| (v + (255. - v) * edge) * dark / 255.);
    Some(Rgba { r, g, b, a: 1. }.into())
}

/// Fills its width. `part` goes from 0 to 1.
pub(super) fn bar(side: Option<Side>, part: f32, tone: Tone, still: bool) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            let face: Vec<_> = side.map_or(vec![[128.; 3]; 256], |side| side.texels().to_vec());
            let mean = face.iter().map(|texel| gray(*texel)).sum::<f32>() / face.len() as f32;
            let lift = (LIGHT / mean.max(1.)).max(1.);
            let count = (f32::from(area.size.width) as usize + GAP) / (CELL + GAP);
            for block in 0..count {
                let mut part = part * count as f32 - block as f32;
                if still {
                    part = (part + 1e-4).floor();
                }
                let left = area.origin + point(px((block * (CELL + GAP)) as f32), px(0.));
                let mut paint = |x: usize, y: usize, w: usize, h: usize, color: Hsla| {
                    let at = left + point(px(x as f32), px(y as f32));
                    let run = size(px(w as f32), px(h as f32));
                    window.paint_quad(fill(bounds(at, run), color));
                };
                if part < 1. {
                    paint(0, 0, CELL, 1, white(0.055));
                    paint(0, 1, CELL, CELL - 1, white(0.118));
                }
                if part <= 0. {
                    continue;
                }
                for y in 0..CELL {
                    let line: Vec<_> = (0..CELL)
                        .map(|x| texel(&face, lift, tone, part, [x, y, block]))
                        .collect();
                    let mut x = 0;
                    for run in line.chunk_by(|a, b| a == b) {
                        if let Some(color) = run[0] {
                            paint(x, y, run.len(), 1, color);
                        }
                        x += run.len();
                    }
                }
            }
        },
    )
    .w_full()
    .h(px(CELL as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_only_grows() {
        let face = vec![[100.; 3]; 256];
        let filled = |part: f32| {
            let all = (0..CELL * CELL).map(|at| [at % CELL, at / CELL, 3]);
            let formed = all.filter_map(|at| texel(&face, 1., Tone::On, part, at));
            formed.count()
        };
        let steps: Vec<_> = (0..=20).map(|n| filled(n as f32 / 20.)).collect();
        assert!(steps.is_sorted(), "{steps:?}");
        assert_eq!((steps[0], steps[20]), (0, CELL * CELL));
    }
}
