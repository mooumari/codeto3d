//! Stickers: a flat drawing laid on a surface like a slide projector throws it,
//! as a paint region.
//!
//! A drawing painted as a slab (`drawing.shape(depth)`) has to cross the surface
//! to show: on a curved face the slab's depth is a guess, and a deep slab also
//! paints the back of a thin part. A sticker instead looks at the painted shape
//! from the projector first and keeps, for each spot of a grid across the
//! drawing, where the surface it meets first lies and which way it faces. The
//! region is then the drawing pushed only through that first surface: from a
//! little in front of it to at most half the part's thickness behind it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use glam::{Vec2, Vec3};

use crate::prim::Drawing;
use crate::sdf::Sdf;
use crate::tape::{Evaluator, Tape, BATCH};

/// What the projector saw at one grid spot.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    /// Depth of the surface (along the projector's direction, from `toward`).
    depth: f32,
    /// How the depth changes per meter right and up (the surface's slope there).
    slope: Vec2,
    /// How far behind the surface the region may reach (half the part's
    /// thickness there, at most `reach`).
    back: f32,
}

/// The region a sticker paints, in its own frame: x right and y up in the
/// drawing, z toward the projector (so depth is -z).
pub struct StickerMap {
    id: u64,
    art: Arc<Drawing>,
    /// The grid's first spot (x, y) and the spacing between spots.
    g0: Vec2,
    cell: f32,
    nx: usize,
    ny: usize,
    /// None where the projector meets no surface, or one turned away past `fade`.
    spots: Vec<Option<Spot>>,
    /// How far in front of the surface the region starts.
    front: f32,
    /// 1 / sqrt(1 + steepest slope^2): keeps the depth part of the field from
    /// changing faster than 1 per meter.
    flat: f32,
    /// Depths (without slopes) of the nearest and farthest surface seen, and the
    /// largest `back`, for the region's bounds.
    depth_range: (f32, f32),
    back_max: f32,
    slope_max: f32,
    /// How much of the drawing (a share, 0 to 1) lay beyond a sharp crease,
    /// on a face turned much further from the projector, and was left out.
    pub cut: f32,
}

impl std::fmt::Debug for StickerMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StickerMap#{} ({} x {} spots, cell {})", self.id, self.nx, self.ny, self.cell)
    }
}

impl PartialEq for StickerMap {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Spots per side of the grid along the drawing's longer side.
const SPOTS: f32 = 160.0;

impl StickerMap {
    /// Looks at `base` (the painted shape) from the projector. `right`, `up` and
    /// `fwd` are the projector's directions (unit length, at right angles), `at`
    /// the point the drawing's origin is thrown onto (`toward`), `fade` the angle
    /// (degrees) between surface and projector at which the sticker stops.
    /// `new`, or what it measured last time under the key `k` (see
    /// `surface::keep_numbers`): measuring a big shape takes a while, and
    /// every command compiles the scene again.
    #[allow(clippy::too_many_arguments)]
    pub fn kept(k: u128, base: &Sdf, art: Arc<Drawing>, at: Vec3, right: Vec3, up: Vec3, fwd: Vec3, fade: f32) -> StickerMap {
        // (Version 2: cut at sharp creases.)
        let k = k ^ 0x5eed_c4ea_5e02;
        if let Some(m) = crate::surface::kept_numbers(k).and_then(|v| Self::from_numbers(art.clone(), &v)) {
            return m;
        }
        let m = Self::new(base, art, at, right, up, fwd, fade);
        crate::surface::keep_numbers(k, &m.numbers());
        m
    }

    fn numbers(&self) -> Vec<f32> {
        let mut v = vec![self.g0.x, self.g0.y, self.cell, self.nx as f32, self.ny as f32, self.front, self.flat, self.depth_range.0, self.depth_range.1, self.back_max, self.slope_max, self.cut];
        for s in &self.spots {
            match s {
                Some(s) => v.extend([1.0, s.depth, s.slope.x, s.slope.y, s.back]),
                None => v.push(0.0),
            }
        }
        v
    }

    fn from_numbers(art: Arc<Drawing>, v: &[f32]) -> Option<StickerMap> {
        let h = v.get(..12)?;
        let (nx, ny) = (h[3] as usize, h[4] as usize);
        let mut spots = Vec::with_capacity(nx.checked_mul(ny)?);
        let mut i = 12;
        while i < v.len() {
            if v[i] == 0.0 {
                spots.push(None);
                i += 1;
            } else {
                let s = v.get(i + 1..i + 5)?;
                spots.push(Some(Spot { depth: s[0], slope: Vec2::new(s[1], s[2]), back: s[3] }));
                i += 5;
            }
        }
        (spots.len() == nx * ny).then_some(())?;
        Some(StickerMap {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            art,
            g0: Vec2::new(h[0], h[1]),
            cell: h[2],
            nx,
            ny,
            spots,
            front: h[5],
            flat: h[6],
            depth_range: (h[7], h[8]),
            back_max: h[9],
            slope_max: h[10],
            cut: h[11],
        })
    }

