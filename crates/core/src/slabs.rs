//! Drawings pushed out (`drawing().shape(depth)`), made straight from their
//! outline instead of the grid: the outline traced in 2D, its two flat sides
//! cut into triangles and joined by a wall all round, then moved, turned and
//! bent into place point by point.
//!
//! On the grid a thin drawing costs a lot: a leaf 4 mm thick on cells of
//! 3 mm comes out ragged, full of crumbs and with its pointed tips lost, and
//! simplifying it is slow (a palm of 15 bent fronds: 400 thousand triangles,
//! 1,800 crumbs and 30 minutes of work). Made here it is a few thousand
//! triangles in a fraction of a second, and exact up to the tolerance.
//!
//! The flat sides are cut along a grid of lines (wide apart when nothing
//! bends, about the length a bend may run straight within the tolerance
//! when it does): no triangle is longer than a cell, so bent it stays on the
//! surface. Every point made, and the middle of every triangle, is checked
//! against the exact shape; anything off and the drawing is left to the grid.

use std::collections::HashMap;

use glam::{Quat, Vec2, Vec3};

use crate::mesh::Mesh;
use crate::prim::{Drawing, Prim};
use crate::sdf::Sdf;

/// A drawing at least this many cells thick goes to the grid when it is only
/// a part of an object (it meshes well there, and joins the rest without a
/// seam); thinner ones are made here.
pub(crate) const THIN_CELLS: f32 = 3.0;
/// Most points the outline is traced from (per drawing).
const MOST_SAMPLES: usize = 6_000_000;
/// Most triangles made for one drawing.
const MOST_TRIANGLES: usize = 400_000;
/// Cells of the cutting grid, in cells of the object's grid, when nothing bends.
const FLAT_CUT_CELLS: f32 = 32.0;

enum Step {
    Move { t: Vec3, rot: Quat, s: Vec3 },
    Bend(f32),
}

/// A drawing under moves, turns, scales and bends (outermost first).
pub(crate) struct Part<'a> {
    steps: Vec<Step>,
    art: &'a Drawing,
    half_d: f32,
    /// How much the steps scale it, at least and at most.
    s_min: f32,
    s_max: f32,
}

impl Part<'_> {
    /// Its thickness in the object's space (bends aside).
    pub(crate) fn thickness(&self) -> f32 {
        2.0 * self.half_d * self.s_min
    }

    fn flipped(&self) -> bool {
        self.steps.iter().filter(|s| matches!(s, Step::Move { s, .. } if s.x * s.y * s.z < 0.0)).count() % 2 == 1
    }

    /// From the drawing's own space to the object's.
    fn place(&self, q: Vec3) -> Vec3 {
        self.steps.iter().rev().fold(q, |p, step| match *step {
            Step::Move { t, rot, s } => t + rot * (s * p),
            Step::Bend(k) => unbend(p, k),
        })
    }
}

/// The drawing under `s`, when `s` is one drawing under moves, turns, scales
/// (not flat) and bends only.
pub(crate) fn part(s: &Sdf) -> Option<Part<'_>> {
    let mut steps = Vec::new();
    let (mut s_min, mut s_max) = (1.0f32, 1.0f32);
    let mut node = s;
    loop {
        match node {
            Sdf::Transform { t, rot, s, child, .. } => {
                let a = s.abs();
                if !(a.min_element() > 0.0) || !s.is_finite() {
                    return None;
                }
                s_min *= a.min_element();
                s_max *= a.max_element();
                steps.push(Step::Move { t: *t, rot: *rot, s: *s });
                node = child;
            }
            Sdf::Named { child, .. } => node = child,
            Sdf::Bend { k, child } => {
                if !k.is_finite() {
                    return None;
                }
                steps.push(Step::Bend(*k));
                node = child;
            }
            Sdf::Prim { prim: Prim::Drawing { art, half_d }, .. } => {
                if !(*half_d > 0.0) {
                    return None;
                }
                return Some(Part { steps, art: &**art, half_d: *half_d, s_min, s_max });
            }
            _ => return None,
        }
    }
}

