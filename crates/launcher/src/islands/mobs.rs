//! The animals, from the textures and the proportions of the game.
use super::art::Tex;
use std::f64::consts::PI;

pub(super) const TURN: f64 = PI / 16.;

type Uv = [[i32; 4]; 5];

struct Part {
    name: &'static str,
    /// forward, right and up: from, to
    b: [f64; 6],
    swing: f64,
}

pub(super) struct Shape {
    pub(super) tex: &'static str,
    neck: f64,
    swing: f64,
    parts: &'static [Part],
    uv: fn(&str) -> Uv,
}

const fn p(name: &'static str, b: [f64; 6], swing: f64) -> Part {
    Part { name, b, swing }
}

pub(super) static PIG: Shape = Shape {
    tex: "pig",
    neck: 6.,
    swing: 0.6,
    parts: &[
        p("body", [-8., 8., -5., 5., 6., 14.], 0.),
        p("head", [6., 14., -4., 4., 8., 16.], 0.),
        p("snout", [14., 15., -2., 2., 9., 12.], 0.),
        p("leg", [3., 7., 1., 5., 0., 6.], 1.),
        p("leg", [3., 7., -5., -1., 0., 6.], -1.),
        p("leg", [-9., -5., 1., 5., 0., 6.], -1.),
        p("leg", [-9., -5., -5., -1., 0., 6.], 1.),
    ],
    uv: |n| match n {
        "head" => [
            [8, 0, 8, 8],
            [0, 8, 8, 8],
            [8, 8, 8, 8],
            [16, 8, 8, 8],
            [24, 8, 8, 8],
        ],
        "snout" => [
            [17, 16, 4, 1],
            [16, 17, 1, 3],
            [17, 17, 4, 3],
            [21, 17, 1, 3],
            [17, 17, 4, 3],
        ],
        "leg" => [
            [4, 16, 4, 4],
            [0, 20, 4, 6],
            [4, 20, 4, 6],
            [8, 20, 4, 6],
            [12, 20, 4, 6],
        ],
        _ => [
            [54, 16, 10, 16],
            [28, 16, 8, 16],
            [36, 8, 10, 8],
            [46, 16, 8, 16],
            [46, 8, 10, 8],
        ],
    },
};

pub(super) static COW: Shape = Shape {
    tex: "cow",
    neck: 8.,
    swing: 0.4,
    parts: &[
        p("body", [-10., 8., -6., 6., 12., 22.], 0.),
        p("head", [8., 14., -4., 4., 16., 24.], 0.),
        p("horn", [11., 12., 4., 5., 22., 25.], 0.),
        p("horn", [11., 12., -5., -4., 22., 25.], 0.),
        p("leg", [4., 8., 2., 6., 0., 12.], 1.),
        p("leg", [4., 8., -6., -2., 0., 12.], -1.),
        p("leg", [-9., -5., 2., 6., 0., 12.], -1.),
        p("leg", [-9., -5., -6., -2., 0., 12.], 1.),
    ],
    uv: |n| match n {
        "head" => [
            [6, 0, 8, 6],
            [0, 6, 6, 8],
            [6, 6, 8, 8],
            [14, 6, 6, 8],
            [20, 6, 8, 8],
        ],
        "horn" => [
            [23, 0, 1, 1],
            [22, 1, 1, 3],
            [23, 1, 1, 3],
            [24, 1, 1, 3],
            [25, 1, 1, 3],
        ],
        "leg" => [
            [4, 16, 4, 4],
            [0, 20, 4, 12],
            [4, 20, 4, 12],
            [8, 20, 4, 12],
            [12, 20, 4, 12],
        ],
        _ => [
            [50, 14, 12, 18],
            [18, 14, 10, 18],
            [28, 4, 12, 10],
            [40, 14, 10, 18],
            [40, 4, 12, 10],
        ],
    },
};

#[derive(Clone)]
pub(super) struct Dot {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) dep: f64,
    pub(super) c: [f64; 3],
}

const N: usize = 64;
const BASE: f64 = 44.;

fn clamp8(v: f64) -> f64 {
    v.clamp(0., 255.).round_ties_even()
}

