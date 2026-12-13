//! Shapes that sit on another shape's surface, inside one object.
//!
//! `onSurface` lays a shape on a surface like a sheet over a bumpy bed: the shape
//! is built as if the surface were a flat floor at height 0 (a lace 2 mm up is
//! built at y = 0.002), and every point is lifted by the surface's height under
//! it. `dropOnto` moves a shape straight down (or along another direction) until
//! it touches, optionally turned to stand square on the surface.
//!
//! Both look at the target from above first: a grid of how high its top surface
//! is (a height map), worked out once per target and direction and shared by
//! every shape that sits on it.

use std::sync::atomic::{AtomicU64, Ordering};

use glam::{Vec2, Vec3};

use crate::bounds::Aabb;
use crate::interval::Interval;
use crate::sdf::Sdf;
use crate::tape::{Evaluator, Tape, BATCH};

/// The directions of a height map: `up` (heights), and `e1`, `e2` across it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub up: Vec3,
    pub e1: Vec3,
    pub e2: Vec3,
}

impl Frame {
    /// `down` is the direction things fall (need not be unit length).
    pub fn new(down: Vec3) -> Option<Frame> {
        let up = (-down).normalize_or_zero();
        if up == Vec3::ZERO {
            return None;
        }
        // Across: x and z for the usual straight down.
        let e1 = if up.x.abs() < 0.9 { Vec3::X.reject_from(up).normalize() } else { Vec3::Z.reject_from(up).normalize() };
        let e2 = e1.cross(up);
        Some(Frame { up, e1, e2 })
    }
    pub fn uv(&self, p: Vec3) -> Vec2 {
        Vec2::new(p.dot(self.e1), p.dot(self.e2))
    }
}

/// How high a shape's top surface is, on a grid across it.
pub struct HeightMap {
    id: u64,
    pub frame: Frame,
    g0: Vec2,
    cell: f32,
    nx: usize,
    ny: usize,
    /// Height of the top surface at each spot (filled in from the nearest seen
    /// spot where the grid sees nothing).
    h: Vec<f32>,
    /// Whether each spot saw the surface itself.
    seen: Vec<bool>,
    /// Steepest slope of the heights (rise per meter across), for bounds.
    pub slope_max: f32,
    pub h_min: f32,
    pub h_max: f32,
    /// The lowest and highest spot in each block of `BLOCK` x `BLOCK` spots,
    /// for quick bounds over a big area.
    blocks: Vec<(f32, f32)>,
    bx: usize,
}

/// Spots per side of a block in `HeightMap::blocks`.
const BLOCK: usize = 8;

impl std::fmt::Debug for HeightMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HeightMap#{} ({} x {}, cell {})", self.id, self.nx, self.ny, self.cell)
    }
}

impl PartialEq for HeightMap {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Spots along the longer side of the grid.
const SPOTS: f32 = 120.0;

/// What was measured before, by a hash of what was asked (the target's IR, the
/// direction, the area...): a scene is compiled several times per command
/// (inspect, each object, previews), and measuring a big target takes seconds.
#[derive(Clone)]
pub enum Measured {
    Map(std::sync::Arc<HeightMap>),
    /// A drop: the turn (middle and rotation) if aligned, then the move.
    Drop(Option<(Vec3, glam::Quat)>, Vec3),
    /// A target's shape (compiling a big one takes a while, and several parts
    /// are often put on the same one).
    Shape(std::sync::Arc<crate::sdf::Sdf>),
}

static MEASURED: std::sync::Mutex<Option<std::collections::HashMap<u128, Measured>>> = std::sync::Mutex::new(None);

/// A key for `parts` (hashed, so a big target's text is not kept).
pub fn key(parts: &[&str]) -> u128 {
    use std::hash::{Hash, Hasher};
    let mut a = std::collections::hash_map::DefaultHasher::new();
    let mut b = std::collections::hash_map::DefaultHasher::new();
    0xa5a5u16.hash(&mut b);
    for p in parts {
        p.hash(&mut a);
        p.hash(&mut b);
        b.write_u8(0x17);
    }
    ((a.finish() as u128) << 64) | b.finish() as u128
}

pub fn recall(k: u128) -> Option<Measured> {
    let known = MEASURED.lock().ok().and_then(|g| g.as_ref()?.get(&k).cloned());
    known.or_else(|| kept_drop(k))
}

/// Drops are also kept on disk (they are small, and every command compiles
/// the scene again: ten eyelets dropped onto a shoe took 2 s each time).
#[cfg(not(target_arch = "wasm32"))]
fn drop_file(k: u128) -> Option<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    if std::env::var_os("CODETO3D_NO_CACHE").is_some() {
        return None;
    }
    // The program itself: a new build may measure differently.
    let built = crate::kept::program_hash()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    built.hash(&mut h);
    Some(std::env::temp_dir().join("codeto3d-measured").join(format!("{k:032x}{:016x}", h.finish())))
}