/// The point p with bend(p) = q: the bend turns each point about Z by k times
/// its x (`Sdf::Bend`), so p is q turned back by k times p's own x.
fn unbend(q: Vec3, k: f32) -> Vec3 {
    if k == 0.0 {
        return q;
    }
    let (qx, qy) = (q.x as f64, q.y as f64);
    let k = k as f64;
    let g = |u: f64| u - (k * u).cos() * qx - (k * u).sin() * qy;
    let r = (qx * qx + qy * qy).sqrt();
    // Newton from q's own x (right for gentle bends), else halving: |p.x| <= r,
    // and g(-r) <= 0 <= g(r).
    let mut u = qx;
    let mut ok = false;
    for _ in 0..12 {
        let d = 1.0 + k * (k * u).sin() * qx - k * (k * u).cos() * qy;
        if d.abs() < 1e-9 {
            break;
        }
        let next = u - g(u) / d;
        if !next.is_finite() {
            break;
        }
        let done = (next - u).abs() <= 1e-12 * (1.0 + r);
        u = next;
        if done {
            ok = true;
            break;
        }
    }
    if !ok || g(u).abs() > 1e-9 * (1.0 + r) || u.abs() > r * (1.0 + 1e-9) + 1e-12 {
        let (mut lo, mut hi) = (-r, r);
        for _ in 0..80 {
            let mid = 0.5 * (lo + hi);
            if g(mid) < 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        u = 0.5 * (lo + hi);
    }
    let (s, c) = (k * u).sin_cos();
    Vec3::new((c * qx + s * qy) as f32, (-s * qx + c * qy) as f32, q.z)
}

/// The drawing's outline: closed loops with the inside on their left (outer
/// outlines counterclockwise, holes clockwise), traced on a grid of points
/// `h` apart (marching squares on its exact distance).
fn outline(art: &Drawing, h: f32) -> Option<Vec<Vec<Vec2>>> {
    let o = art.min - Vec2::splat(2.0 * h);
    let size = art.max - art.min + Vec2::splat(4.0 * h);
    let nx = (size.x / h).ceil() as usize + 1;
    let ny = (size.y / h).ceil() as usize + 1;
    if nx.saturating_mul(ny) > MOST_SAMPLES || nx < 2 || ny < 2 {
        return None;
    }
    let at = |i: usize, j: usize| o + Vec2::new(i as f32, j as f32) * h;
    let rows: Vec<usize> = (0..ny).collect();
    let f: Vec<f32> = crate::par::par_map(&rows, |&j| (0..nx).map(|i| art.dist(at(i, j))).collect::<Vec<f32>>()).concat();
    let v = |i: usize, j: usize| f[j * nx + i];
    let inside = |i: usize, j: usize| v(i, j) < 0.0;
    // Edge ids: horizontal (i, j)-(i+1, j) and vertical (i, j)-(i, j+1).
    let hid = |i: usize, j: usize| (j * nx + i) * 2;
    let vid = |i: usize, j: usize| (j * nx + i) * 2 + 1;
    let cross = |a: (usize, usize), b: (usize, usize)| {
        let (fa, fb) = (v(a.0, a.1), v(b.0, b.1));
        let t = (fa / (fa - fb)).clamp(0.0, 1.0);
        at(a.0, a.1).lerp(at(b.0, b.1), t)
    };
    // Directed segments, by the edge they start on: (end edge, start point).
    let mut next: HashMap<usize, (usize, Vec2)> = HashMap::new();
    for j in 0..ny - 1 {
        for i in 0..nx - 1 {
            let c = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
            let ins = c.map(|(a, b)| inside(a, b));
            if ins.iter().all(|&x| x) || ins.iter().all(|&x| !x) {
                continue;
            }
            // Edges counterclockwise round the cell: bottom, right, top, left,
            // each from corner k to corner k+1.
            let ids = [hid(i, j), vid(i + 1, j), hid(i, j + 1), vid(i, j)];
            // Crossings in that order: (edge k, going out or in).
            let mut xs: Vec<(usize, bool)> = Vec::with_capacity(4);
            for k in 0..4 {
                if ins[k] != ins[(k + 1) % 4] {
                    xs.push((k, ins[k]));
                }
            }
            let point = |k: usize| cross(c[k], c[(k + 1) % 4]);
            // Each crossing going out starts a segment that ends at a crossing
            // going in: the one before it, or (a saddle whose middle is
            // inside) the one after it.
            let mid_in = xs.len() == 4 && {
                let m = (v(i, j) + v(i + 1, j) + v(i + 1, j + 1) + v(i, j + 1)) * 0.25;
                m < 0.0
            };
            let n = xs.len();
            for x in 0..n {
                let (k, out) = xs[x];
                if !out {
                    continue;
                }
                let to = if mid_in { (x + 1) % n } else { (x + n - 1) % n };
                let (k2, _) = xs[to];
                if next.insert(ids[k], (ids[k2], point(k))).is_some() {
                    return None;
                }
            }
        }
    }
    let mut loops = Vec::new();
    let mut keys: Vec<usize> = next.keys().copied().collect();
    keys.sort_unstable();
    let mut used = std::collections::HashSet::new();
    for start in keys {
        if used.contains(&start) {
            continue;
        }
        let mut pts = Vec::new();
        let mut e = start;
        loop {
            if !used.insert(e) {
                break;
            }
            let &(to, p) = next.get(&e)?;
            pts.push(p);
            e = to;
        }
        if e != start {
            return None;
        }
        if pts.len() >= 3 {
            loops.push(pts);
        }
    }
    Some(loops)
}

/// A closed loop thinned to the points needed to stay within `eps` of it
/// (Douglas-Peucker from its two farthest points).
fn thin_loop(pts: &[Vec2], eps: f32) -> Vec<Vec2> {
    let n = pts.len();
    let a = 0;
    let b = (0..n).max_by(|&i, &j| pts[i].distance_squared(pts[a]).total_cmp(&pts[j].distance_squared(pts[a]))).unwrap_or(0);
    let mut keep = vec![false; n];
    keep[a] = true;
    keep[b] = true;
    fn run(pts: &[Vec2], from: usize, to: usize, eps: f32, keep: &mut [bool]) {
        let n = pts.len();
        let mut stack = vec![(from, to)];
        while let Some((s, e)) = stack.pop() {
            let (p, q) = (pts[s], pts[e % n]);
            let d = q - p;
            let len = d.length();
            let (mut far, mut at) = (0.0f32, None);
            let mut i = s + 1;
            while i < e {
                let x = pts[i % n];
                let off = if len > 0.0 { (x - p).perp_dot(d).abs() / len } else { x.distance(p) };
                // (Points beyond the ends count by their distance to them.)
                let t = if len > 0.0 { (x - p).dot(d) / (len * len) } else { 0.0 };
                let off = if t < 0.0 { x.distance(p) } else if t > 1.0 { x.distance(q) } else { off };
                if off > far {
                    far = off;
                    at = Some(i);
                }
                i += 1;
            }
            if let Some(i) = at.filter(|_| far > eps) {
                keep[i % n] = true;
                stack.push((s, i));
                stack.push((i, e));
            }
        }
    }
    run(pts, a, b, eps, &mut keep);
    run(pts, b, a + n, eps, &mut keep);
    (0..n).filter(|&i| keep[i]).map(|i| pts[i]).collect()
}

/// Whether any two segments of the loops cross or touch (other than
/// neighbours in one loop at their shared point).
fn loops_cross(loops: &[Vec<Vec2>]) -> bool {
    let segs: Vec<(usize, usize, Vec2, Vec2)> = loops
        .iter()
        .enumerate()
        .flat_map(|(l, pts)| (0..pts.len()).map(move |i| (l, i, pts[i], pts[(i + 1) % pts.len()])))
        .collect();
    if segs.is_empty() {
        return false;
    }
    let (lo, hi) = segs.iter().fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(lo, hi), s| (lo.min(s.2.min(s.3)), hi.max(s.2.max(s.3))));
    let n = ((segs.len() as f32).sqrt().ceil() as usize).clamp(1, 1024);
    let cell = ((hi - lo) / n as f32).max(Vec2::splat(1e-12));
    let mut grid: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (k, s) in segs.iter().enumerate() {
        let a = ((s.2.min(s.3) - lo) / cell).floor().as_uvec2().min(glam::UVec2::splat(n as u32 - 1));
        let b = ((s.2.max(s.3) - lo) / cell).floor().as_uvec2().min(glam::UVec2::splat(n as u32 - 1));
        for y in a.y..=b.y {
            for x in a.x..=b.x {
                grid.entry((x as usize, y as usize)).or_default().push(k);
            }
        }
    }
    let orient = |a: Vec2, b: Vec2, c: Vec2| (b - a).perp_dot(c - a);
    let on = |a: Vec2, b: Vec2, p: Vec2| p.cmpge(a.min(b)).all() && p.cmple(a.max(b)).all();
    for list in grid.values() {
        for (x, &i) in list.iter().enumerate() {
            for &j in &list[x + 1..] {
                let (si, sj) = (&segs[i], &segs[j]);
                if si.0 == sj.0 {
                    let len = loops[si.0].len();
                    if (si.1 + 1) % len == sj.1 || (sj.1 + 1) % len == si.1 {
                        continue;
                    }
                }
                let (a, b, c, d) = (si.2, si.3, sj.2, sj.3);
                let (o1, o2, o3, o4) = (orient(a, b, c), orient(a, b, d), orient(c, d, a), orient(c, d, b));
                if ((o1 > 0.0) != (o2 > 0.0) && (o3 > 0.0) != (o4 > 0.0) && o1 != 0.0 && o2 != 0.0 && o3 != 0.0 && o4 != 0.0)
                    || (o1 == 0.0 && on(a, b, c))
                    || (o2 == 0.0 && on(a, b, d))
                    || (o3 == 0.0 && on(c, d, a))
                    || (o4 == 0.0 && on(c, d, b))
                {
                    return true;
                }
            }
        }
    }
    false
}