/// One ray per pixel. `yaw` and `look` count steps of a 32nd of a turn, `f` is the step of the walk.
pub(super) fn sprite(m: &Shape, t: &Tex, yaw: i32, look: i32, f: i32) -> Vec<Dot> {
    let mut zs = vec![-9999f64; N * N];
    let mut cs = vec![[0f64; 3]; N * N];
    let gait = (f as f64 * PI / 8.).sin() * m.swing;
    for part in m.parts {
        let [f0, f1, l0, l1, z0, z1] = part.b;
        let (s, top) = (part.swing, z1);
        let head = matches!(part.name, "head" | "snout" | "horn");
        let yb = yaw as f64 * TURN;
        let yh = if head { look as f64 * TURN } else { 0. };
        let (cb, sb, ch, sh) = (yb.cos(), yb.sin(), yh.cos(), yh.sin());
        let (cg, sg) = ((gait * s).cos(), (gait * s).sin());
        let hip = (f0 + f1) / 2.;
        let (lo, hi) = ([f0, l0, z0], [f1, l1, z1]);
        let (cw, sw) = ((yb + yh).cos(), (yb + yh).sin());
        let local = |a: f64, b: f64, c: f64, at: f64| -> [f64; 3] {
            let (mut u, mut v, mut w) = (a * cb + b * sb, b * cb - a * sb, c);
            if head {
                u -= m.neck * at;
                (u, v) = (u * ch + v * sh, v * ch - u * sh);
                u += m.neck * at;
            }
            if s != 0. {
                u -= hip * at;
                w -= top * at;
                (u, w) = (u * cg - w * sg, u * sg + w * cg);
                u += hip * at;
                w += top * at;
            }
            [u, v, w]
        };
        let dir = local(1., 1., 1., 0.);
        let [ut, ur, uf, ul, uk] = (m.uv)(part.name);
        // Only the pixels that the box can reach
        let (mut x0, mut x1, mut y0, mut y1) = (N as f64, 0f64, N as f64, 0f64);
        for c in 0..8 {
            let [mut u, mut v, mut w] =
                [0, 1, 2].map(|q| if c >> q & 1 == 1 { hi[q] } else { lo[q] });
            if s != 0. {
                (u, w) = (u - hip, w - top);
                (u, w) = (u * cg + w * sg + hip, w * cg - u * sg + top);
            }
            if head {
                u -= m.neck;
                (u, v) = (u * ch - v * sh + m.neck, u * sh + v * ch);
            }
            let (a, b) = (u * cb - v * sb, u * sb + v * cb);
            let (x, y) = (a - b + 32., (a + b) / 2. - w + BASE);
            (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
        }
        let span = |a: f64, b: f64| (a - 1.).max(0.) as usize..((b + 2.).max(0.) as usize).min(N);
        for i in span(y0, y1).flat_map(|j| span(x0, x1).map(move |e| j * N + e)) {
            let x = (i % N) as f64 - 32. + 0.5;
            let y = (i / N) as f64 - BASE + 0.5;
            let o = local(y + x / 2., y - x / 2., 0., 1.);
            let (mut near, mut far, mut ax) = (-1e9f64, 1e9f64, 0);
            for q in 0..3 {
                let d = if dir[q] == 0. { 1e-9 } else { dir[q] };
                let (a, b) = ((lo[q] - o[q]) / d, (hi[q] - o[q]) / d);
                near = near.max(a.min(b));
                if a.max(b) < far {
                    far = a.max(b);
                    ax = q;
                }
            }
            let dep = 2. * y + 3. * far;
            if near >= far || dep < zs[i] {
                continue;
            }
            let at = |q: usize| {
                ((o[q] + dir[q] * far - lo[q]).floor()).clamp(0., hi[q] - lo[q] - 1.) as i32
            };
            let (ff, l, u0) = (at(0), at(1), at(2));
            let df = (f1 - f0) as i32 - 1;
            let dl = (l1 - l0) as i32 - 1;
            let v = (z1 - z0) as i32 - 1 - u0;
            let plus = dir[ax] > 0.;
            let body = part.name == "body";
            let (r, u, w) = match (ax, plus) {
                (2, _) if body => (ut, l, df - ff),
                (2, _) => (ut, dl - l, ff),
                (0, true) => (uf, dl - l, v),
                (0, false) => (uk, l, v),
                (_, true) if body => (ur, v, df - ff),
                (_, false) if body => (ul, ul[2] - 1 - v, df - ff),
                (_, true) => (ur, ff, v),
                (_, false) => (ul, df - ff, v),
            };
            let k = (((r[1] + w) * t.w + r[0] + u) * 4) as usize;
            if t.d[k + 3] < 100 {
                continue;
            }
            let na = if ax == 1 { sw } else { cw };
            let shade = if ax == 2 || t.d[k + 3] < 255 {
                1.
            } else {
                0.6 * na * na + 0.8 * (1. - na * na)
            };
            zs[i] = dep;
            for q in 0..3 {
                cs[i][q] = clamp8(t.d[k + q] as f64 * shade);
            }
        }
    }
    (0..N * N)
        .filter(|&i| zs[i] > -9999.)
        .map(|i| Dot {
            x: (i % N) as i32 - 32,
            y: (i / N) as i32 - BASE as i32,
            dep: (zs[i] + 0.5).floor(),
            c: cs[i],
        })
        .collect()
}
