//! Rounded extrudes made straight from their outline, with no grid: rings of
//! the outline moved in, stacked up the rounded edge.
//!
//! An extrude with rounded edges (a key cap, a trackpad, a phone) seen through
//! the grid comes out as fans and slivers: a round thinner than about one
//! cell cannot be simplified away, so it leaves a strip of tiny triangles all
//! along every edge (78 keys rounded by one cell: 26,670 triangles). Its shape
//! is known exactly instead. At any height the field's cross-section is the
//! outline moved in by how far the round has turned there (for a convex
//! outline, each side moved in and the corners where they meet), so the
//! surface is a stack of such rings: one at the top and bottom of the
//! straight side, a few up each round (as many as the tolerance asks), and a
//! flat cap inside the last one. The outline itself is thinned first to the
//! tolerance (a rounded rectangle's 36 corners to about 12 on a small key).
//!
//! Made for a convex outline with a round under half the depth, alone or as
//! a union of such pieces apart from each other (a keyboard); anything else is
//! left to the grid.

use glam::{Quat, Vec2, Vec3};

use crate::mesh::{Field, Mesh};
use crate::prim::Prim;
use crate::sdf::Sdf;

/// The most pieces a union may have here (each pair is checked for touching).
const MOST_PIECES: usize = 2000;
/// The most rows up one round.
const MOST_ROWS: usize = 12;

/// The shape made exactly when it is a rounded extrude, or a union of rounded
/// extrudes apart from each other; None for anything else. `tol` is how far
/// the mesh may stray from the true surface (in the shape's units).
pub(crate) fn exact(shape: &Sdf, field: &Field, tol: f32) -> Option<Mesh> {
    let pieces = pieces(shape, tol)?;
    // Each piece's one color and material, from a point inside it.
    let looks = field.sample_whole(&pieces.iter().map(|p| p.inside).collect::<Vec<_>>());
    let mut all = Mesh::default();
    for (p, s) in pieces.into_iter().zip(looks) {
        let mut m = p.mesh;
        m.colors = vec![s.c.to_array(); m.positions.len()];
        m.materials = vec![s.m; m.positions.len()];
        m.face_materials = vec![s.m; m.triangle_count()];
        all.append(m);
    }
    Some(all)
}

/// Whether `exact` makes this shape (so its rounds cost no strips of small
/// triangles).
pub(crate) fn makes(shape: &Sdf, tol: f32) -> bool {
    pieces(shape, tol).is_some()
}

/// The pieces made (`exact` without their look).
fn pieces(shape: &Sdf, tol: f32) -> Option<Vec<Piece>> {
    let mut node = shape;
    loop {
        match node {
            Sdf::Named { child, .. } | Sdf::Picture { base: child, .. } => node = child,
            _ => break,
        }
    }
    let parts: Vec<&Sdf> = match node {
        Sdf::Union { children, k } if *k == 0.0 => children.iter().collect(),
        other => vec![other],
    };
    if parts.is_empty() || parts.len() > MOST_PIECES {
        return None;
    }
    let pieces: Vec<Piece> = parts.iter().map(|p| piece(p, tol)).collect::<Option<_>>()?;
    // Apart: no two pieces' boxes meet (where they do, the union's surface is
    // not each one's surface).
    let boxes: Vec<crate::bounds::Aabb> = parts.iter().map(|p| crate::bounds::bounds(p)).collect();
    for i in 0..boxes.len() {
        for j in i + 1..boxes.len() {
            let (a, b) = (&boxes[i], &boxes[j]);
            if a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y && a.min.z <= b.max.z && b.min.z <= a.max.z {
                return None;
            }
        }
    }
    Some(pieces)
}

struct Piece {
    /// Positions, normals and triangles (no look yet).
    mesh: Mesh,
    /// A point inside it.
    inside: Vec3,
}