/// The index of the band of `lines` (sorted) that x falls in.
fn band(lines: &[f32], x: f32) -> usize {
    lines.partition_point(|&l| l <= x).saturating_sub(1).min(lines.len() - 2)
}

/// The loops with a point added wherever they cross one of the lines.
fn split_at_lines(loops: &[Vec<Vec2>], xs: &[f32], ys: &[f32]) -> Vec<Vec<Vec2>> {
    loops
        .iter()
        .map(|pts| {
            let mut out = Vec::with_capacity(pts.len() * 2);
            for i in 0..pts.len() {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                out.push(a);
                let mut cuts: Vec<(f32, Vec2)> = Vec::new();
                let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
                for &x in &xs[xs.partition_point(|&l| l <= x0)..xs.partition_point(|&l| l < x1)] {
                    if x > x0 && x < x1 {
                        let t = (x - a.x) / (b.x - a.x);
                        cuts.push((t, Vec2::new(x, a.y + (b.y - a.y) * t)));
                    }
                }
                let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
                for &y in &ys[ys.partition_point(|&l| l <= y0)..ys.partition_point(|&l| l < y1)] {
                    if y > y0 && y < y1 {
                        let t = (y - a.y) / (b.y - a.y);
                        cuts.push((t, Vec2::new(a.x + (b.x - a.x) * t, y)));
                    }
                }
                cuts.sort_by(|p, q| p.0.total_cmp(&q.0));
                out.extend(cuts.into_iter().map(|c| c.1));
            }
            // (Two cuts at one spot, or a cut on a point: once.)
            out.dedup();
            while out.len() > 1 && out.first() == out.last() {
                out.pop();
            }
            out
        })
        .collect()
}

