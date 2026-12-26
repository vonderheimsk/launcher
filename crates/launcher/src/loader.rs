//! The blocks of the game: at rest for each place, and one that turns and becomes the next
//! for waits without a known progress.
use crate::islands::{self, Style};
use gpui::{
    App, Bounds, Context, Corners, EventEmitter, Hsla, Image, ImageFormat, IntoElement, Render,
    RenderImage, SvgRenderer, Task, Window, bounds, canvas, div, fill, point, prelude::*, px, rgb,
    size,
};
use launcher_core::places::Place;
use launcher_platform::art;
use std::{
    cell::RefCell,
    collections::HashMap,
    f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, SQRT_2},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// Where the launcher keeps the clients it downloaded.
pub(super) struct ArtRoot(pub PathBuf);

impl gpui::Global for ArtRoot {}

const SIDE: usize = 32;
const TEXELS: usize = 16;
const TURN: f32 = 620.;
const REST: f32 = 280.;
const FRAME: Duration = Duration::from_millis(33);
const SPARK: [f32; 3] = [255., 194., 75.];
const GRASS: [f32; 3] = [145., 189., 89.];

/// Top, left and right of each block. The first ones turn while something waits.
const BLOCKS: [[&str; 3]; 9] = [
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
    ["netherrack"; 3],
    ["sandstone_top", "sandstone", "sandstone"],
    ["snow", "grass_block_snow", "grass_block_snow"],
];
const WAITING: usize = 6;
const OVERLAY: &str = "grass_block_side_overlay";

/// The block of a place.
fn of(place: Place) -> usize {
    match place {
        Place::Lake => 0,
        Place::Workshop => 1,
        Place::Cherry => 5,
        Place::Nether => 6,
        Place::Desert => 7,
        Place::Igloo => 8,
    }
}

/// Width and height of the picture of a block of `side`.
fn area(side: usize) -> (usize, usize) {
    (side + 2, side + side / 8 + 1)
}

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
    let paths: Vec<_> = names
        .iter()
        .map(|name| vec![format!("block/{name}")])
        .collect();
    let images = art::textures(client, &paths)?;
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
    Some(with_dark(blocks.collect::<Option<_>>()?))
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
    let shades = [168., 112., 146., 96., 184., 128., 104., 176., 200.];
    with_dark(shades.into_iter().enumerate().map(block).collect())
}

/// The same blocks again, without color.
fn with_dark(mut faces: Faces) -> Faces {
    let dark = |[r, g, b]: [f32; 3]| [(r * 0.2126 + g * 0.7152 + b * 0.0722) * 0.7; 3];
    let off: Faces = faces.iter().map(|b| b.map(|face| face.map(dark))).collect();
    faces.extend(off);
    faces
}

pub(super) fn noise(u: usize, v: usize, face: usize) -> f32 {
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
fn draw(faces: &[[Face; 3]], ms: f32, size: usize) -> Vec<Option<u32>> {
    let (width, height) = area(size);
    let step = (ms / (TURN + REST)) as usize;
    // The block at rest is the next one before it turns.
    let (step, t) = match ms % (TURN + REST) / TURN {
        t if t < 1. => (step, t),
        _ => (step + 1, 0.),
    };
    let from = &faces[step % faces.len()];
    let to = &faces[(step + 1) % faces.len()];
    let (side, n) = (size as f32, TEXELS as f32);
    let angle = FRAC_PI_4 + ease(t) * FRAC_PI_2;
    let (sin, cos) = angle.sin_cos();
    let wide = side / SQRT_2;
    let hop = ((PI * t).sin() * side / 8.).round();
    let top = height as f32 - side + side / 4. - hop;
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
    let mut out = Vec::with_capacity(width * height);
    for at in 0..width * height {
        let (x, y) = ((at % width) as f32 + 0.5, (at / width) as f32 + 0.5);
        let (sx, sy) = ((x - width as f32 / 2.) / wide, (y - top) / wide * 2.);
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
            let v = (y - top - (ny / 2. - along * nx) * wide / 2.) / (side / 2.);
            let side = if nx < 0. { 1 } else { 2 };
            let light = 0.7 - 0.1414 * nx;
            (0. ..1.)
                .contains(&v)
                .then(|| texel(side, face, (along + 0.5) * n, v * n, light))?
        }));
    }
    out
}