/// One rounded extrude under its transforms, made.
fn piece(shape: &Sdf, tol: f32) -> Option<Piece> {
    let mut node = shape;
    let mut chain: Vec<(Vec3, Quat, Vec3)> = Vec::new();
    enum Kind<'a> {
        Extrude(Vec<Vec2>, f32, f32),
        Box(&'a Vec3, f32),
        Cylinder(f32, f32, f32),
    }
    let kind = loop {
        match node {
            Sdf::Transform { t, rot, s, child, .. } => {
                chain.push((*t, *rot, *s));
                node = child;
            }
            Sdf::Named { child, .. } => node = child,
            Sdf::Prim { prim: Prim::Extrude { poly, half_d, round }, .. } if *round > 0.0 => break Kind::Extrude(poly.corners()?, *half_d, *round),
            Sdf::Prim { prim: Prim::Box { half, round }, .. } if *round > 0.0 => break Kind::Box(half, *round),
            Sdf::Prim { prim: Prim::Cylinder { r, half_h, round }, .. } if *round > 0.0 => break Kind::Cylinder(*r, *half_h, *round),
            _ => return None,
        }
    };
    // The tolerance in the piece's own units (a scaled-down piece may stray
    // less before scaling).
    let grow = chain.iter().map(|(_, _, s)| s.abs().max_element()).product::<f32>();
    if !(grow > 0.0) {
        return None;
    }
    let tol = tol / grow;
    let ((pos, nor, tris), middle) = match kind {
        Kind::Extrude(outline, half, round) => {
            let centroid = outline.iter().copied().sum::<Vec2>() / outline.len() as f32;
            (local(&outline, half, round, tol)?, centroid.extend(0.0))
        }
        Kind::Box(half, round) => (rounded_box(*half, round, tol)?, Vec3::ZERO),
        // Made round Z, then turned so Z goes up Y (x, y, z to y, z, x: a
        // turn, not a mirror).
        Kind::Cylinder(r, half, round) => {
            let (p, n, t) = rounded_cylinder(r, half, round, tol)?;
            let yzx = |v: Vec3| Vec3::new(v.y, v.z, v.x);
            ((p.into_iter().map(yzx).collect(), n.into_iter().map(yzx).collect(), t), Vec3::ZERO)
        }
    };
    let place = |q: Vec3| chain.iter().rev().fold(q, |q, (t, rot, s)| *t + *rot * (*s * q));
    let turn = |n: Vec3| chain.iter().rev().fold(n, |n, (_, rot, s)| *rot * (n / *s)).normalize_or_zero();
    let mirrored = chain.iter().map(|(_, _, s)| s.x * s.y * s.z).product::<f32>() < 0.0;
    let mut mesh = Mesh::default();
    mesh.positions = pos.iter().map(|&p| place(p).into()).collect();
    mesh.normals = nor.iter().map(|&n| turn(n).into()).collect();
    mesh.indices = tris.iter().flat_map(|&[a, b, c]| if mirrored { [a, c, b] } else { [a, b, c] }).collect();
    // Flat caps cut into fat triangles (one look all over: always safe here).
    mesh.colors = vec![[1.0; 3]; mesh.positions.len()];
    mesh.materials = vec![0; mesh.positions.len()];
    mesh.face_materials = vec![0; mesh.triangle_count()];
    crate::flip::improve(&mut mesh);
    Some(Piece { mesh, inside: place(middle) })
}