#[cfg(target_arch = "wasm32")]
fn drop_file(_: u128) -> Option<std::path::PathBuf> {
    None
}

/// Numbers kept on disk under `k` (see `keep_numbers`).
pub fn kept_numbers(k: u128) -> Option<Vec<f32>> {
    let b = std::fs::read(drop_file(k)?).ok()?;
    Some(b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
}

/// Keeps a measurement (as numbers) on disk under `k`, for the next command.
pub fn keep_numbers(k: u128, v: &[f32]) {
    let Some(path) = drop_file(k) else { return };
    let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    let Some(dir) = path.parent() else { return };
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::create_dir_all(dir).is_ok() && std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn kept_drop(k: u128) -> Option<Measured> {
    let v = kept_numbers(k)?;
    let m = match v.as_slice() {
        // A height map: marked by a first number no drop has.
        [tag, rest @ ..] if tag.to_bits() == MAP_TAG => Measured::Map(std::sync::Arc::new(HeightMap::from_numbers(rest)?)),
        [mx, my, mz] => Measured::Drop(None, Vec3::new(*mx, *my, *mz)),
        [cx, cy, cz, qx, qy, qz, qw, mx, my, mz] => {
            Measured::Drop(Some((Vec3::new(*cx, *cy, *cz), glam::Quat::from_xyzw(*qx, *qy, *qz, *qw))), Vec3::new(*mx, *my, *mz))
        }
        _ => return None,
    };
    if let Ok(mut g) = MEASURED.lock() {
        g.get_or_insert_with(Default::default).insert(k, m.clone());
    }
    Some(m)
}

/// Marks a kept height map (a NaN no drop has).
const MAP_TAG: u32 = 0x7fc0_4d41;

fn keep_drop(k: u128, m: &Measured) {
    let mut v: Vec<f32> = Vec::new();
    match m {
        Measured::Drop(turn, mv) => {
            if let Some((c, q)) = turn {
                v.extend(c.to_array());
                v.extend(q.to_array());
            }
            v.extend(mv.to_array());
        }
        Measured::Map(map) => {
            v.push(f32::from_bits(MAP_TAG));
            map.numbers(&mut v);
        }
        _ => return,
    }
    keep_numbers(k, &v);
}

pub fn remember(k: u128, m: Measured) {
    keep_drop(k, &m);
    if let Ok(mut g) = MEASURED.lock() {
        let map = g.get_or_insert_with(Default::default);
        // A long-running process (a watch loop, the viewer) should not grow
        // without end: a target's shape or height map can be big.
        if map.len() >= 64 {
            map.clear();
        }
        map.insert(k, m);
    }
}

/// The smallest and largest corner of `b` across (in `frame`'s e1, e2).
pub fn footprint(b: &Aabb, frame: Frame) -> (Vec2, Vec2) {
    b.corners().iter().fold((Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)), |(lo, hi), &c| (lo.min(frame.uv(c)), hi.max(frame.uv(c))))
}

/// The highest and lowest corner of `b` (along `frame.up`).
pub fn span(b: &Aabb, frame: Frame) -> (f32, f32) {
    b.corners().iter().fold((f32::NEG_INFINITY, f32::INFINITY), |(t, l), &c| (t.max(c.dot(frame.up)), l.min(c.dot(frame.up))))
}

/// For each ray (a spot across, starting `from` this high), how high the first
/// surface met going down is, if any. `top`: march down from this height to `bottom`.
pub(crate) fn first_hits(shape: &Sdf, frame: Frame, spots: &[Vec2], top: f32, bottom: f32, eps: f32) -> Vec<Option<f32>> {
    let tape = Tape::compile(shape);
    let lip = crate::bounds::lipschitz(shape).max(1.0);
    let at = |uv: Vec2, h: f32| frame.e1 * uv.x + frame.e2 * uv.y + frame.up * h;
    let chunks: Vec<&[Vec2]> = spots.chunks(BATCH).collect();
    let init = || (Evaluator::new(&tape), vec![Vec3::ZERO; BATCH], vec![0.0; BATCH]);
    let parts = crate::par::par_map_init(&chunks, init, |(ev, pts, ds), chunk| {
        // March every ray of the chunk down together until it meets the surface.
        let n = chunk.len();
        let mut h = vec![top; n];
        let mut out = vec![None; n];
        let mut done = vec![false; n];
        for _ in 0..600 {
            for k in 0..n {
                pts[k] = at(chunk[k], h[k]);
            }
            ev.eval_many(&pts[..n], &mut ds[..n]);
            let mut busy = false;
            for k in 0..n {
                if done[k] {
                    continue;
                }
                if ds[k] < eps {
                    // Settle onto the surface: a few steps along the ray.
                    let mut y = h[k];
                    for _ in 0..4 {
                        y += ev.eval(at(chunk[k], y)).max(-eps * 20.0) / lip;
                    }
                    out[k] = Some(y);
                    done[k] = true;
                } else {
                    h[k] -= (ds[k] / lip).max(eps * 0.5);
                    if h[k] < bottom {
                        done[k] = true;
                    }
                }
                busy |= !done[k];
            }
            if !busy {
                break;
            }
        }
        out
    });
    parts.concat()
}

/// How far `shape` must move up (along `frame.up`, negative: down) to rest on
/// top of `target`: on an `n` x `n` grid of spots across the shape, the
/// target's top seen from above and the shape's underside seen from below; the
/// most any spot needs. None when nothing of the target is under the shape.
pub(crate) fn lift_onto(target: &Sdf, shape: &Sdf, frame: Frame, n: usize) -> Option<f32> {
    let valid = |b: &Aabb| !b.is_empty() && b.min.is_finite() && b.max.is_finite();
    let (tb, b) = (crate::bounds::bounds(target), crate::bounds::bounds(shape));
    if !valid(&tb) || !valid(&b) {
        return None;
    }
    let (t_top, t_bottom) = span(&tb, frame);
    let eps = tb.size().max_element() * 1e-4;
    let (lo, hi) = footprint(&b, frame);
    let (top, bottom) = span(&b, frame);
    let spots: Vec<Vec2> = (0..n * n).map(|i| lo + (hi - lo) * Vec2::new((i % n) as f32, (i / n) as f32) / (n - 1) as f32).collect();
    let size = (hi - lo).max_element().max(top - bottom);
    let ground = first_hits(target, frame, &spots, t_top + eps, t_bottom - eps, eps);
    // Looking up from below: the frame turned over.
    let below = Frame { up: -frame.up, e1: frame.e1, e2: -frame.e2 };
    let flipped: Vec<Vec2> = spots.iter().map(|uv| Vec2::new(uv.x, -uv.y)).collect();
    let under = first_hits(shape, below, &flipped, -bottom + size * 0.01, -top - size * 0.01, size * 1e-4);
    let lift = ground.iter().zip(&under).filter_map(|(g, u)| Some(g.as_ref()? + u.as_ref()?)).fold(f32::NEG_INFINITY, f32::max);
    lift.is_finite().then_some(lift)
}

impl HeightMap {
    /// What it holds, for fingerprints (its `id` differs from run to run).
    pub(crate) fn digest_into(&self, h: &mut impl std::hash::Hasher) {
        let mut v = Vec::new();
        self.numbers(&mut v);
        for x in v {
            h.write_u32(x.to_bits());
        }
    }

    /// All of it as numbers, to keep on disk (see `from_numbers`).
    fn numbers(&self, v: &mut Vec<f32>) {
        let f = &self.frame;
        v.extend(f.up.to_array());
        v.extend(f.e1.to_array());
        v.extend(f.e2.to_array());
        v.extend(self.g0.to_array());
        v.extend([self.cell, self.nx as f32, self.ny as f32, self.slope_max, self.h_min, self.h_max, self.bx as f32, self.blocks.len() as f32]);
        v.extend(&self.h);
        v.extend(self.seen.iter().map(|&s| s as u8 as f32));
        v.extend(self.blocks.iter().flat_map(|b| [b.0, b.1]));
    }

    fn from_numbers(v: &[f32]) -> Option<HeightMap> {
        let head = v.get(..19)?;
        let v3 = |i: usize| Vec3::new(head[i], head[i + 1], head[i + 2]);
        let (nx, ny, bx, nb) = (head[12] as usize, head[13] as usize, head[17] as usize, head[18] as usize);
        let rest = &v[19..];
        let spots = nx.checked_mul(ny)?;
        if rest.len() != spots * 2 + nb * 2 {
            return None;
        }
        Some(HeightMap {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            frame: Frame { up: v3(0), e1: v3(3), e2: v3(6) },
            g0: Vec2::new(head[9], head[10]),
            cell: head[11],
            nx,
            ny,
            h: rest[..spots].to_vec(),
            seen: rest[spots..spots * 2].iter().map(|&s| s != 0.0).collect(),
            slope_max: head[14],
            h_min: head[15],
            h_max: head[16],
            blocks: rest[spots * 2..].chunks_exact(2).map(|b| (b[0], b[1])).collect(),
            bx,
        })
    }

    /// The top surface of `target` seen from above (`frame.up`), over `area`
    /// (a footprint across, or all of the target). None when nothing of the
    /// target is seen there.
    pub fn new(target: &Sdf, frame: Frame, area: Option<(Vec2, Vec2)>) -> Option<HeightMap> {
        let b = crate::bounds::bounds(target);
        if b.is_empty() || !b.min.is_finite() || !b.max.is_finite() {
            return None;
        }
        let (tlo, thi) = footprint(&b, frame);
        let (top, bottom) = span(&b, frame);
        // Spots no finer than the target needs, nor coarser than the area needs.
        let fine = (thi - tlo).max_element() / 600.0;
        let (lo, hi) = area.unwrap_or((tlo, thi));
        let pad = (hi - lo).max_element() * 0.05;
        let (lo, hi) = (lo - Vec2::splat(pad), hi + Vec2::splat(pad));
        let cell = ((hi - lo).max_element() / SPOTS).max(fine).max(1e-6);
        let size = hi - lo;
        let g0 = lo - Vec2::splat(cell);
        let nx = (size.x / cell).ceil() as usize + 3;
        let ny = (size.y / cell).ceil() as usize + 3;
        let spots: Vec<Vec2> = (0..nx * ny).map(|i| g0 + Vec2::new((i % nx) as f32, (i / nx) as f32) * cell).collect();
        let hits = first_hits(target, frame, &spots, top + cell, bottom - cell, cell * 0.01);
        let seen: Vec<bool> = hits.iter().map(|h| h.is_some()).collect();
        if !seen.iter().any(|&s| s) {
            return None;
        }
        // Where nothing is seen, take the height of the nearest seen spot (grown
        // out one ring at a time), so shapes reaching past the edge stay level.
        let mut h: Vec<Option<f32>> = hits;
        loop {
            let mut next = h.clone();
            let mut missing = false;
            for y in 0..ny {
                for x in 0..nx {
                    if h[y * nx + x].is_some() {
                        continue;
                    }
                    let mut sum = (0.0, 0);
                    for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                        let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                        if xx >= 0 && yy >= 0 && (xx as usize) < nx && (yy as usize) < ny {
                            if let Some(v) = h[yy as usize * nx + xx as usize] {
                                sum = (sum.0 + v, sum.1 + 1);
                            }
                        }
                    }
                    if sum.1 > 0 {
                        next[y * nx + x] = Some(sum.0 / sum.1 as f32);
                    } else {
                        missing = true;
                    }
                }
            }
            h = next;
            if !missing {
                break;
            }
        }
        let mut h: Vec<f32> = h.into_iter().map(|v| v.unwrap_or(0.0)).collect();
        // The spots over the shape itself (and the two rows round it the smooth
        // curve reads) are kept as seen. Further out the shape is empty, so the
        // height there only matters for how fast the field may change: a steep
        // side past the shape's edge would slow every look at it. So out there
        // the surface is eased to be no steeper than under the shape.
        let keep: Vec<bool> = match area {
            Some((alo, ahi)) => (0..nx * ny)
                .map(|i| {
                    let uv = g0 + Vec2::new((i % nx) as f32, (i / nx) as f32) * cell;
                    uv.cmpge(alo - Vec2::splat(cell * 2.5)).all() && uv.cmple(ahi + Vec2::splat(cell * 2.5)).all()
                })
                .collect(),
            None => vec![true; nx * ny],
        };
        let steepest = |h: &[f32], only: Option<&[bool]>| {
            let mut s = 0.0f32;
            for y in 0..ny {
                for x in 0..nx {
                    let i = y * nx + x;
                    for j in [(x + 1 < nx).then(|| i + 1), (y + 1 < ny).then(|| i + nx)].into_iter().flatten() {
                        if only.is_none_or(|k| k[i] && k[j]) {
                            s = s.max((h[j] - h[i]).abs() / cell);
                        }
                    }
                }
            }
            s
        };
        let limit = steepest(&h, Some(&keep)) * cell;
        // First lower the spots out there that stand too high over a neighbor,
        // then raise those too low: each pass in place, until nothing moves.
        for down in [true, false] {
            for _ in 0..nx.max(ny) * 2 {
                let mut moved = false;
                for y in 0..ny {
                    for x in 0..nx {
                        let i = y * nx + x;
                        if keep[i] {
                            continue;
                        }
                        for j in [(x > 0).then(|| i - 1), (x + 1 < nx).then(|| i + 1), (y > 0).then(|| i - nx), (y + 1 < ny).then(|| i + nx)].into_iter().flatten() {
                            let v = if down { h[i].min(h[j] + limit) } else { h[i].max(h[j] - limit) };
                            if v != h[i] {
                                h[i] = v;
                                moved = true;
                            }
                        }
                    }
                }
                if !moved {
                    break;
                }
            }
        }
        let slope_max = steepest(&h, None);
        let h_min = h.iter().cloned().fold(f32::INFINITY, f32::min);
        let h_max = h.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        // Smooth curves through the spots can swing a little past them.
        let swing = slope_max * cell * 0.25;
        let (bx, by) = (nx.div_ceil(BLOCK), ny.div_ceil(BLOCK));
        let mut blocks = vec![(f32::INFINITY, f32::NEG_INFINITY); bx * by];
        for y in 0..ny {
            for x in 0..nx {
                let b = &mut blocks[(y / BLOCK) * bx + x / BLOCK];
                *b = (b.0.min(h[y * nx + x]), b.1.max(h[y * nx + x]));
            }
        }
        Some(HeightMap {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            frame,
            g0,
            cell,
            nx,
            ny,
            h,
            seen,
            slope_max: slope_max * 1.5,
            h_min: h_min - swing,
            h_max: h_max + swing,
            blocks,
            bx,
        })
    }

    fn at(&self, x: i64, y: i64) -> f32 {
        let x = x.clamp(0, self.nx as i64 - 1) as usize;
        let y = y.clamp(0, self.ny as i64 - 1) as usize;
        self.h[y * self.nx + x]
    }

    /// The surface's height at `uv`: a smooth curve through the spots (and level
    /// past the grid's edge).
    pub fn height(&self, uv: Vec2) -> f32 {
        let g = (uv - self.g0) / self.cell;
        let (fx, fy) = (g.x.floor(), g.y.floor());
        let (tx, ty) = (g.x - fx, g.y - fy);
        let (ix, iy) = (fx as i64, fy as i64);
        // Catmull-Rom across, then along.
        let cr = |a: f32, b: f32, c: f32, d: f32, t: f32| {
            b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
        };
        let row = |y: i64| cr(self.at(ix - 1, y), self.at(ix, y), self.at(ix + 1, y), self.at(ix + 2, y), tx);
        cr(row(iy - 1), row(iy), row(iy + 1), row(iy + 2), ty)
    }

    /// Whether the grid saw the surface itself near `uv` (not filled in).
    pub fn sees(&self, uv: Vec2) -> bool {
        let g = ((uv - self.g0) / self.cell).round();
        if g.x < 0.0 || g.y < 0.0 || g.x >= self.nx as f32 || g.y >= self.ny as f32 {
            return false;
        }
        self.seen[g.y as usize * self.nx + g.x as usize]
    }

    /// Which way the surface faces at `uv`.
    pub fn normal(&self, uv: Vec2) -> Vec3 {
        let e = self.cell;
        let du = (self.height(uv + Vec2::new(e, 0.0)) - self.height(uv - Vec2::new(e, 0.0))) / (2.0 * e);
        let dv = (self.height(uv + Vec2::new(0.0, e)) - self.height(uv - Vec2::new(0.0, e))) / (2.0 * e);
        (self.frame.up - self.frame.e1 * du - self.frame.e2 * dv).normalize()
    }

    /// Where the flat-floor shape's point is read for world point `p`: `p`
    /// lowered by the surface's height under it.
    #[inline]
    pub fn unlift(&self, p: Vec3) -> Vec3 {
        p - self.frame.up * self.height(self.frame.uv(p))
    }

    /// `unlift` over a box of points.
    pub fn unlift_interval(&self, b: [Interval; 3]) -> [Interval; 3] {
        if b.iter().any(|i| !i.is_finite()) {
            return [Interval::EVERYTHING; 3];
        }
        let c = Vec3::new(b[0].mid(), b[1].mid(), b[2].mid());
        let r = Vec3::new(b[0].radius(), b[1].radius(), b[2].radius());
        let f = self.frame;
        let ru = r.dot(f.e1.abs());
        let rv = r.dot(f.e2.abs());
        let hc = self.height(f.uv(c));
        let s = self.slope_max * Vec2::new(ru, rv).length();
        let (lo, hi) = self.range(f.uv(c), Vec2::new(ru, rv));
        let lo = (hc - s).max(self.h_min).max(lo);
        let h = Interval::new(lo, (hc + s).min(self.h_max).min(hi).max(lo));
        [b[0] - h.scale(f.up.x), b[1] - h.scale(f.up.y), b[2] - h.scale(f.up.z)]
    }

    /// The lowest and highest the surface gets over the rectangle `uv` ± `r`.
    fn range(&self, uv: Vec2, r: Vec2) -> (f32, f32) {
        // The smooth curve reads one spot before and two after its cell.
        let a = ((uv - r - self.g0) / self.cell).floor() - Vec2::ONE;
        let b = ((uv + r - self.g0) / self.cell).floor() + Vec2::splat(2.0);
        let clamp = |v: f32, n: usize| v.clamp(0.0, (n - 1) as f32) as usize;
        let (x0, x1, y0, y1) = (clamp(a.x, self.nx), clamp(b.x, self.nx), clamp(a.y, self.ny), clamp(b.y, self.ny));
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        if (x1 - x0 + 1) * (y1 - y0 + 1) <= BLOCK * BLOCK {
            for y in y0..=y1 {
                for &v in &self.h[y * self.nx + x0..=y * self.nx + x1] {
                    (lo, hi) = (lo.min(v), hi.max(v));
                }
            }
        } else {
            for y in y0 / BLOCK..=y1 / BLOCK {
                for &(l, h) in &self.blocks[y * self.bx + x0 / BLOCK..=y * self.bx + x1 / BLOCK] {
                    (lo, hi) = (lo.min(l), hi.max(h));
                }
            }
        }
        // Smooth curves through the spots swing a little past them (at most
        // about a sixth of the spread, for this kind of curve).
        let swing = (hi - lo) * 0.2;
        (lo - swing, hi + swing)
    }

    /// How much faster than its own the lifted shape's field can change: the
    /// largest stretch of the lift (a shear by the slope).
    pub fn stretch(&self) -> f32 {
        let s = self.slope_max;
        (((2.0 + s * s) + s * (4.0 + s * s).sqrt()) * 0.5).sqrt()
    }

    /// A box around the lifted shape, from a box around the flat one.
    pub fn lifted_bounds(&self, b: Aabb) -> Aabb {
        if b.is_empty() {
            return b;
        }
        Aabb::from_points(b.corners().into_iter().flat_map(|c| [c + self.frame.up * self.h_min, c + self.frame.up * self.h_max]))
    }
}

