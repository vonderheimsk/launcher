//! A block that turns a quarter and becomes the next one, for waits without a known progress.
use gpui::{
    Context, Image, ImageFormat, IntoElement, Render, SvgRenderer, Task, Window, bounds, canvas,
    fill, point, prelude::*, px, rgb, size,
};
use launcher_platform::art;
use std::{
    f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, SQRT_2},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// Where the launcher keeps the clients it downloaded.
pub(super) struct ArtRoot(pub PathBuf);

impl gpui::Global for ArtRoot {}

const SIDE: usize = 32;
const TEXELS: usize = SIDE / 2;
const WIDTH: usize = SIDE + 2;
const HEIGHT: usize = SIDE + SIDE / 8 + 1;
const TURN: f32 = 620.;
const REST: f32 = 280.;
const FRAME: Duration = Duration::from_millis(33);
const SPARK: [f32; 3] = [255., 194., 75.];
const GRASS: [f32; 3] = [145., 189., 89.];

/// Top, left and right of each block.
const BLOCKS: [[&str; 3]; 6] = [
    ["grass_block_top", "grass_block_side", "grass_block_side"],
    [
        "crafting_table_top",
        "crafting_table_front",
        "crafting_table_side",
    ],
    ["diamond_ore"; 3],
    ["magma"; 3],
    ["amethyst_block"; 3],
    ["cherry_planks"; 3],
];
const OVERLAY: &str = "grass_block_side_overlay";

type Face = [[f32; 3]; TEXELS * TEXELS];
type Faces = Vec<[Face; 3]>;

/// The first 16 × 16 texels, as red, green, blue and alpha.
fn decode(png: Vec<u8>, svg: &SvgRenderer) -> Option<Vec<[f32; 4]>> {
    let image = Image::from_bytes(ImageFormat::Png, png);
    let image = image.to_image_data(svg.clone()).ok()?;
    let area = image.size(0);
    let (width, height) = (i32::from(area.width), i32::from(area.height));
    if width != TEXELS as i32 || height < TEXELS as i32 {
        return None;
    }
    let texels = image
        .as_bytes(0)?
        .as_chunks::<4>()
        .0
        .iter()
        .take(TEXELS * TEXELS);
    let texels = texels.map(|p| [p[2], p[1], p[0], p[3]].map(f32::from));
    Some(texels.collect())
}

fn from_client(client: &Path, svg: &SvgRenderer) -> Option<Faces> {
    let mut names: Vec<&str> = BLOCKS.iter().flatten().copied().collect();
    names.push(OVERLAY);
    names.sort_unstable();
    names.dedup();
    let images = art::textures(client, &names)?;
    let images: Option<Vec<_>> = images.into_iter().map(|png| decode(png, svg)).collect();
    let images = images?;
    let find = |name: &str| names.binary_search(&name).ok().map(|i| &images[i]);
    let overlay = find(OVERLAY)?;
    let face = |block: usize, side: usize| {
        let image = find(BLOCKS[block][side])?;
        let mut out = [[0.; 3]; TEXELS * TEXELS];
        for (i, out) in out.iter_mut().enumerate() {
            let leaf = block == 0 && (side == 0 || overlay[i][3] > 0.);
            let from = if leaf && side > 0 {
                overlay[i]
            } else {
                image[i]
            };
            for q in 0..3 {
                out[q] = from[q] * if leaf { GRASS[q] / 255. } else { 1. };
            }
        }
        Some(out)
    };
    let blocks = 0..BLOCKS.len();
    let blocks = blocks.map(|block| Some([face(block, 0)?, face(block, 1)?, face(block, 2)?]));
    blocks.collect()
}