/// A rounded extrude in its own frame (outline in XY, depth along Z from
/// `-half` to `half`): positions, normals, triangles facing out. None when the
/// outline is not convex or the round does not fit.
#[allow(clippy::type_complexity)]
fn local(outline: &[Vec2], half: f32, round: f32, tol: f32) -> Option<(Vec<Vec3>, Vec<Vec3>, Vec<[u32; 3]>)> {
    if !(round < half) || outline.len() < 3 || outline.len() > 4000 {
        return None;
    }
    let mut pts = outline.to_vec();
    let area: f32 = (0..pts.len()).map(|i| pts[i].perp_dot(pts[(i + 1) % pts.len()])).sum();
    if area < 0.0 {
        pts.reverse();
    }
    let pts = thin(&pts, tol);
    let n = pts.len();
    if n < 3 {
        return None;
    }
    // Each side's inward normal, each corner's way in (moved in by s, the
    // corner goes s times this far) and its outward normal.
    let side_in: Vec<Vec2> = (0..n).map(|i| (pts[(i + 1) % n] - pts[i]).perp().normalize_or_zero()).collect();
    if side_in.iter().any(|v| *v == Vec2::ZERO) {
        return None;
    }
    let mut way_in = Vec::with_capacity(n);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b) = (side_in[(i + n - 1) % n], side_in[i]);
        // Convex: every corner turns left.
        if a.perp_dot(b) < -1e-6 || a.dot(b) < -0.99 {
            return None;
        }
        way_in.push((a + b) / (1.0 + a.dot(b)));
        out.push(-(a + b).normalize());
    }
    // The outline moved in all the way still has every side, each the same way.
    let inner: Vec<Vec2> = (0..n).map(|i| pts[i] + way_in[i] * round).collect();
    for i in 0..n {
        let (e0, e1) = (pts[(i + 1) % n] - pts[i], inner[(i + 1) % n] - inner[i]);
        if e1.dot(e0) <= 1e-4 * e0.length_squared() {
            return None;
        }
    }
    let caps = crate::ear_clip(&inner)?;
    Some(stack(n, &|s, i| pts[i] + way_in[i] * s, &out, half, round, tol, Cap::Triangles(caps)))
}

/// How a stack's flat ends are cut.
enum Cap {
    /// These triangles of the last ring's corners (counter-clockwise).
    Triangles(Vec<[usize; 3]>),
    /// A fan from this middle point (a circle: every triangle the same).
    Middle(Vec2),
}

/// Rings of `n` corners stacked up a rounded extrude's side: `ring(s, i)` is
/// corner `i` of the outline moved in by `s`, `out[i]` its outward normal.
/// Rings from the bottom cap's edge up the round, the straight side, and up
/// the top round to the top cap's edge; the caps inside the last rings.
#[allow(clippy::type_complexity)]
fn stack(n: usize, ring: &dyn Fn(f32, usize) -> Vec2, out: &[Vec2], half: f32, round: f32, tol: f32, cap: Cap) -> (Vec<Vec3>, Vec<Vec3>, Vec<[u32; 3]>) {
    let rows = steps(round, tol, std::f32::consts::FRAC_PI_2);
    // (inset, z, normal z, how much of the normal is sideways); the rows
    // inside the round pushed out (see `out_by`), its two ends on the flats.
    let mut rings: Vec<(f32, f32, f32, f32)> = Vec::new();
    let flat = half - round;
    let g = out_by(std::f32::consts::FRAC_PI_2 / rows as f32);
    let at = |j: usize| {
        let a = std::f32::consts::FRAC_PI_2 * j as f32 / rows as f32;
        let r = if j == 0 || j == rows { round } else { round * g };
        (round - r * a.cos(), r * a.sin(), a.sin(), a.cos())
    };
    for j in (0..=rows).rev() {
        let (s, up, nz, side) = at(j);
        rings.push((s, -flat - up, -nz, side));
    }
    for j in 0..=rows {
        let (s, up, nz, side) = at(j);
        rings.push((s, flat + up, nz, side));
    }
    let mut pos = Vec::with_capacity(rings.len() * n + 2);
    let mut nor = Vec::with_capacity(rings.len() * n + 2);
    for &(s, z, nz, side) in &rings {
        for i in 0..n {
            pos.push(ring(s, i).extend(z));
            nor.push((out[i] * side).extend(nz));
        }
    }
    let mut tris: Vec<[u32; 3]> = Vec::new();
    let at = |r: usize, i: usize| (r * n + i % n) as u32;
    for r in 0..rings.len() - 1 {
        for i in 0..n {
            tris.push([at(r, i), at(r, i + 1), at(r + 1, i + 1)]);
            tris.push([at(r, i), at(r + 1, i + 1), at(r + 1, i)]);
        }
    }
    let top = rings.len() - 1;
    match cap {
        Cap::Triangles(caps) => {
            for &[a, b, c] in &caps {
                tris.push([at(0, a), at(0, c), at(0, b)]);
                tris.push([at(top, a), at(top, b), at(top, c)]);
            }
        }
        Cap::Middle(m) => {
            let (bottom, up) = (pos.len() as u32, pos.len() as u32 + 1);
            pos.push(m.extend(-half));
            nor.push(Vec3::NEG_Z);
            pos.push(m.extend(half));
            nor.push(Vec3::Z);
            for i in 0..n {
                tris.push([bottom, at(0, i + 1), at(0, i)]);
                tris.push([up, at(top, i), at(top, i + 1)]);
            }
        }
    }
    (pos, nor, tris)
}

