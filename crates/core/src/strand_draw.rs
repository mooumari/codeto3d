//! Draws strands (hair, fur, grass) in the previews, over what the field or
//! mesh renderer drew.
//!
//! Strands are much thinner than a pixel, so each is drawn as a soft line:
//! small dots every half pixel along it, each spread over the four pixels
//! around it by how much of the pixel the strand covers. A pixel's strands
//! cover it as random lines do (light gets through the gaps), and its color
//! is mostly that of the front strands. Hidden behind the body, a strand is
//! not drawn.
//!
//! Shadows make hair read as a volume, not a flat paint: a picture of the
//! strands as the key light sees them, in layers by depth, says how many
//! strands lie between the light and each point (deep opacity maps, Yuksel
//! and Keyser 2008); the body's own shadow comes from the renderer.

use glam::Vec3;

use crate::light;
use crate::render::{Cam, StrandSet};

/// Depth layers in the light's picture, each twice as deep as the last.
const LAYERS: usize = 4;
/// Cells across the light's picture, at most.
const LIGHT_CELLS: usize = 320;

/// What the key light sees of the strands: per cell, where the first strand
/// is, and how much strand lies in each layer behind it.
struct DeepMap {
    right: Vec3,
    up: Vec3,
    dir: Vec3,
    lo: (f32, f32),
    cell: f32,
    n: usize,
    first: Vec<f32>,
    /// Strand cover (1: the cell's area once) per layer, LAYERS per cell.
    mass: Vec<f32>,
    /// The first layer's depth (the next ones double).
    layer: f32,
}

impl DeepMap {
    fn new(sets: &[StrandSet], toward_light: Vec3) -> Option<DeepMap> {
        let dir = -toward_light;
        let a = if dir.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let right = a.cross(dir).normalize();
        let up = dir.cross(right);
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        let mut width = 0.0f64;
        let mut count = 0usize;
        for s in sets {
            for p in &s.points {
                let (x, y) = (p.dot(right), p.dot(up));
                lo = (lo.0.min(x), lo.1.min(y));
                hi = (hi.0.max(x), hi.1.max(y));
            }
            width += s.widths.iter().map(|&w| w as f64).sum::<f64>();
            count += s.widths.len();
        }
        if count == 0 || lo.0 > hi.0 {
            return None;
        }
        let width = (width / count as f64) as f32;
        let n = LIGHT_CELLS;
        let cell = ((hi.0 - lo.0).max(hi.1 - lo.1) / (n - 4) as f32).max(1e-7);
        let lo = (lo.0 - cell * 2.0, lo.1 - cell * 2.0);
        // Hair is a few millimeters of strands deep before light is mostly gone.
        let layer = (cell * 1.5).max(width * 12.0);
        let mut m = DeepMap { right, up, dir, lo, cell, n, first: vec![f32::INFINITY; n * n], mass: vec![0.0; n * n * LAYERS], layer };
        // Points along each piece of strand, about a cell apart.
        let walk = |m: &DeepMap, f: &mut dyn FnMut(usize, f32, f32)| {
            for s in sets {
                let k = s.count();
                for i in 0..k {
                    for j in 0..s.per - 1 {
                        let (a, b) = (s.points[i * s.per + j], s.points[i * s.per + j + 1]);
                        let w = (s.widths[i * s.per + j] + s.widths[i * s.per + j + 1]) * 0.5;
                        let len = a.distance(b);
                        let steps = ((len / m.cell).ceil() as usize).clamp(1, 64);
                        for q in 0..steps {
                            let p = a.lerp(b, (q as f32 + 0.5) / steps as f32);
                            if let Some(c) = m.cell_of(p) {
                                // The share of the cell this bit of strand covers.
                                f(c, p.dot(m.dir), w * len / steps as f32 / (m.cell * m.cell));
                            }
                        }
                    }
                }
            }
        };
        let mut first = std::mem::take(&mut m.first);
        walk(&m, &mut |c, z, _| first[c] = first[c].min(z));
        m.first = first;
        let mut mass = std::mem::take(&mut m.mass);
        walk(&m, &mut |c, z, a| {
            let k = m.layer_of(z - m.first[c]);
            mass[c * LAYERS + k] += a;
        });
        m.mass = mass;
        Some(m)
    }

    fn cell_of(&self, p: Vec3) -> Option<usize> {
        let x = ((p.dot(self.right) - self.lo.0) / self.cell).floor();
        let y = ((p.dot(self.up) - self.lo.1) / self.cell).floor();
        if x < 0.0 || y < 0.0 || x >= self.n as f32 || y >= self.n as f32 {
            return None;
        }
        Some(y as usize * self.n + x as usize)
    }

    /// Which layer a depth behind the first strand falls in.
    fn layer_of(&self, behind: f32) -> usize {
        let mut edge = self.layer;
        for k in 0..LAYERS - 1 {
            if behind < edge {
                return k;
            }
            edge *= 2.0;
        }
        LAYERS - 1
    }