/// Whether p is inside the loops (nonzero winding).
fn inside_loops(loops: &[Vec<Vec2>], p: Vec2) -> bool {
    let mut w = 0;
    for pts in loops {
        for i in 0..pts.len() {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            let left = (b - a).perp_dot(p - a);
            if a.y <= p.y {
                if b.y > p.y && left > 0.0 {
                    w += 1;
                }
            } else if b.y <= p.y && left < 0.0 {
                w -= 1;
            }
        }
    }
    w != 0
}

/// The flat side cut into triangles: the loops' inside, cut along the grid of
/// lines `xs` by `ys` (more x lines are added through loops that would fall
/// wholly inside one cell). Returns the loops with the cutting points added
/// (the walls' points) and the triangles as corner points, counterclockwise.
fn cap(loops: &[Vec<Vec2>], mut xs: Vec<f32>, ys: Vec<f32>) -> Option<(Vec<Vec<Vec2>>, Vec<[Vec2; 3]>)> {
    for _round in 0..6 {
        let split = split_at_lines(loops, &xs, &ys);
        let cols = xs.len() - 1;
        let cell_of = |p: Vec2, q: Vec2| {
            let m = (p + q) * 0.5;
            band(&ys, m.y) * cols + band(&xs, m.x)
        };
        // Each cell's pieces of outline: runs from where a loop comes into the
        // cell to where it leaves.
        let mut runs: HashMap<usize, Vec<Vec<Vec2>>> = HashMap::new();
        let mut whole: Vec<f32> = Vec::new();
        for pts in &split {
            let n = pts.len();
            let seg_cell: Vec<usize> = (0..n).map(|i| cell_of(pts[i], pts[(i + 1) % n])).collect();
            let Some(first) = (0..n).find(|&i| seg_cell[i] != seg_cell[(i + n - 1) % n]) else {
                // Wholly in one cell: a line through it (for the next round).
                let (lo, hi) = pts.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| (lo.min(p.x), hi.max(p.x)));
                whole.push((lo + hi) * 0.5);
                continue;
            };
            let mut i = first;
            loop {
                let c = seg_cell[i];
                let mut run = vec![pts[i]];
                while seg_cell[i] == c {
                    i = (i + 1) % n;
                    run.push(pts[i]);
                    if i == first {
                        break;
                    }
                }
                runs.entry(c).or_default().push(run);
                if i == first {
                    break;
                }
            }
        }
        if !whole.is_empty() {
            xs.extend(whole);
            xs.sort_by(f32::total_cmp);
            xs.dedup();
            continue;
        }
        let mut tris = Vec::new();
        for cy in 0..ys.len() - 1 {
            for cx in 0..cols {
                let (x0, x1, y0, y1) = (xs[cx], xs[cx + 1], ys[cy], ys[cy + 1]);
                let corners = [Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)];
                let (w, h) = (x1 - x0, y1 - y0);
                let Some(cell_runs) = runs.get(&(cy * cols + cx)) else {
                    if inside_loops(loops, Vec2::new((x0 + x1) * 0.5, (y0 + y1) * 0.5)) {
                        tris.push([corners[0], corners[1], corners[2]]);
                        tris.push([corners[0], corners[2], corners[3]]);
                    }
                    continue;
                };
                // Where a point on the cell's edge lies along it, counterclockwise
                // from the lower left corner.
                let along = |p: Vec2| -> Option<f32> {
                    if p.y == y0 {
                        Some(p.x - x0)
                    } else if p.x == x1 {
                        Some(w + p.y - y0)
                    } else if p.y == y1 {
                        Some(w + h + x1 - p.x)
                    } else if p.x == x0 {
                        Some(2.0 * w + h + y1 - p.y)
                    } else {
                        None
                    }
                };
                let corner_at = [0.0, w, w + h, 2.0 * w + h];
                let starts: Vec<f32> = cell_runs.iter().map(|r| along(r[0])).collect::<Option<_>>()?;
                let ends: Vec<f32> = cell_runs.iter().map(|r| along(*r.last().unwrap())).collect::<Option<_>>()?;
                let per = 2.0 * (w + h);
                let mut used = vec![false; cell_runs.len()];
                for first in 0..cell_runs.len() {
                    if used[first] {
                        continue;
                    }
                    let mut poly: Vec<Vec2> = Vec::new();
                    let mut r = first;
                    loop {
                        used[r] = true;
                        poly.extend_from_slice(&cell_runs[r]);
                        // On along the cell's edge to the next run's start.
                        let from = ends[r];
                        let gap = |t: f32| (t - from).rem_euclid(per);
                        let nr = (0..cell_runs.len()).filter(|&k| gap(starts[k]) > 0.0).min_by(|&a, &b| gap(starts[a]).total_cmp(&gap(starts[b])))?;
                        let mut cs: Vec<(f32, Vec2)> = (0..4).map(|k| (gap(corner_at[k]), corners[k])).filter(|c| c.0 > 0.0 && c.0 < gap(starts[nr])).collect();
                        cs.sort_by(|a, b| a.0.total_cmp(&b.0));
                        poly.extend(cs.into_iter().map(|c| c.1));
                        if nr == first {
                            break;
                        }
                        if used[nr] {
                            return None;
                        }
                        r = nr;
                    }
                    poly.dedup();
                    while poly.len() > 1 && poly.first() == poly.last() {
                        poly.pop();
                    }
                    if poly.len() < 3 {
                        continue;
                    }
                    // (From the first corner, in f64: a sliver's area is lost
                    // in the size of the coordinates otherwise.)
                    let o = poly[0].as_dvec2();
                    let area = (0..poly.len()).map(|i| (poly[i].as_dvec2() - o).perp_dot(poly[(i + 1) % poly.len()].as_dvec2() - o)).sum::<f64>() as f32;
                    if area <= 0.0 {
                        // A sliver of no size where an outline runs along the
                        // cell's edge: nothing to fill.
                        if area.abs() <= 1e-9 * per * per {
                            continue;
                        }
                        return None;
                    }
                    for [a, b, c] in crate::ear_clip(&poly)? {
                        tris.push([poly[a], poly[b], poly[c]]);
                    }
                }
            }
        }
        return Some((split, tris));
    }
    None
}