/// A block at rest, each texel as an average of four.
fn rest(faces: &Faces, block: usize, size: usize) -> Vec<[u8; 4]> {
    let ms = (block % faces.len()) as f32 * (TURN + REST);
    let fine = draw(faces, ms, size * 2);
    let ((wide, _), (width, height)) = (area(size * 2), area(size));
    // The finer picture is two texels narrower than twice the width.
    let shift = (width * 2 - wide) / 2;
    let texel = |at: usize| {
        let (x, y) = (at % width * 2, at / width * 2);
        let near = [(0, 0), (1, 0), (0, 1), (1, 1)].into_iter();
        let near = near.filter_map(|(i, j)| {
            let x = (x + i).checked_sub(shift).filter(|x| *x < wide)?;
            fine.get((y + j) * wide + x).copied().flatten()
        });
        let near: Vec<_> = near.collect();
        let count = near.len() as u32;
        let mean = |shift: u32| near.iter().map(|c| c >> shift & 255).sum::<u32>() / count;
        match count {
            0 => [0; 4],
            _ => [mean(16), mean(8), mean(0), count * 255 / 4].map(|v| v as u8),
        }
    };
    (0..width * height).map(texel).collect()
}

/// Without the empty rows, and with the parity of `room`, so it centers on whole texels.
fn crop(texels: Vec<[u8; 4]>, width: usize, room: usize) -> Vec<[u8; 4]> {
    let empty = |row: &&[[u8; 4]]| row.iter().all(|texel| texel[3] == 0);
    let above = texels.chunks(width).take_while(empty).count();
    let below = texels.chunks(width).rev().take_while(empty).count();
    let end = texels.len().saturating_sub(below * width);
    let mut kept = texels.get(above * width..end).unwrap_or_default().to_vec();
    if (kept.len() / width + room) % 2 == 1 {
        kept.resize(kept.len() + width, [0; 4]);
    }
    kept
}

/// Paints the texels as runs of one color.
fn picture(texels: Arc<Vec<Option<Hsla>>>, width: usize, texel: gpui::Pixels) -> impl IntoElement {
    let height = texels.len() / width;
    canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            for (y, line) in texels.chunks(width).enumerate() {
                let mut x = 0;
                for run in line.chunk_by(|a, b| a == b) {
                    if let Some(color) = run[0] {
                        let at = area.origin + point(texel * x as f32, texel * y as f32);
                        let run = size(texel * run.len() as f32, texel);
                        window.paint_quad(fill(bounds(at, run), color));
                    }
                    x += run.len();
                }
            }
        },
    )
    .w(texel * width as f32)
    .h(texel * height as f32)
    .flex_shrink_0()
}

/// The faces were read again.
pub(super) struct Read;

impl EventEmitter<Read> for Loader {}

pub(super) struct Loader {
    size: usize,
    /// Points for each texel.
    texel: f32,
    /// By block and size, and whether it is whole.
    resting: RefCell<HashMap<(usize, usize, bool), Arc<RenderImage>>>,
    faces: Option<Arc<Faces>>,
    /// The faces come from the game.
    real: bool,
    reading: Option<Task<()>>,
    looked: Option<Instant>,
    since: Instant,
    drawn: Option<Instant>,
    tick: Option<Task<()>>,
    #[cfg(test)]
    pub frames: usize,
}

impl Loader {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::sized(SIDE, 2., window, cx)
    }

    pub fn sized(size: usize, texel: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_visibility(window, |_, _, _, cx| cx.notify())
            .detach();
        Self {
            size,
            texel,
            resting: RefCell::default(),
            faces: None,
            real: false,
            reading: None,
            looked: None,
            since: Instant::now(),
            drawn: None,
            tick: None,
            #[cfg(test)]
            frames: 0,
        }
    }

    /// A client may have arrived since the last wait.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        if self.real || self.reading.is_some() {
            return;
        }
        let passed = self.looked.map(|last| last.elapsed());
        if let Some(wait) = passed.and_then(|passed| islands::AGAIN.checked_sub(passed)) {
            self.reading = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    this.reading = None;
                    this.read(cx);
                });
            }));
            return;
        }
        self.looked = Some(Instant::now());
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
                if found.is_none() && this.faces.is_some() {
                    return;
                }
                this.real = found.is_some();
                this.faces = Some(Arc::new(found.unwrap_or_else(plain)));
                this.since = Instant::now();
                for (_, image) in this.resting.take() {
                    cx.drop_image(image, None);
                }
                cx.emit(Read);
                cx.notify();
            });
        }));
    }
}