/// Drawn without the game, in grays.
fn plain() -> Faces {
    let block = |(i, base): (usize, f32)| {
        [0, 1, 2].map(|side| {
            let mut face = [[0.; 3]; TEXELS * TEXELS];
            for (at, texel) in face.iter_mut().enumerate() {
                let grain = noise(at % TEXELS / 2, at / TEXELS / 2, i * 3 + side);
                *texel = [base + (grain - 0.5) * 26.; 3];
            }
            face
        })
    };
    let shades = [168., 112., 146., 96., 184., 128.];
    shades.into_iter().enumerate().map(block).collect()
}

fn noise(u: usize, v: usize, face: usize) -> f32 {
    let mut x = (u * 73 + v * 1151 + face * 21001 + 7) as u32;
    for _ in 0..3 {
        x ^= x >> 15;
        x = x.wrapping_mul(0x2c1b_3c6d);
        x ^= x >> 12;
    }
    x as f32 / 4_294_967_296.
}

fn ease(t: f32) -> f32 {
    match t < 0.5 {
        true => 4. * t * t * t,
        false => 1. - (2. - 2. * t).powi(3) / 2.,
    }
}

/// The block after `ms`, one color for each texel of the picture.
fn draw(faces: &Faces, ms: f32) -> Vec<Option<u32>> {
    let step = (ms / (TURN + REST)) as usize;
    // The block at rest is the next one before it turns.
    let (step, t) = match ms % (TURN + REST) / TURN {
        t if t < 1. => (step, t),
        _ => (step + 1, 0.),
    };
    let from = &faces[step % faces.len()];
    let to = &faces[(step + 1) % faces.len()];
    let (side, n) = (SIDE as f32, TEXELS as f32);
    let angle = FRAC_PI_4 + ease(t) * FRAC_PI_2;
    let (sin, cos) = angle.sin_cos();
    let wide = side / SQRT_2;
    let hop = ((PI * t).sin() * side / 8.).round();
    let top = HEIGHT as f32 - side + side / 4. - hop;
    let mix = t * 1.3 - 0.15;
    let texel = |side: usize, face: usize, u: f32, v: f32, light: f32| {
        let clamp = |x: f32| x.floor().clamp(0., n - 1.) as usize;
        let (u, v) = (clamp(u), clamp(v));
        let start = if side > 0 {
            0.45 + 0.3 * v as f32 / n
        } else {
            0.2
        };
        let when = start + (noise(u, v, face) - 0.5) * 0.4;
        let spark = (mix - when).abs() < 0.05;
        let block = if mix > when { to } else { from };
        // The top of the next block arrives a quarter turned, so it rests like the others.
        let at = match side == 0 && mix > when {
            true => u * TEXELS + TEXELS - 1 - v,
            false => v * TEXELS + u,
        };
        let mut rgb = block[side][at];
        for q in 0..3 {
            let lit = if spark {
                rgb[q] * 0.35 + SPARK[q] * 0.65
            } else {
                rgb[q]
            };
            rgb[q] = (lit * light).clamp(0., 255.);
        }
        Some((rgb[0] as u32) << 16 | (rgb[1] as u32) << 8 | rgb[2] as u32)
    };
    let mut out = Vec::with_capacity(WIDTH * HEIGHT);
    for at in 0..WIDTH * HEIGHT {
        let (x, y) = ((at % WIDTH) as f32 + 0.5, (at / WIDTH) as f32 + 0.5);
        let (sx, sy) = ((x - WIDTH as f32 / 2.) / wide, (y - top) / wide * 2.);
        let (px, pz) = (sx * cos + sy * sin, -sx * sin + sy * cos);
        if px.abs() < 0.5 && pz.abs() < 0.5 {
            out.push(texel(0, 0, (px + 0.5) * n, (pz + 0.5) * n, 1.));
            continue;
        }
        out.push((0..4).find_map(|face| {
            let b = angle + face as f32 * FRAC_PI_2;
            let (nx, ny) = (-b.sin(), b.cos());
            let along = (sx - nx / 2.) / ny;
            if ny < 0.02 || along.abs() > 0.5 {
                return None;
            }
            let v = (y - top - (ny / 2. - along * nx) * wide / 2.) / n;
            let side = if nx < 0. { 1 } else { 2 };
            let light = 0.7 - 0.1414 * nx;
            (0. ..1.)
                .contains(&v)
                .then(|| texel(side, face, (along + 0.5) * n, v * n, light))?
        }));
    }
    out
}