/// The drawing made straight from its outline, in the object's space: None
/// when it cannot be made within `tol` (the caller uses the grid). `cell`:
/// the object's grid cell; `look`: its color and material.
pub(crate) fn mesh(part: &Part, whole: &Sdf, cell: f32, tol: f32, look: ([f32; 3], u32)) -> Option<Mesh> {
    let art = part.art;
    let scale = part.s_max.max(1e-12);
    // In the drawing's own units.
    let tol_d = tol / scale;
    let thinnest = art.thinnest_line().unwrap_or(f32::INFINITY);
    let ext = art.max - art.min;
    if !(ext.max_element() > 0.0) || !ext.is_finite() {
        return None;
    }
    let floor = (ext.x * ext.y / MOST_SAMPLES as f32).sqrt().max(ext.max_element() / 20_000.0);
    let h = tol_d.min(thinnest * 0.25).max(floor);
    let raw = outline(art, h)?;
    if raw.is_empty() {
        return None;
    }
    // Thinned within most of the tolerance (the tracing is good to a small
    // part of a step, and a bend may sag by a quarter of it), less where that
    // makes outlines cross.
    let mut eps = tol_d * 0.7;
    let loops = loop {
        let l: Vec<Vec<Vec2>> = raw.iter().map(|p| thin_loop(p, eps)).filter(|p| p.len() >= 3).collect();
        if !loops_cross(&l) {
            break l;
        }
        eps *= 0.25;
        if eps < h * 0.01 {
            return None;
        }
    };
    if loops.is_empty() {
        return None;
    }
    // How far a straight piece may run where it bends: the sag of an arc of
    // length L bent at k is about L^2 k / 8.
    let bends: Vec<f32> = part.steps.iter().filter_map(|s| if let Step::Bend(k) = s { Some(k.abs()) } else { None }).collect();
    let flat_cut = cell * FLAT_CUT_CELLS / scale;
    // How fast the bend's x (the way it bends along) changes along the
    // drawing's x and y: with one bend and only moves, turns and scales
    // under it, cuts are needed only across that way.
    let (along_x, along_y) = match part.steps.iter().position(|s| matches!(s, Step::Bend(_))) {
        Some(i) if bends.len() == 1 => {
            let map = |v: Vec3| part.steps[i + 1..].iter().rev().fold(v, |v, s| if let Step::Move { rot, s, .. } = s { *rot * (*s * v) } else { v });
            (map(Vec3::X).x.abs(), map(Vec3::Y).x.abs())
        }
        _ => (1.0, 1.0),
    };
    let mut cut = if bends.iter().any(|&k| k > 0.0) {
        let k = bends.iter().copied().fold(0.0f32, f32::max);
        // (Per unit of the bend's own space: scaled like the drawing, roughly.)
        (8.0 * tol_d * 0.25 / (k * scale)).sqrt()
    } else {
        flat_cut
    };
    let (lo, hi) = loops.iter().flatten().fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    // Where the lines fall (a share of a step): moved when an outline only
    // grazes one and leaves a sliver too small to cut.
    let offsets = [(0.4137f32, 0.2913f32), (0.1731, 0.6271), (0.7319, 0.0853), (0.5531, 0.8467)];
    let mut shift = 0;
    let mut tries = 0;
    while tries < 4 {
        let cut_d = cut.max(h * 4.0);
        // Spacing along each of the drawing's axes: the bend's within `cut`.
        // (Across a bend nothing needs cutting: one band, up to a few times
        // the flat spacing, keeps the pieces small enough to cut fast.)
        let across = if bends.is_empty() { flat_cut } else { flat_cut * 4.0 };
        let step = |along: f32| if along * across <= cut_d { across } else { (cut_d / along).max(h * 4.0) };
        let (sx, sy) = (step(along_x), step(along_y));
        let lines = |lo: f32, hi: f32, step: f32, off: f32| -> Vec<f32> {
            let n = (((hi - lo) / step).ceil() as usize + 2).min(100_000);
            (0..=n).map(|i| lo - step * off + step * i as f32).collect()
        };
        let (ox, oy) = offsets[shift % offsets.len()];
        let xs = lines(lo.x, hi.x, sx, ox);
        let ys = lines(lo.y, hi.y, sy, oy);
        if xs.len() * ys.len() > 4_000_000 {
            return None;
        }
        let made = cap(&loops, xs, ys).and_then(|(walls, tris)| build(part, &walls, &tris, look));
        let Some(m) = made else {
            shift += 1;
            if shift >= offsets.len() {
                return None;
            }
            continue;
        };
        if m.triangle_count() > MOST_TRIANGLES {
            return None;
        }
        // Every point and every triangle's middle on the surface.
        let pos: Vec<Vec3> = m.positions.iter().map(|p| Vec3::from(*p)).collect();
        let mids = m.indices.chunks_exact(3).map(|t| (pos[t[0] as usize] + pos[t[1] as usize] + pos[t[2] as usize]) / 3.0);
        let off = pos.iter().copied().chain(mids).map(|p| whole.sample(p).d.abs()).fold(0.0f32, f32::max);
        if off <= tol {
            let mut m = m;
            // Each point's normal: the drawing's own field's slope there.
            let e = cell * 0.05;
            m.normals = pos
                .iter()
                .map(|&p| {
                    let d = |o: Vec3| whole.sample(p + o).d - whole.sample(p - o).d;
                    Vec3::new(d(Vec3::X * e), d(Vec3::Y * e), d(Vec3::Z * e)).normalize_or(Vec3::Y).into()
                })
                .collect();
            return Some(m);
        }
        if bends.is_empty() {
            return None;
        }
        cut *= 0.5;
        tries += 1;
    }
    None
}