    /// How much key light gets through the strands to `p` (1 all, 0 none),
    /// soft over the 4 cells around.
    fn light(&self, p: Vec3) -> f32 {
        let fx = (p.dot(self.right) - self.lo.0) / self.cell - 0.5;
        let fy = (p.dot(self.up) - self.lo.1) / self.cell - 0.5;
        let z = p.dot(self.dir);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let mut sum = 0.0;
        for (dx, dy, w) in [(0, 0, (1.0 - tx) * (1.0 - ty)), (1, 0, tx * (1.0 - ty)), (0, 1, (1.0 - tx) * ty), (1, 1, tx * ty)] {
            let (x, y) = (x0 as i64 + dx, y0 as i64 + dy);
            if x < 0 || y < 0 || x >= self.n as i64 || y >= self.n as i64 {
                sum += w;
                continue;
            }
            let c = y as usize * self.n + x as usize;
            let behind = z - self.first[c];
            if !behind.is_finite() || behind <= 0.0 {
                sum += w;
                continue;
            }
            // The layers wholly in front, and the share of the one it is in.
            let mut cover = 0.0;
            let (mut from, mut to) = (0.0, self.layer);
            for k in 0..LAYERS {
                let m = self.mass[c * LAYERS + k];
                if behind >= to && k < LAYERS - 1 {
                    cover += m;
                } else {
                    cover += m * ((behind - from) / (to - from)).clamp(0.0, 1.0);
                    break;
                }
                from = to;
                to *= 2.0;
            }
            sum += w * (-cover).exp();
        }
        sum
    }
}

/// A strand point, ready to draw: on screen (pixels, depth) and its color.
#[derive(Clone, Copy)]
struct Dot {
    x: f32,
    y: f32,
    z: f32,
    color: Vec3,
    width: f32,
}