pub(super) struct Loader {
    faces: Option<Arc<Faces>>,
    /// The faces come from the game.
    real: bool,
    reading: Option<Task<()>>,
    since: Instant,
    drawn: Option<Instant>,
    tick: Option<Task<()>>,
    #[cfg(test)]
    pub frames: usize,
}

impl Loader {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_visibility(window, |_, _, _, cx| cx.notify())
            .detach();
        Self {
            faces: None,
            real: false,
            reading: None,
            since: Instant::now(),
            drawn: None,
            tick: None,
            #[cfg(test)]
            frames: 0,
        }
    }

    /// A client may have arrived since the last wait.
    fn read(&mut self, cx: &mut Context<Self>) {
        if self.real || self.reading.is_some() {
            return;
        }
        let root = cx.try_global::<ArtRoot>().map(|root| root.0.clone());
        let svg = cx.svg_renderer();
        let found = cx.background_executor().spawn(async move {
            let clients = root.map(|root| art::clients(&root)).unwrap_or_default();
            clients.iter().find_map(|client| from_client(client, &svg))
        });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                this.real = found.is_some();
                this.faces = Some(Arc::new(found.unwrap_or_else(plain)));
                this.since = Instant::now();
                cx.notify();
            });
        }));
    }
}

impl Render for Loader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let new = |last: Instant| now - last > FRAME * 10;
        if self.drawn.is_none_or(new) {
            self.since = now;
            self.read(cx);
        }
        self.drawn = Some(now);
        #[cfg(test)]
        {
            self.frames += 1;
        }
        let still = cx.reduce_motion();
        // Nothing asks for the next frame once the block leaves the screen.
        if !still && window.is_visible() && self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(FRAME).await;
                let _ = this.update(cx, |this, cx| {
                    this.tick = None;
                    cx.notify();
                });
            }));
        }
        let ms = if still {
            0.
        } else {
            (now - self.since).as_secs_f32() * 1000.
        };
        let texels = self.faces.as_ref().map(|faces| draw(faces, ms));
        // Each texel is a whole number of pixels of the screen.
        let scale = window.scale_factor();
        let texel = px((2. * scale).round().max(1.) / scale);
        canvas(
            |_, _, _| (),
            move |area, _, window, _| {
                for (y, line) in texels.iter().flat_map(|all| all.chunks(WIDTH)).enumerate() {
                    let mut x = 0;
                    for run in line.chunk_by(|a, b| a == b) {
                        if let Some(color) = run[0] {
                            let at = area.origin + point(texel * x as f32, texel * y as f32);
                            let run = size(texel * run.len() as f32, texel);
                            window.paint_quad(fill(bounds(at, run), rgb(color)));
                        }
                        x += run.len();
                    }
                }
            },
        )
        .w(texel * WIDTH as f32)
        .h(texel * HEIGHT as f32)
        .flex_shrink_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_moves_and_rests() {
        let faces = plain();
        let still = draw(&faces, TURN + 10.);
        assert_eq!(still.len(), WIDTH * HEIGHT);
        assert!(still == draw(&faces, TURN + REST - 1.));
        assert!(still == draw(&faces, TURN + REST));
        // It lands without a jump.
        let last = draw(&faces, TURN - 0.001);
        let moved = still.iter().zip(&last).filter(|(a, b)| a != b).count();
        assert!(moved < 40, "{moved} texels jump");
        assert!(still != draw(&faces, TURN / 2.));
        // The whole block fits, also at the top of the hop.
        for ms in (0..5400).step_by(20) {
            let filled = draw(&faces, ms as f32).iter().flatten().count();
            assert!(filled > 600, "{filled} texels after {ms} ms");
        }
    }
}