/// The 3D mesh: both flat sides (the triangles at -half_d and +half_d) and
/// a wall along every loop, placed.
fn build(part: &Part, walls: &[Vec<Vec2>], tris: &[[Vec2; 3]], look: ([f32; 3], u32)) -> Option<Mesh> {
    let mut ids: HashMap<(u32, u32), u32> = HashMap::new();
    let mut flat: Vec<Vec2> = Vec::new();
    let mut id = |p: Vec2| *ids.entry((p.x.to_bits(), p.y.to_bits())).or_insert_with(|| {
        flat.push(p);
        flat.len() as u32 - 1
    });
    let mut idx: Vec<[u32; 3]> = Vec::new();
    for t in tris {
        let v = t.map(&mut id);
        if v[0] != v[1] && v[1] != v[2] && v[0] != v[2] {
            idx.push(v);
        }
    }
    let mut sides: Vec<[u32; 2]> = Vec::new();
    for pts in walls {
        for i in 0..pts.len() {
            let (a, b) = (id(pts[i]), id(pts[(i + 1) % pts.len()]));
            if a != b {
                sides.push([a, b]);
            }
        }
    }
    // Every wall's edge on exactly one edge of the top side (else a crack: a
    // sliver too small to cut, where an outline grazes a line).
    let mut cap_edges: HashMap<(u32, u32), u32> = HashMap::new();
    for t in &idx {
        for k in 0..3 {
            *cap_edges.entry((t[k], t[(k + 1) % 3])).or_default() += 1;
        }
    }
    if sides.iter().any(|&[a, b]| cap_edges.get(&(a, b)) != Some(&1) || cap_edges.contains_key(&(b, a))) {
        return None;
    }
    let hd = part.half_d;
    let mut m = Mesh::default();
    for p in &flat {
        for z in [-hd, hd] {
            let q = part.place(Vec3::new(p.x, p.y, z));
            if !q.is_finite() {
                return None;
            }
            m.positions.push(q.into());
        }
    }
    let flip = part.flipped();
    let mut tri = |a: u32, b: u32, c: u32| {
        if flip {
            m.indices.extend([a, c, b]);
        } else {
            m.indices.extend([a, b, c]);
        }
    };
    for &[a, b, c] in &idx {
        tri(2 * a + 1, 2 * b + 1, 2 * c + 1);
        tri(2 * a, 2 * c, 2 * b);
    }
    for &[a, b] in &sides {
        tri(2 * a, 2 * b, 2 * b + 1);
        tri(2 * a, 2 * b + 1, 2 * a + 1);
    }
    let n = m.positions.len();
    m.normals = vec![[0.0, 1.0, 0.0]; n];
    m.colors = vec![look.0; n];
    m.materials = vec![look.1; n];
    m.face_materials = vec![look.1; m.indices.len() / 3];
    Some(m)
}