impl Loader {
    /// The second half has the same blocks without color.
    fn at(&self, block: usize, style: Style) -> usize {
        let half = self.faces.as_ref().map_or(0, |faces| faces.len() / 2);
        block + if style.off() { half } else { 0 }
    }

    /// The block of an instance at rest, in a square of `side` points.
    pub fn block(
        &self,
        style: Style,
        side: f32,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let scale = window.scale_factor();
        let room = (side * scale).round() as usize;
        let size = ((side - 3.) * scale * 0.94).round() as usize;
        let size = size - (room + size) % 2;
        let image = self.faces.as_ref().map(|faces| {
            let mut resting = self.resting.borrow_mut();
            let block = self.at(of(style.place()), style);
            let made = resting.entry((block, size, self.real || style.built >= 1000));
            let make = || {
                let (width, texels) = match self.real {
                    true => {
                        let width = area(size).0;
                        let texels = crop(rest(faces, block, size), width, room);
                        (width, texels.as_flattened().to_vec())
                    }
                    false => (size, islands::small(style, size)),
                };
                let height = texels.len() / width / 4;
                islands::picture(width as u32, height as u32, &texels, &cx.svg_renderer())
            };
            made.or_insert_with(make).clone()
        });
        let paint = |image: Arc<RenderImage>| {
            let area = image.size(0).map(|side| px(i32::from(side) as f32 / scale));
            canvas(
                |_, _, _| (),
                move |at: Bounds<_>, _, window, _| {
                    let _ = window.paint_image(at, at, Corners::default(), image, 0, false);
                },
            )
            .w(area.width)
            .h(area.height)
            .flex_shrink_0()
        };
        div()
            .size(px(side))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .children(image.map(paint))
    }

    /// The side of the block of an instance, for the bar.
    pub fn side(&self, style: Style) -> Option<Side> {
        Some(Side(self.faces.clone()?, self.at(of(style.place()), style)))
    }
}

pub(super) struct Side(Arc<Faces>, usize);

impl Side {
    pub fn texels(&self) -> &[[f32; 3]] {
        &self.0[self.1][1]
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
        let texels = self.faces.as_ref().map(|faces| {
            let colors = draw(&faces[..WAITING], ms, self.size).into_iter();
            Arc::new(colors.map(|c| c.map(|c| rgb(c).into())).collect::<Vec<_>>())
        });
        // Each texel is a whole number of pixels of the screen.
        let scale = window.scale_factor();
        let texel = px((self.texel * scale).round().max(1.) / scale);
        let (width, height) = area(self.size);
        div()
            .w(texel * width as f32)
            .h(texel * height as f32)
            .flex_shrink_0()
            .children(texels.map(|texels| picture(texels, width, texel)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_moves_and_rests() {
        let faces = plain();
        let (width, height) = area(SIDE);
        let still = draw(&faces, TURN + 10., SIDE);
        assert_eq!(still.len(), width * height);
        assert!(still == draw(&faces, TURN + REST - 1., SIDE));
        assert!(still == draw(&faces, TURN + REST, SIDE));
        // It lands without a jump.
        let last = draw(&faces, TURN - 0.001, SIDE);
        let moved = still.iter().zip(&last).filter(|(a, b)| a != b).count();
        assert!(moved < 40, "{moved} texels jump");
        assert!(still != draw(&faces, TURN / 2., SIDE));
        // The whole block fits, also at the top of the hop.
        for ms in (0..5400).step_by(20) {
            let filled = draw(&faces, ms as f32, SIDE).iter().flatten().count();
            assert!(filled > 600, "{filled} texels after {ms} ms");
        }
    }

    #[test]
    fn each_block_rests_at_every_size() {
        let faces = plain();
        for size in [16, 20, 24, 28, 42] {
            let (width, height) = area(size);
            let blocks: Vec<_> = (0..faces.len()).map(|b| rest(&faces, b, size)).collect();
            assert!(blocks.iter().all(|b| b.len() == width * height));
            let count = |texels: &[[u8; 4]]| texels.iter().filter(|t| t[3] > 0).count();
            let filled = count(&blocks[0]);
            assert!(filled > size * size / 2, "{filled} texels of {size}");
            assert!(blocks[0] != blocks[1]);
            for room in [size + 3, size + 4] {
                let kept = crop(blocks[0].clone(), width, room);
                assert_eq!((kept.len() / width + room) % 2, 0);
                assert!(count(&kept[..width]) > 0);
                assert_eq!(count(&kept), filled);
            }
        }
    }
}