    pub fn new(base: &Sdf, art: Arc<Drawing>, at: Vec3, right: Vec3, up: Vec3, fwd: Vec3, fade: f32) -> StickerMap {
        let size = art.max - art.min;
        let cell = (size.max_element() / SPOTS).max(1e-6);
        let g0 = art.min - Vec2::splat(cell * 2.0);
        let nx = ((size.x / cell).ceil() as usize + 5).max(2);
        let ny = ((size.y / cell).ceil() as usize + 5).max(2);
        // How deep the region may reach behind the surface (and starts in front).
        let reach = (size.max_element() * 0.05).max(cell * 2.0);

        let tape = Tape::compile(base);
        let mut ev = Evaluator::new(&tape);
        let lip = crate::bounds::lipschitz(base).max(1.0);
        let b = crate::bounds::bounds(base);
        let (mut near, mut far) = (f32::INFINITY, f32::NEG_INFINITY);
        if !b.is_empty() && b.min.is_finite() && b.max.is_finite() {
            for c in b.corners() {
                let d = (c - at).dot(fwd);
                near = near.min(d);
                far = far.max(d);
            }
        }
        let min_cos = fade.to_radians().cos();
        let eps = cell * 0.02;
        let mut spots = vec![None; nx * ny];
        let mut normals = vec![Vec3::ZERO; nx * ny];
        if near.is_finite() {
            let start = near - cell;
            let ray = |i: usize| {
                let g = g0 + Vec2::new((i % nx) as f32, (i / nx) as f32) * cell;
                at + right * g.x + up * g.y
            };
            let all: Vec<usize> = (0..nx * ny).collect();
            let (mut pts, mut ds) = (vec![Vec3::ZERO; BATCH], vec![0.0; BATCH]);
            for chunk in all.chunks(BATCH) {
                // March every ray of the chunk together until it meets the surface.
                let mut t = vec![start; chunk.len()];
                let mut hit = vec![false; chunk.len()];
                let mut done = vec![false; chunk.len()];
                for _ in 0..400 {
                    for (k, &i) in chunk.iter().enumerate() {
                        pts[k] = ray(i) + fwd * t[k];
                    }
                    ev.eval_many(&pts[..chunk.len()], &mut ds[..chunk.len()]);
                    let mut busy = false;
                    for k in 0..chunk.len() {
                        if done[k] {
                            continue;
                        }
                        let d = ds[k];
                        if d < eps {
                            hit[k] = true;
                            done[k] = true;
                        } else {
                            t[k] += (d / lip).max(eps * 0.5);
                            if t[k] > far + cell {
                                done[k] = true;
                            }
                        }
                        busy |= !done[k];
                    }
                    if !busy {
                        break;
                    }
                }
                for (k, &i) in chunk.iter().enumerate() {
                    if !hit[k] {
                        continue;
                    }
                    // Settle onto the surface (a little behind where the march stopped).
                    let mut p = ray(i) + fwd * t[k];
                    for _ in 0..4 {
                        let d = ev.eval(p);
                        p += fwd * d.max(-cell) / lip;
                    }
                    let n = ev.normal(p, cell * 0.25);
                    let cos = -n.dot(fwd);
                    if cos < min_cos.max(0.05) {
                        continue;
                    }
                    let slope = Vec2::new(-n.dot(right), -n.dot(up)) / -cos;
                    // The part's thickness here: march on inside until out again.
                    let mut depth_in = 0.0;
                    let mut q = p + fwd * eps;
                    while depth_in < reach * 2.0 {
                        let d = ev.eval(q);
                        if d > 0.0 {
                            break;
                        }
                        let step = (-d / lip).max(eps);
                        depth_in += step;
                        q += fwd * step;
                    }
                    let depth = (p - at).dot(fwd);
                    spots[i] = Some(Spot { depth, slope, back: (depth_in * 0.5).min(reach) });
                    normals[i] = n;
                }
            }
        }
        let cut = cut_across_creases(&mut spots, &normals, nx, ny, cell, fwd, |i| {
            let g = g0 + Vec2::new((i % nx) as f32, (i / nx) as f32) * cell;
            art.dist(g) < 0.0
        });
        let valid = || spots.iter().flatten();
        let slope_max = valid().map(|s| s.slope.length()).fold(0.0f32, f32::max);
        let depth_range = valid().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), s| (a.min(s.depth), b.max(s.depth)));
        let back_max = valid().map(|s| s.back).fold(0.0f32, f32::max);
        StickerMap {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            art,
            g0,
            cell,
            nx,
            ny,
            spots,
            front: reach * 2.0,
            flat: 1.0 / (1.0 + slope_max * slope_max).sqrt(),
            depth_range,
            back_max,
            slope_max,
            cut,
        }
    }

    /// Whether the projector met any surface it can paint.
    pub fn sees_anything(&self) -> bool {
        self.spots.iter().any(|s| s.is_some())
    }

    /// The region's field at `p` (in the sticker's frame): below 0 inside.
    pub fn dist(&self, p: Vec3) -> f32 {
        let uv = Vec2::new(p.x, p.y);
        let art = self.art.dist(uv);
        // Where the grid saw a surface: bilinear over the four spots around,
        // -0.35 cell where seen, +0.35 where not, plus the way out of the grid.
        let g = (uv - self.g0) / self.cell;
        let gc = g.clamp(Vec2::ZERO, Vec2::new((self.nx - 1) as f32, (self.ny - 1) as f32) - 1e-4);
        let outside = (g - gc).length() * self.cell;
        let (ix, iy) = (gc.x.floor() as usize, gc.y.floor() as usize);
        let f = gc - Vec2::new(ix as f32, iy as f32);
        let corners = [(ix, iy, (1.0 - f.x) * (1.0 - f.y)), (ix + 1, iy, f.x * (1.0 - f.y)), (ix, iy + 1, (1.0 - f.x) * f.y), (ix + 1, iy + 1, f.x * f.y)];
        let mut seen = 0.0;
        let depth = -p.z;
        // Inside the layer around the surface as any spot around sees it. (Not
        // only the nearest guess: a spot on a steep wall, a rib's side, guesses
        // the surface far off a cell away, and alone it cut a gap in a letter
        // lying across the rib's edge.)
        let mut layer: Option<f32> = None;
        for (x, y, w) in corners {
            let s = self.spots[y * self.nx + x];
            seen += w * if s.is_some() { -0.35 } else { 0.35 };
            if let Some(s) = s {
                // The surface there, carried over to this point along its slope.
                let at = self.g0 + Vec2::new(x as f32, y as f32) * self.cell;
                let h = s.depth + s.slope.dot(uv - at);
                let l = (depth - (h + s.back)).max(h - self.front - depth) * self.flat;
                layer = Some(layer.map_or(l, |m| m.min(l)));
            }
        }
        let mask = seen * self.cell + outside;
        art.max(mask).max(layer.unwrap_or(0.0))
    }

    /// A box around the region, in its frame.
    pub fn bounds(&self) -> crate::bounds::Aabb {
        if !self.sees_anything() {
            return crate::bounds::Aabb::EMPTY;
        }
        let hi = self.g0 + Vec2::new((self.nx - 1) as f32, (self.ny - 1) as f32) * self.cell;
        let lo = self.art.min.max(self.g0);
        let hi = self.art.max.min(hi);
        let spread = self.slope_max * self.cell * 1.5;
        let (near, far) = self.depth_range;
        crate::bounds::Aabb::new(lo.extend(-(far + self.back_max + spread)), hi.extend(-(near - self.front - spread)))
    }
}