/// The drawings in `shape` thinner than `most` (in the object's space) that
/// this module cannot make (painted, twisted, mirrored...), with their
/// thickness: they go to the grid.
pub(crate) fn thin_drawings(shape: &Sdf, scale: f32, most: f32, out: &mut Vec<f32>) {
    match shape {
        Sdf::Prim { prim: Prim::Drawing { half_d, .. }, .. } => {
            let t = 2.0 * half_d * scale;
            if t < most {
                out.push(t);
            }
        }
        Sdf::Transform { s, child, .. } => thin_drawings(child, scale * s.abs().min_element(), most, out),
        Sdf::Prim { .. } | Sdf::Empty => {}
        other => {
            let mut kids: Vec<&Sdf> = Vec::new();
            match other {
                Sdf::Named { child, .. }
                | Sdf::Mirror { child, .. }
                | Sdf::Repeat { child, .. }
                | Sdf::RadialRepeat { child, .. }
                | Sdf::Slice { child, .. }
                | Sdf::Twist { child, .. }
                | Sdf::Bend { child, .. }
                | Sdf::Lift { child, .. }
                | Sdf::Warp { child, .. }
                | Sdf::Round { child, .. }
                | Sdf::Shell { child, .. }
                | Sdf::Displace { child, .. }
                | Sdf::Band { child, .. } => kids.push(child),
                Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => kids.extend(children.iter()),
                Sdf::Subtract { base, cut, .. } => kids.extend([&**base, &**cut]),
                // A paint region is never meshed: only where the surface
                // is inside it counts, however thin (floor tape 4 cm deep
                // was said to come out ragged).
                Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => kids.push(base),
                _ => {}
            }
            for k in kids {
                thin_drawings(k, scale, most, out);
            }
        }
    }
}