/// A rounded cylinder in an extrude's frame (round in XY, `half` along Z):
/// rings of circles, as many corners round as the tolerance asks.
#[allow(clippy::type_complexity)]
fn rounded_cylinder(r: f32, half: f32, round: f32, tol: f32) -> Option<(Vec<Vec3>, Vec<Vec3>, Vec<[u32; 3]>)> {
    if !(round < half) || !(round < r) {
        return None;
    }
    // Around: each chord strays at most `tol` either way (a fine round, but
    // the outline is what shows).
    // At least 18 (20 degrees a step): fewer show as flat sides along the
    // outline, whatever the tolerance.
    let n = (18..512).find(|&n| r * (out_by(std::f32::consts::TAU / n as f32) - 1.0) <= tol).unwrap_or(512);
    let g = out_by(std::f32::consts::TAU / n as f32);
    let dirs: Vec<Vec2> = (0..n).map(|i| Vec2::from_angle(std::f32::consts::TAU * i as f32 / n as f32)).collect();
    Some(stack(n, &|s, i| dirs[i] * ((r - s) * g), &dirs, half, round, tol, Cap::Middle(Vec2::ZERO)))
}

/// How many steps a round of radius `round` takes over `angle`: each step's
/// chord strays at most `tol` either way (its corners pushed out, see
/// `out_by`). A round of about one cell or less (4
/// tolerances by default) is lit like a sharp edge anyway: a quarter turn in
/// one step, its normals doing the rounding (it strays 0.29 of the round, a
/// little over the tolerance at most).
fn steps(round: f32, tol: f32, angle: f32) -> usize {
    if round < 4.5 * tol {
        return ((angle / std::f32::consts::FRAC_PI_2).ceil() as usize).clamp(1, MOST_ROWS);
    }
    (1..MOST_ROWS).find(|&k| round * (out_by(angle / k as f32) - 1.0) <= tol).unwrap_or(MOST_ROWS)
}

/// How far out (as a share of the radius) the corners inside an arc sit, so
/// that its chords of `step` radians stray as far out at their corners as in
/// at their middles (each half a chord's sag): the mesh straddles the true
/// surface, its volume about right, where corners on it put every chord
/// inside (a cylinder came out 3% small).
fn out_by(step: f32) -> f32 {
    2.0 / (1.0 + (step / 2.0).cos())
}