/// Leaves out the parts of a sticker that lie beyond a sharp crease on a face
/// turned much further from the projector than the rest: thrown across the
/// crease of a sidepod, the tops of the letters landed on the ledge above,
/// nearly edge-on, as a second stretched copy. The spots are split into
/// faces: neighbors join when the surface runs on between them (no jump in
/// depth) and does not turn sharply (the turn measured over a few spots, so
/// a small rounded crease counts as sharp, a gently curved panel does not).
/// A face of a fair size that faces the projector less squarely than the
/// best one by more than 15% is dropped (and slivers turned away that
/// touch it): past a crease of 35 degrees or
/// more from a face square to the projector; both sides stay when the
/// projector looks into the crease from between them. Ribs and slats at different depths,
/// all facing the projector, all stay. Returns the share of the drawing's
/// spots (`inked`) that was dropped.
fn cut_across_creases(spots: &mut [Option<Spot>], normals: &[Vec3], nx: usize, ny: usize, cell: f32, fwd: Vec3, inked: impl Fn(usize) -> bool) -> f32 {
    // Spots this far each way give the turn across a crease.
    const SPAN: i64 = 2;
    // Sharper than this over 2 * SPAN + 1 spots: a crease.
    let crease_cos = 35f32.to_radians().cos();
    let n = nx * ny;
    let at = |x: i64, y: i64| -> Option<usize> { (x >= 0 && y >= 0 && (x as usize) < nx && (y as usize) < ny).then(|| y as usize * nx + x as usize) };
    // The farthest valid spot up to SPAN steps from (x, y) along (dx, dy).
    let reach = |x: i64, y: i64, dx: i64, dy: i64| -> usize {
        let mut last = y as usize * nx + x as usize;
        for k in 1..=SPAN {
            match at(x + dx * k, y + dy * k) {
                Some(j) if spots[j].is_some() => last = j,
                _ => break,
            }
        }
        last
    };
    let joined = |i: usize, j: usize, dx: i64, dy: i64| -> bool {
        let (Some(a), Some(b)) = (spots[i], spots[j]) else { return false };
        // The surface runs on: each one's depth carried over along its slope
        // lands near the other's.
        let step = Vec2::new(dx as f32, dy as f32) * cell;
        let guess = a.depth + (a.slope + b.slope).dot(step) * 0.5;
        if (guess - b.depth).abs() > cell * (1.0 + 0.25 * (a.slope.length() + b.slope.length())) {
            return false;
        }
        if normals[i].dot(normals[j]) < crease_cos {
            return false;
        }
        let (xi, yi) = ((i % nx) as i64, (i / nx) as i64);
        let (xj, yj) = ((j % nx) as i64, (j / nx) as i64);
        let (p, q) = (reach(xi, yi, -dx, -dy), reach(xj, yj, dx, dy));
        normals[p].dot(normals[q]) >= crease_cos
    };
    // Faces, by flooding over joined neighbors.
    let mut face = vec![usize::MAX; n];
    let mut faces: Vec<(usize, f32)> = Vec::new(); // (spots, sum of facing)
    for start in 0..n {
        if spots[start].is_none() || face[start] != usize::MAX {
            continue;
        }
        let id = faces.len();
        faces.push((0, 0.0));
        face[start] = id;
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            faces[id].0 += 1;
            faces[id].1 += (-normals[i].dot(fwd)).max(0.0);
            let (x, y) = ((i % nx) as i64, (i / nx) as i64);
            for (dx, dy) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                if let Some(j) = at(x + dx, y + dy) {
                    if face[j] == usize::MAX && joined(i, j, dx, dy) {
                        face[j] = id;
                        stack.push(j);
                    }
                }
            }
        }
    }
    let total: usize = faces.iter().map(|f| f.0).sum();
    if faces.len() < 2 || total == 0 {
        return 0.0;
    }
    let facing = |f: &(usize, f32)| f.1 / f.0.max(1) as f32;
    if std::env::var_os("CODETO3D_STICKER_DEBUG").is_some() {
        let mut list: Vec<(usize, f32)> = faces.iter().map(|f| (f.0, facing(f))).collect();
        list.sort_by(|a, b| b.0.cmp(&a.0));
        eprintln!("sticker faces ({} spots): {:?}", total, &list[..list.len().min(12)]);
    }
    let big = |f: &(usize, f32)| f.0 * 50 >= total;
    let best = faces.iter().filter(|f| big(f)).map(facing).fold(0.0f32, f32::max);
    if best <= 0.0 {
        return 0.0;
    }
    // (The best among faces of a fair size: a sliver along the crease
    // faces anywhere between.) A face of a fair size turned away is
    // dropped; a sliver turned away goes with it only when it touches a
    // dropped face: the rounded rim of a rib, between kept faces, stays,
    // or the rib's edge goes uninked.
    let away: Vec<bool> = faces.iter().map(|f| facing(f) < best * 0.85).collect();
    let mut drop: Vec<bool> = faces.iter().zip(&away).map(|(f, &a)| a && big(f)).collect();
    loop {
        let mut more = false;
        for i in 0..n {
            let fi = face[i];
            if fi == usize::MAX || drop[fi] || !away[fi] {
                continue;
            }
            let (x, y) = ((i % nx) as i64, (i / nx) as i64);
            let touches = [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .any(|&(dx, dy)| at(x + dx, y + dy).is_some_and(|j| face[j] != usize::MAX && drop[face[j]]));
            if touches {
                drop[fi] = true;
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    if !drop.iter().any(|&d| d) {
        return 0.0;
    }
    let (mut inked_all, mut inked_cut) = (0usize, 0usize);
    for i in 0..n {
        if spots[i].is_none() {
            continue;
        }
        let ink = inked(i);
        inked_all += ink as usize;
        if drop[face[i]] {
            spots[i] = None;
            inked_cut += ink as usize;
        }
    }
    if inked_all == 0 { 0.0 } else { inked_cut as f32 / inked_all as f32 }
}