/// Pairs of vertices (in the mesh `rest` with the slabs `ms` appended after
/// it, in order) where a slab touches the rest or another slab: one piece
/// with it. One pair per slab and spot (cells twice `cell` across).
pub(crate) fn joins(rest_mesh: &Mesh, rest: &Sdf, ms: &[Mesh], parts: &[Sdf], cell: f32) -> Vec<[u32; 2]> {
    let mut out = Vec::new();
    let mut base = rest_mesh.positions.len() as u32;
    let bases: Vec<u32> = ms
        .iter()
        .map(|m| {
            let b = base;
            base += m.positions.len() as u32;
            b
        })
        .collect();
    let boxes: Vec<(Vec3, Vec3)> = ms
        .iter()
        .map(|m| m.positions.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| (lo.min(Vec3::from(*p)), hi.max(Vec3::from(*p)))))
        .collect();
    let rest_pos: Vec<Vec3> = rest_mesh.positions.iter().map(|p| Vec3::from(*p)).collect();
    let nearest = |pts: &[Vec3], q: Vec3| pts.iter().enumerate().min_by(|a, b| a.1.distance_squared(q).total_cmp(&b.1.distance_squared(q))).map(|x| x.0 as u32);
    let found: Vec<Vec<[u32; 2]>> = crate::par::par_map(&(0..ms.len()).collect::<Vec<_>>(), |&i| {
        let mut out = Vec::new();
        let pos: Vec<Vec3> = ms[i].positions.iter().map(|p| Vec3::from(*p)).collect();
        let mut done = std::collections::HashSet::new();
        if !rest_pos.is_empty() {
            for (v, &p) in pos.iter().enumerate() {
                if rest.sample(p).d > cell * 0.5 || !done.insert((p / (cell * 2.0)).floor().as_ivec3().to_array()) {
                    continue;
                }
                if let Some(r) = nearest(&rest_pos, p) {
                    out.push([bases[i] + v as u32, r]);
                }
            }
        }
        // Slabs after this one that it touches (their boxes first).
        for j in i + 1..ms.len() {
            let (a, b) = (boxes[i], boxes[j]);
            if a.0.cmpgt(b.1 + Vec3::splat(cell)).any() || b.0.cmpgt(a.1 + Vec3::splat(cell)).any() {
                continue;
            }
            let other: Vec<Vec3> = ms[j].positions.iter().map(|p| Vec3::from(*p)).collect();
            let touch = pos.iter().position(|p| p.cmpge(b.0 - Vec3::splat(cell)).all() && p.cmple(b.1 + Vec3::splat(cell)).all() && parts[j].sample(*p).d <= cell * 0.5);
            if let (Some(v), Some(w)) = (touch, touch.and_then(|v| nearest(&other, pos[v]))) {
                out.push([bases[i] + v as u32, bases[j] + w]);
            }
        }
        out
    });
    for f in found {
        out.extend(f);
    }
    out
}

/// Which parts of a plain union are made here.
pub(crate) enum Choice {
    /// All of it (one drawing, or thin drawings only).
    All(Vec<Sdf>),
    /// The thin drawings here, the rest on the grid.
    Some { slabs: Vec<Sdf>, rest: Sdf },
    None,
}

/// The parts of `shape` made here: drawings under moves, turns, scales and
/// bends only, thinner than `THIN_CELLS` cells (or the whole shape when it
/// is one drawing).
pub(crate) fn choose(shape: &Sdf, cell: f32) -> Choice {
    let parts = crate::union_parts(shape);
    let one = parts.len() == 1;
    let (slabs, rest): (Vec<Sdf>, Vec<Sdf>) = parts.into_iter().partition(|p| part(p).is_some_and(|d| one || d.thickness() < cell * THIN_CELLS));
    if slabs.is_empty() {
        Choice::None
    } else if rest.is_empty() {
        Choice::All(slabs)
    } else {
        Choice::Some { slabs, rest: Sdf::Union { children: rest, k: 0.0 } }
    }
}

/// The slabs' meshes, each in the object's space (None when any cannot be made).
pub(crate) fn mesh_all(slabs: &[Sdf], cell: f32, tol: f32) -> Option<Vec<Mesh>> {
    let made = crate::par::par_map(slabs, |s| {
        let p = part(s)?;
        let look = s.sample(Vec3::ZERO);
        mesh(&p, s, cell, tol, (look.c.to_array(), look.m))
    });
    made.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unbend_undoes_the_bend() {
        for &k in &[0.5f32, 2.2, -3.0] {
            for &q in &[Vec3::new(0.7, 0.003, 0.1), Vec3::new(-0.2, -0.01, 0.0), Vec3::new(0.3, 0.2, -0.4)] {
                let p = unbend(q, k);
                let (sn, cs) = (k * p.x).sin_cos();
                let back = Vec3::new(cs * p.x - sn * p.y, sn * p.x + cs * p.y, p.z);
                assert!(back.distance(q) < 1e-5, "k {k} q {q} p {p} back {back}");
            }
        }
    }

    #[test]
    fn thinning_keeps_a_square() {
        let mut pts = Vec::new();
        for i in 0..40 {
            let t = i as f32 / 10.0;
            let p = match i / 10 {
                0 => Vec2::new(t, 0.0),
                1 => Vec2::new(1.0, t - 1.0),
                2 => Vec2::new(3.0 - t, 1.0),
                _ => Vec2::new(0.0, 4.0 - t),
            };
            pts.push(p);
        }
        assert_eq!(thin_loop(&pts, 0.01).len(), 4);
    }
}