/// How a lifted shape's points are found from the world's: over a height map
/// (`onSurface`), or on a cloth sheet in its own flat frame (paint on cloth).
#[derive(Debug, PartialEq)]
pub enum LiftMap {
    Height(std::sync::Arc<HeightMap>),
    Sheet(SheetFlat),
}

impl LiftMap {
    pub(crate) fn digest_into(&self, h: &mut impl std::hash::Hasher) {
        match self {
            LiftMap::Height(m) => m.digest_into(h),
            LiftMap::Sheet(s) => s.digest_into(h),
        }
    }
    #[inline]
    pub fn unlift(&self, p: Vec3) -> Vec3 {
        match self {
            LiftMap::Height(m) => m.unlift(p),
            LiftMap::Sheet(s) => s.unlift(p),
        }
    }
    pub fn unlift_interval(&self, b: [Interval; 3]) -> [Interval; 3] {
        match self {
            LiftMap::Height(m) => m.unlift_interval(b),
            LiftMap::Sheet(s) => s.unlift_interval(b),
        }
    }
    pub fn stretch(&self) -> f32 {
        match self {
            LiftMap::Height(m) => m.stretch(),
            // Across the sheet the flat frame is the sheet itself (cloth hardly
            // stretches); off it, one fold's nearest point jumps to the next.
            LiftMap::Sheet(_) => 1.5,
        }
    }
    pub fn lifted_bounds(&self, b: Aabb) -> Aabb {
        match self {
            LiftMap::Height(m) => m.lifted_bounds(b),
            LiftMap::Sheet(s) => s.lifted_bounds(b),
        }
    }
}