/// Draws the strands over `img` (linear colors, already tone mapped, as the
/// renderers keep them before writing the picture). `depth`: the view depth
/// of the body at each pixel (infinite where none). `body_light(p)`: how much
/// key light the body lets reach `p` (1 lit, 0 in its shadow).
pub(crate) fn draw(img: &mut [Vec3], depth: &[f32], cam: &Cam, size: usize, sets: &[StrandSet], body_light: &(dyn Fn(Vec3) -> f32 + Sync)) {
    if sets.iter().all(|s| s.points.is_empty()) {
        return;
    }
    let frame = cam.frame();
    light::warm();
    let deep = DeepMap::new(sets, frame.key());
    let s = size as f32;
    let project = |p: Vec3| -> Option<(f32, f32, f32)> {
        let d = p - cam.origin;
        let z = d.dot(cam.fwd);
        let (u, v) = if cam.ortho {
            (d.dot(cam.right) / cam.half, d.dot(cam.up) / cam.half)
        } else {
            if z <= 1e-6 {
                return None;
            }
            (d.dot(cam.right) / (z * cam.tan), d.dot(cam.up) / (z * cam.tan))
        };
        Some(((u + 1.0) * 0.5 * s, (1.0 - v) * 0.5 * s, z))
    };
    // How wide one pixel is at view depth z (meters).
    let pixel = |z: f32| if cam.ortho { 2.0 * cam.half / s } else { 2.0 * cam.tan * z.max(1e-6) / s };

    // Every point lit and placed once (each piece of strand blends its ends).
    let mut dots: Vec<Vec<Option<Dot>>> = Vec::with_capacity(sets.len());
    for set in sets {
        let per = set.per;
        let n = set.count();
        let idx: Vec<usize> = (0..n).collect();
        let look = set.hair;
        let root = look.root_color.unwrap_or(set.color);
        let tip = look.tip_color.unwrap_or(set.color);
        let lit_dots = crate::par::par_map(&idx, |&i| {
            let pts = &set.points[i * per..(i + 1) * per];
            let out = set.normals.get(i).copied().unwrap_or(Vec3::Y);
            // Each strand a little lighter or darker than the next.
            let vary = 1.0 + look.variation * (hash01(i as u64 ^ 0x9e37) - 0.5) * 1.4;
            (0..per)
                .map(|j| {
                    let p = pts[j];
                    let (x, y, z) = project(p)?;
                    let t = j as f32 / (per - 1) as f32;
                    let along = if j + 1 < per { pts[j + 1] - pts[j.saturating_sub(1)] } else { pts[j] - pts[j - 1] };
                    let tan = along.normalize_or(out);
                    let base = root.lerp(set.color, smoothstep(0.0, 0.35, t)).lerp(tip, smoothstep(0.5, 1.0, t)) * vary;
                    let eye = if cam.ortho { -cam.fwd } else { (cam.origin - p).normalize_or(-cam.fwd) };
                    let through = deep.as_ref().map_or(1.0, |d| d.light(p));
                    let lit = through * body_light(p);
                    // The room's light reaches into hair less deep down too.
                    let open = 0.3 + 0.7 * through.sqrt();
                    let c = light::hair(base, tan, eye, out, lit, open, set.roughness, look.coat, &frame);
                    Some(Dot { x, y, z, color: light::tone_map(c), width: set.widths[i * per + j] })
                })
                .collect::<Vec<_>>()
        });
        dots.push(lit_dots.into_iter().flatten().collect());
    }

    // Walks every piece of strand in small steps along the screen, calling
    // `f(pixel, depth, cover, color)` for the pixels each step touches.
    let walk = |f: &mut dyn FnMut(usize, f32, f32, Vec3)| {
        for (set, ds) in sets.iter().zip(&dots) {
            let per = set.per;
            for i in 0..set.count() {
                for j in 0..per - 1 {
                    let (Some(a), Some(b)) = (ds[i * per + j], ds[i * per + j + 1]) else { continue };
                    let (dx, dy) = (b.x - a.x, b.y - a.y);
                    let len = (dx * dx + dy * dy).sqrt();
                    if (a.x < -4.0 && b.x < -4.0) || (a.y < -4.0 && b.y < -4.0) || (a.x > s + 4.0 && b.x > s + 4.0) || (a.y > s + 4.0 && b.y > s + 4.0) {
                        continue;
                    }
                    let steps = ((len * 2.0).ceil() as usize).clamp(1, 4096);
                    let step_len = len / steps as f32;
                    // Across the strand (on screen), for strands wider than a pixel.
                    let (nx, ny) = if len > 1e-6 { (-dy / len, dx / len) } else { (1.0, 0.0) };
                    for k in 0..steps {
                        let f_ = (k as f32 + 0.5) / steps as f32;
                        let x = a.x + dx * f_;
                        let y = a.y + dy * f_;
                        let z = a.z + (b.z - a.z) * f_;
                        let w = (a.width + (b.width - a.width) * f_) / pixel(z);
                        let color = a.color.lerp(b.color, f_);
                        let across = w.ceil().max(1.0) as usize;
                        // A strand wider than a pixel covers its pixels fully.
                        let solid = 1.0 + 1.5 * (w - 0.5).clamp(0.0, 1.0);
                        let area = (w / across as f32) * step_len.max(0.25) * solid;
                        for q in 0..across {
                            let o = (q as f32 + 0.5) - across as f32 * 0.5;
                            let (px, py) = (x + nx * o - 0.5, y + ny * o - 0.5);
                            let (x0, y0) = (px.floor(), py.floor());
                            let (tx, ty) = (px - x0, py - y0);
                            for (ox, oy, wgt) in [(0, 0, (1.0 - tx) * (1.0 - ty)), (1, 0, tx * (1.0 - ty)), (0, 1, (1.0 - tx) * ty), (1, 1, tx * ty)] {
                                let (ix, iy) = (x0 as i64 + ox, y0 as i64 + oy);
                                if ix < 0 || iy < 0 || ix >= size as i64 || iy >= size as i64 || wgt <= 0.0 {
                                    continue;
                                }
                                f(iy as usize * size + ix as usize, z, area * wgt, color);
                            }
                        }
                    }
                }
            }
        }
    };
    // Hidden behind the body (a little leeway: a root sits on the skin).
    let shown = |i: usize, z: f32| z <= depth[i] + pixel(z) * 1.5;
    // The front strand at each pixel, then the strands near it count most.
    let mut front = vec![f32::INFINITY; size * size];
    walk(&mut |i, z, _, _| {
        if shown(i, z) && z < front[i] {
            front[i] = z;
        }
    });
    let mean_width = {
        let (sum, n) = sets.iter().fold((0.0f64, 0usize), |a, s| (a.0 + s.widths.iter().map(|&w| w as f64).sum::<f64>(), a.1 + s.widths.len()));
        (sum / n.max(1) as f64) as f32
    };
    let mut cover = vec![0.0f32; size * size];
    let mut color = vec![Vec3::ZERO; size * size];
    let mut weight = vec![0.0f32; size * size];
    walk(&mut |i, z, a, c| {
        if !shown(i, z) {
            return;
        }
        cover[i] += a;
        let reach = (mean_width * 10.0).max(pixel(z) * 2.0);
        let w = a * (-(z - front[i]).max(0.0) / reach).exp();
        color[i] += c * w;
        weight[i] += w;
    });
    for i in 0..size * size {
        if cover[i] <= 0.0 || weight[i] <= 0.0 {
            continue;
        }
        let through = (-cover[i]).exp();
        img[i] = img[i] * through + color[i] / weight[i] * (1.0 - through);
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn hash01(mut z: u64) -> f32 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}