/// A rounded box in its own frame (`half` its half size, `round` its edges'
/// radius): positions, normals, triangles facing out. Each side is a grid
/// whose middle is one flat quad: the box inside pushed out by the round along
/// directions (tan a, tan b, 1), a and b up to 45 degrees, so a side's edge
/// strips and corner patches meet the next side's on the diagonals (a cube
/// mapped onto a ball, at each corner).
#[allow(clippy::type_complexity)]
fn rounded_box(half: Vec3, round: f32, tol: f32) -> Option<(Vec<Vec3>, Vec<Vec3>, Vec<[u32; 3]>)> {
    let inner = half - Vec3::splat(round);
    if !(inner.min_element() >= 0.0) || !(round > 0.0) {
        return None;
    }
    // (Across a corner patch the steps are wider than along an edge, about
    // 1.5 times on its diagonal.)
    let m = steps(round, tol, std::f32::consts::FRAC_PI_4 * 1.5);
    let g = out_by(std::f32::consts::FRAC_PI_4 / m as f32);
    // Along one axis of a side: (where the box inside is, the direction's
    // part), from -45 degrees to 45; the flat middle twice unless it has no
    // width.
    let along = |axis: usize| -> Vec<(f32, f32)> {
        let h = inner[axis];
        let mut v: Vec<(f32, f32)> = (0..=m).map(|k| (-h, -(std::f32::consts::FRAC_PI_4 * (m - k) as f32 / m as f32).tan())).collect();
        let first = if h > 0.0 { 0 } else { 1 };
        v.extend((first..=m).map(|k| (h, (std::f32::consts::FRAC_PI_4 * k as f32 / m as f32).tan())));
        // (tan 45 degrees exactly 1, so the sides' seams agree to the bit.)
        v[0].1 = -1.0;
        let last = v.len() - 1;
        v[last].1 = 1.0;
        v
    };
    let mut pos: Vec<Vec3> = Vec::new();
    let mut nor: Vec<Vec3> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    // Corners shared by two or three sides: one vertex, found by its bits.
    let mut seen: std::collections::HashMap<[u32; 3], u32> = std::collections::HashMap::new();
    for a in 0..3 {
        for sign in [1.0f32, -1.0] {
            let (b, c) = if sign > 0.0 { ((a + 1) % 3, (a + 2) % 3) } else { ((a + 2) % 3, (a + 1) % 3) };
            let (ub, uc) = (along(b), along(c));
            let mut ids = vec![0u32; ub.len() * uc.len()];
            for (j, &(cc, tc)) in uc.iter().enumerate() {
                for (i, &(cb, tb)) in ub.iter().enumerate() {
                    let mut dir = [0.0f32; 3];
                    let mut at = [0.0f32; 3];
                    dir[a] = sign;
                    dir[b] = tb;
                    dir[c] = tc;
                    at[a] = sign * inner[a];
                    at[b] = cb;
                    at[c] = cc;
                    // The length summed smallest first: the same bits from
                    // every side that shares the point.
                    let mut sq = dir.map(|x| x * x);
                    sq.sort_by(f32::total_cmp);
                    let len = (sq[0] + sq[1] + sq[2]).sqrt();
                    let n = Vec3::from(dir) / len;
                    // On a flat side (the direction straight out) the
                    // corner is on it; on the round, pushed out.
                    let on_flat = dir.iter().filter(|x| **x == 0.0).count() == 2;
                    let p = Vec3::from(at) + n * if on_flat { round } else { round * g };
                    let key = p.to_array().map(f32::to_bits);
                    ids[j * ub.len() + i] = *seen.entry(key).or_insert_with(|| {
                        pos.push(p);
                        nor.push(n);
                        (pos.len() - 1) as u32
                    });
                }
            }
            let w = ub.len();
            for j in 0..uc.len() - 1 {
                for i in 0..w - 1 {
                    let (p00, p10, p11, p01) = (ids[j * w + i], ids[j * w + i + 1], ids[(j + 1) * w + i + 1], ids[(j + 1) * w + i]);
                    for t in [[p00, p10, p11], [p00, p11, p01]] {
                        if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                            tris.push(t);
                        }
                    }
                }
            }
        }
    }
    Some((pos, nor, tris))
}