/// A cloth sheet's own flat frame: for a point near the fallen sheet, where it
/// is on the sheet as it lay flat (x across, y down from its top edge) and how
/// far in front of the sheet (z, along its front face's normal).
pub struct SheetFlat {
    id: u64,
    sheet: crate::prim::Sheet,
    tris: Vec<[u32; 3]>,
    flat: Vec<Vec2>,
    /// Per triangle: 1 when its corners' order goes round its front face, else -1.
    front: Vec<f32>,
    flat_lo: Vec2,
    flat_hi: Vec2,
}

impl std::fmt::Debug for SheetFlat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SheetFlat#{} ({} triangles)", self.id, self.tris.len())
    }
}

impl PartialEq for SheetFlat {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl SheetFlat {
    /// `points` on a grid `cols` x `rows` (row by row), over a sheet `width` x
    /// `depth`; `tris` the sheet's triangles.
    pub fn new(points: &[Vec3], tris: &[[u32; 3]], cols: usize, rows: usize, width: f32, depth: f32) -> Result<SheetFlat, String> {
        if cols < 2 || rows < 2 || cols * rows != points.len() {
            return Err(format!("flat: a {cols} x {rows} grid does not fit the sheet's {} points", points.len()));
        }
        let flat: Vec<Vec2> = (0..points.len())
            .map(|k| Vec2::new((k % cols) as f32 / (cols - 1) as f32 * width - width * 0.5, -((k / cols) as f32) / (rows - 1) as f32 * depth))
            .collect();
        let sheet = crate::prim::Sheet::new(points, tris, 0.0)?;
        let front = tris
            .iter()
            .map(|t| {
                let (a, b, c) = (flat[t[0] as usize], flat[t[1] as usize], flat[t[2] as usize]);
                if (b - a).perp_dot(c - a) >= 0.0 { 1.0 } else { -1.0 }
            })
            .collect();
        Ok(SheetFlat {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            sheet,
            tris: tris.to_vec(),
            flat,
            front,
            flat_lo: Vec2::new(-width * 0.5, -depth),
            flat_hi: Vec2::new(width * 0.5, 0.0),
        })
    }