/// A closed convex outline with the corners dropped that lie within `tol` of
/// the line past them (Douglas-Peucker on both halves).
fn thin(pts: &[Vec2], tol: f32) -> Vec<Vec2> {
    let n = pts.len();
    if n <= 4 || tol <= 0.0 {
        return pts.to_vec();
    }
    // Split at corner 0 and the corner farthest from it.
    let far = (1..n).max_by(|&a, &b| pts[a].distance_squared(pts[0]).total_cmp(&pts[b].distance_squared(pts[0]))).unwrap_or(n / 2);
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[far] = true;
    fn split(pts: &[Vec2], idx: &[usize], tol: f32, keep: &mut [bool]) {
        if idx.len() < 3 {
            return;
        }
        let (a, b) = (pts[idx[0]], pts[*idx.last().unwrap()]);
        let off = |p: Vec2| {
            let d = b - a;
            let l = d.length();
            if l == 0.0 { p.distance(a) } else { (p - a).perp_dot(d).abs() / l }
        };
        let (k, worst) = idx[1..idx.len() - 1].iter().enumerate().map(|(k, &i)| (k + 1, off(pts[i]))).fold((0, -1.0), |m, x| if x.1 > m.1 { x } else { m });
        if worst > tol {
            keep[idx[k]] = true;
            split(pts, &idx[..=k], tol, keep);
            split(pts, &idx[k..], tol, keep);
        }
    }
    let first: Vec<usize> = (0..=far).collect();
    let second: Vec<usize> = (far..n).chain(std::iter::once(0)).collect();
    split(pts, &first, tol, &mut keep);
    split(pts, &second, tol, &mut keep);
    (0..n).filter(|&i| keep[i]).map(|i| pts[i]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_rect(w: f32, d: f32, r: f32) -> Vec<Vec2> {
        let mut pts = Vec::new();
        for (cx, cy, start) in [(w / 2.0 - r, -d / 2.0 + r, -90.0f32), (w / 2.0 - r, d / 2.0 - r, 0.0), (-w / 2.0 + r, d / 2.0 - r, 90.0), (-w / 2.0 + r, -d / 2.0 + r, 180.0)] {
            for i in 0..=8 {
                let a = (start + 90.0 * i as f32 / 8.0).to_radians();
                pts.push(Vec2::new(cx + r * a.cos(), cy + r * a.sin()));
            }
        }
        pts
    }

    /// The field of a rounded extrude, as `Prim::Extrude` has it.
    fn field_at(outline: &[Vec2], half: f32, round: f32, p: Vec3) -> f32 {
        // Convex outline: the signed distance is the largest side distance
        // inside, the true distance outside.
        let n = outline.len();
        let q = p.truncate();
        let mut inside = f32::MIN;
        let mut near = f32::MAX;
        let ccw = (0..n).map(|i| outline[i].perp_dot(outline[(i + 1) % n])).sum::<f32>() > 0.0;
        for i in 0..n {
            let (a, b) = (outline[i], outline[(i + 1) % n]);
            let nrm = (b - a).perp().normalize() * if ccw { -1.0 } else { 1.0 };
            inside = inside.max((q - a).dot(nrm));
            let t = ((q - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
            near = near.min(q.distance(a + (b - a) * t));
        }
        let d2 = if inside > 0.0 { near } else { inside };
        let w = Vec2::new(d2 + round, p.z.abs() - half + round);
        w.x.max(w.y).min(0.0) + w.max(Vec2::ZERO).length() - round
    }

    #[test]
    fn a_small_key_is_a_few_rings_on_the_true_surface() {
        let outline = round_rect(0.016, 0.016, 0.0024);
        let (half, round, tol) = (0.0007, 0.00035, 0.0000875);
        let (pos, nor, tris) = local(&outline, half, round, tol).unwrap();
        eprintln!("{} corners, {} triangles", pos.len(), tris.len());
        assert!(tris.len() < 170, "{} triangles", tris.len());
        // Every corner on the true surface (the outline thinned within tol).
        for p in &pos {
            let d = field_at(&outline, half, round, *p);
            assert!(d.abs() <= tol * 1.01, "corner {p} is {d} off the surface");
        }
        // Every triangle's middle within tol too, facing the way its corners do.
        for t in &tris {
            let [a, b, c] = t.map(|i| pos[i as usize]);
            let mid = (a + b + c) / 3.0;
            let d = field_at(&outline, half, round, mid);
            assert!(d.abs() <= tol * 1.5, "a triangle's middle is {d} off");
            let face = (b - a).cross(c - a);
            let corners = nor[t[0] as usize] + nor[t[1] as usize] + nor[t[2] as usize];
            assert!(face.dot(corners) > 0.0, "a triangle faces in");
        }
        // Closed: every edge used once each way.
        let mut edges = std::collections::HashMap::new();
        for t in &tris {
            for k in 0..3 {
                *edges.entry((t[k], t[(k + 1) % 3])).or_insert(0) += 1;
            }
        }
        for (&(a, b), &c) in &edges {
            assert_eq!(c, 1);
            assert_eq!(edges.get(&(b, a)), Some(&1), "open edge");
        }
    }

    #[test]
    fn a_hollow_outline_or_a_round_too_deep_is_left_to_the_grid() {
        let l = vec![Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(2.0, 2.0), Vec2::new(1.0, 0.5), Vec2::new(0.0, 2.0)];
        assert!(local(&l, 0.5, 0.1, 0.01).is_none());
        let sq = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)];
        assert!(local(&sq, 0.1, 0.1, 0.01).is_none());
        assert!(local(&sq, 1.0, 0.6, 0.01).is_none());
        assert!(local(&sq, 0.5, 0.1, 0.01).is_some());
    }

    #[test]
    fn a_rounded_box_is_closed_and_on_the_true_surface() {
        for (half, round, tol) in [(Vec3::new(0.006, 0.0006, 0.009), 0.0005, 0.00018), (Vec3::new(1.0, 0.5, 0.3), 0.1, 0.002), (Vec3::new(0.2, 0.2, 0.2), 0.2, 0.01)] {
            let (pos, nor, tris) = rounded_box(half, round, tol).unwrap();
            eprintln!("box {half} round {round}: {} corners, {} triangles", pos.len(), tris.len());
            let field = |p: Vec3| {
                let q = p.abs() - (half - Vec3::splat(round));
                q.max(Vec3::ZERO).length() + q.max_element().min(0.0) - round
            };
            for p in &pos {
                assert!(field(*p).abs() <= tol * 1.01, "corner {p} off by {}", field(*p));
            }
            for t in &tris {
                let [a, b, c] = t.map(|i| pos[i as usize]);
                assert!(field((a + b + c) / 3.0).abs() <= tol * 1.6, "a middle {} off", field((a + b + c) / 3.0));
                let face = (b - a).cross(c - a);
                assert!(face.dot(nor[t[0] as usize] + nor[t[1] as usize] + nor[t[2] as usize]) > 0.0, "a triangle faces in");
            }
            let mut edges = std::collections::HashMap::new();
            for t in &tris {
                for k in 0..3 {
                    *edges.entry((t[k], t[(k + 1) % 3])).or_insert(0) += 1;
                }
            }
            for (&(a, b), &c) in &edges {
                assert_eq!(c, 1, "an edge used twice the same way");
                assert_eq!(edges.get(&(b, a)), Some(&1), "open edge");
            }
        }
    }

    #[test]
    fn a_rounded_cylinder_is_closed_and_on_the_true_surface() {
        let (r, half, round, tol) = (0.008, 0.0009, 0.0005, 0.00018);
        let (pos, nor, tris) = rounded_cylinder(r, half, round, tol).unwrap();
        eprintln!("cylinder: {} corners, {} triangles", pos.len(), tris.len());
        let field = |p: Vec3| {
            let d = Vec2::new(p.truncate().length() - r + round, p.z.abs() - half + round);
            d.x.max(d.y).min(0.0) + d.max(Vec2::ZERO).length() - round
        };
        for p in &pos {
            assert!(field(*p).abs() <= tol * 1.01, "corner {p} off by {}", field(*p));
        }
        for t in &tris {
            let [a, b, c] = t.map(|i| pos[i as usize]);
            assert!(field((a + b + c) / 3.0).abs() <= tol * 1.6, "a middle {} off", field((a + b + c) / 3.0));
            assert!((b - a).cross(c - a).dot(nor[t[0] as usize] + nor[t[1] as usize] + nor[t[2] as usize]) > 0.0, "a triangle faces in");
        }
        let mut edges = std::collections::HashMap::new();
        for t in &tris {
            for k in 0..3 {
                *edges.entry((t[k], t[(k + 1) % 3])).or_insert(0) += 1;
            }
        }
        for (&(a, b), &c) in &edges {
            assert_eq!(c, 1);
            assert_eq!(edges.get(&(b, a)), Some(&1), "open edge");
        }
    }
}