    fn digest_into(&self, h: &mut impl std::hash::Hasher) {
        for t in &self.tris {
            for &i in t {
                h.write_u32(i);
            }
        }
        for f in &self.flat {
            h.write_u32(f.x.to_bits());
            h.write_u32(f.y.to_bits());
        }
        h.write_u32(self.sheet.min.x.to_bits());
        h.write_u32(self.sheet.max.y.to_bits());
    }

    #[inline]
    pub fn unlift(&self, p: Vec3) -> Vec3 {
        let (k, q, w, pts) = self.sheet.nearest_triangle(p);
        let t = self.tris[k as usize];
        let f = self.flat[t[0] as usize] * w[0] + self.flat[t[1] as usize] * w[1] + self.flat[t[2] as usize] * w[2];
        let n = (pts[1] - pts[0]).cross(pts[2] - pts[0]).normalize_or_zero() * self.front[k as usize];
        let off = p - q;
        let z = off.length() * if off.dot(n) < 0.0 { -1.0 } else { 1.0 };
        Vec3::new(f.x, f.y, z)
    }

    pub fn unlift_interval(&self, b: [Interval; 3]) -> [Interval; 3] {
        if b.iter().any(|i| !i.is_finite()) {
            return [Interval::EVERYTHING; 3];
        }
        let c = Vec3::new(b[0].mid(), b[1].mid(), b[2].mid());
        let r = Vec3::new(b[0].radius(), b[1].radius(), b[2].radius()).length();
        let far = self.sheet.nearest(c) + r;
        // Anywhere on the sheet (a little past its edges: a point beside an
        // edge reads the edge), at most `far` in front or behind.
        let pad = r;
        [
            Interval::new(self.flat_lo.x - pad, self.flat_hi.x + pad),
            Interval::new(self.flat_lo.y - pad, self.flat_hi.y + pad),
            Interval::new(-far, far),
        ]
    }

    pub fn lifted_bounds(&self, b: Aabb) -> Aabb {
        if b.is_empty() {
            return b;
        }
        let e = b.min.z.abs().max(b.max.z.abs());
        Aabb::new(self.sheet.min - Vec3::splat(e), self.sheet.max + Vec3::splat(e))
    }
}
