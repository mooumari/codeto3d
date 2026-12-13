//! Thin tubes made straight from their path: a shape made only of capsules,
//! tapered capsules and rings (what `tube` makes), joined without blending,
//! each a few cells thick. On the grid such a string costs thousands of
//! triangles and seconds of simplifying (11 strings 3.5 mm thick over a dig
//! site: 17,684 triangles, 17 s); swept round its path it is a ring of a
//! few sides at each bend of the path, closed by a round cap at each end.
//!
//! Tubes that cross are separate shells through each other: the surface
//! seen is the same as the joined shape's (no blending, so no fillet is
//! missed).

use glam::{Affine3A, Vec3};

use crate::mesh::{Field, Mesh};
use crate::prim::Prim;
use crate::sdf::Sdf;

/// Thickest tube (radius, in cells) made this way: thicker ones mesh well on
/// the grid.
const MOST_RADIUS_CELLS: f32 = 4.0;
/// Most pieces taken (a tube is one per path step).
const MOST_PIECES: usize = 20_000;
/// Fewest and most sides round a tube.
const SIDES: (usize, usize) = (6, 48);
/// A bend sharper than this ends one swept run and starts the next (each
/// closed by a round cap: the joined capsules' joint is a ball).
const MOST_BEND_DEGREES: f32 = 25.0;

enum Piece {
    /// From a to b, radius ra to rb (in the shape's space).
    Stick { a: Vec3, b: Vec3, ra: f32, rb: f32 },
    /// A ring round the Y axis of its own space, placed by `xf`.
    Ring { xf: Affine3A, major: f32, minor: f32 },
}

/// The pieces, when the shape is only capsules, tapered capsules and rings
/// joined without blending, under moves, turns and even scaling.
fn pieces(s: &Sdf, xf: Affine3A, out: &mut Vec<Piece>) -> Option<()> {
    match s {
        Sdf::Named { child, .. } => pieces(child, xf, out),
        Sdf::Transform { t, rot, s: sc, child, .. } => {
            if (sc.x - sc.y).abs() > sc.x.abs() * 1e-5 || (sc.x - sc.z).abs() > sc.x.abs() * 1e-5 || sc.x <= 0.0 {
                return None;
            }
            pieces(child, xf * Affine3A::from_scale_rotation_translation(*sc, *rot, *t), out)
        }
        Sdf::Union { children, k } if *k == 0.0 => children.iter().try_for_each(|c| pieces(c, xf, out)),
        Sdf::Prim { prim, .. } => {
            if out.len() >= MOST_PIECES {
                return None;
            }
            let scale = xf.matrix3.x_axis.length();
            match prim {
                Prim::Capsule { a, b, r } => out.push(Piece::Stick { a: xf.transform_point3(*a), b: xf.transform_point3(*b), ra: r * scale, rb: r * scale }),
                Prim::RoundCone { a, axis, h, r1, r2, .. } => out.push(Piece::Stick {
                    a: xf.transform_point3(*a),
                    b: xf.transform_point3(*a + *axis * *h),
                    ra: r1 * scale,
                    rb: r2 * scale,
                }),
                Prim::Torus { major, minor } => out.push(Piece::Ring { xf, major: *major, minor: *minor }),
                _ => return None,
            }
            Some(())
        }
        _ => None,
    }
}

/// How far out the points of an n-sided ring sit (times the radius): the ring
/// then has the circle's area, as much of each side outside the round surface
/// as inside it (the volume stays right, not a few percent smaller).
fn wide(n: usize) -> f32 {
    let a = std::f32::consts::TAU / n as f32;
    (a / a.sin()).sqrt()
}

/// How far such a ring is off the circle at most (times the radius): out at
/// its points, in at the middle of its sides.
fn ring_off(n: usize) -> f32 {
    let k = wide(n);
    (k - 1.0).max(1.0 - k * (std::f32::consts::PI / n as f32).cos())
}

/// Fewest steps (from `least` to `most`) round a circle of radius r that keep it within `tol`.
fn steps_within(r: f32, tol: f32, least: usize, most: usize) -> usize {
    (least..=most).find(|&n| r * ring_off(n) <= tol).unwrap_or(most)
}

/// Sides round a tube of radius r that keep it within `tol` of round.
fn sides(r: f32, tol: f32) -> usize {
    steps_within(r, tol, SIDES.0, SIDES.1)
}

/// Rings of `n` points along a run, each (center, radius, u, v): u, v across
/// the run, u x v along it. Consecutive rings are joined side by side; a
/// ring of radius 0 is one point (an end's tip).
fn join_rings(m: &mut Mesh, rings: &[(Vec3, f32, Vec3, Vec3)], n: usize, closed: bool, look: ([f32; 3], u32)) {
    let mut first = Vec::with_capacity(rings.len());
    // Points a little outside the circle (see `wide`).
    let wide = wide(n);
    for &(c, r, u, v) in rings {
        let r = r * wide;
        first.push(m.positions.len() as u32);
        if r <= 0.0 {
            m.positions.push(c.into());
            m.normals.push(u.cross(v).into());
        } else {
            for i in 0..n {
                let (s, co) = (std::f32::consts::TAU * i as f32 / n as f32).sin_cos();
                let d = u * co + v * s;
                m.positions.push((c + d * r).into());
                m.normals.push(d.into());
            }
        }
    }
    let added = m.positions.len() - m.colors.len();
    m.colors.extend(std::iter::repeat_n(look.0, added));
    m.materials.extend(std::iter::repeat_n(look.1, added));
    let count = if closed { rings.len() } else { rings.len() - 1 };
    for j in 0..count {
        let k = (j + 1) % rings.len();
        let (a0, b0) = (first[j], first[k]);
        let (pa, pb) = (rings[j].1 <= 0.0, rings[k].1 <= 0.0);
        for i in 0..n as u32 {
            let i1 = (i + 1) % n as u32;
            let tris: &[[u32; 3]] = match (pa, pb) {
                (true, true) => &[],
                // Out of the tip at the start.
                (true, false) => &[[a0, b0 + i1, b0 + i]],
                // Into the tip at the end.
                (false, true) => &[[a0 + i, a0 + i1, b0]],
                (false, false) => &[[a0 + i, a0 + i1, b0 + i1], [a0 + i, b0 + i1, b0 + i]],
            };
            for t in tris {
                m.indices.extend_from_slice(t);
                m.face_materials.push(look.1);
            }
        }
    }
}

/// Closest distance between the segments ab and cd.
fn segment_gap(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> f32 {
    let (u, v, w) = (b - a, d - c, a - c);
    let (aa, bb, cc, dd, ee) = (u.dot(u), u.dot(v), v.dot(v), u.dot(w), v.dot(w));
    let den = aa * cc - bb * bb;
    let mut s = if den > 1e-12 * aa * cc { ((bb * ee - cc * dd) / den).clamp(0.0, 1.0) } else { 0.0 };
    let mut t = if cc > 0.0 { ((bb * s + ee) / cc).clamp(0.0, 1.0) } else { 0.0 };
    if aa > 0.0 {
        s = ((bb * t - dd) / aa).clamp(0.0, 1.0);
        t = if cc > 0.0 { ((bb * s + ee) / cc).clamp(0.0, 1.0) } else { 0.0 };
    }
    (a + u * s - (c + v * t)).length()
}

/// Points of a run kept so that the run stays within `tol` of the dropped
/// ones (center and radius): a nearly straight string needs few rings.
fn thin_out(pts: &[Vec3], rs: &[f32], tol: f32) -> Vec<usize> {
    fn go(pts: &[Vec3], rs: &[f32], tol: f32, i: usize, j: usize, out: &mut Vec<usize>) {
        let (a, b) = (pts[i], pts[j]);
        let ab = b - a;
        let l2 = ab.length_squared().max(1e-20);
        let mut worst = (0.0f32, 0usize);
        for k in i + 1..j {
            let t = ((pts[k] - a).dot(ab) / l2).clamp(0.0, 1.0);
            let off = (a + ab * t - pts[k]).length() + (rs[i] + (rs[j] - rs[i]) * t - rs[k]).abs();
            if off > worst.0 {
                worst = (off, k);
            }
        }
        if worst.0 > tol {
            go(pts, rs, tol, i, worst.1, out);
            go(pts, rs, tol, worst.1, j, out);
        } else {
            out.push(j);
        }
    }
    let mut out = vec![0];
    go(pts, rs, tol, 0, pts.len() - 1, &mut out);
    out
}

/// The mesh of a shape made only of thin tubes and rings (see `pieces`),
/// within `tol` of it; None for any other shape, or tubes thicker than
/// `MOST_RADIUS_CELLS` cells. Each piece's color and material are the
/// field's on its middle. With it, pairs of vertices on shells that go
/// into each other (one piece in the joined shape).
pub(crate) fn mesh(shape: &Sdf, field: &Field, tol: f32) -> Option<(Mesh, Vec<[u32; 2]>)> {
    let cell = field.cell_size();
    let mut ps = Vec::new();
    pieces(shape, Affine3A::IDENTITY, &mut ps)?;
    // Rings alone (eyelets, a torus on its own) stay with the grid: it makes a
    // thin ring a little cheaper than sweeping does at the same tolerance.
    // Rings swept here are the ones on a string (a knot round it).
    if !ps.iter().any(|p| matches!(p, Piece::Stick { .. })) {
        return None;
    }
    let thick = ps.iter().map(|p| match p {
        Piece::Stick { ra, rb, .. } => ra.max(*rb),
        Piece::Ring { xf, minor, .. } => minor * xf.matrix3.x_axis.length(),
    });
    if thick.fold(0.0f32, f32::max) > cell * MOST_RADIUS_CELLS {
        return None;
    }
    // Each piece's look, from a point on its middle.
    let mids: Vec<Vec3> = ps
        .iter()
        .map(|p| match p {
            Piece::Stick { a, b, .. } => (*a + *b) * 0.5,
            Piece::Ring { xf, major, .. } => xf.transform_point3(Vec3::new(*major, 0.0, 0.0)),
        })
        .collect();
    let looks: Vec<([f32; 3], u32)> = field.sample_whole(&mids).into_iter().map(|s| (s.c.to_array(), s.m)).collect();
    if looks.len() != ps.len() {
        return None;
    }
    let mut m = Mesh::default();
    // Each shell: its first vertex, its center line (pieces with radii).
    let mut shells: Vec<(u32, Vec<(Vec3, Vec3, f32)>)> = Vec::new();
    let tol = tol.max(cell * 0.05);
    let bend = MOST_BEND_DEGREES.to_radians().cos();
    let mut i = 0;
    while i < ps.len() {
        match &ps[i] {
            Piece::Ring { xf, major, minor } => {
                let s = xf.matrix3.x_axis.length();
                let (major, minor) = (major * s, minor * s);
                // Sides round the tube and steps round the ring, both with points a
                // little out: at a point both are out at once, so together within
                // the tolerance. The pair with the fewest triangles.
                let (n, steps) = (SIDES.0..=SIDES.1)
                    .filter(|&n| minor * ring_off(n) < tol)
                    .map(|n| (n, steps_within(major + minor, tol - minor * ring_off(n), 10, 360)))
                    .min_by_key(|&(n, m)| n * m)
                    .unwrap_or((SIDES.1, 360));
                // Its middle path's points a little outside too.
                let path = wide(steps);
                let rot = glam::Mat3::from(xf.matrix3) * (1.0 / s);
                let rings: Vec<(Vec3, f32, Vec3, Vec3)> = (0..steps)
                    .map(|j| {
                        let (sn, cs) = (std::f32::consts::TAU * j as f32 / steps as f32).sin_cos();
                        let out = Vec3::new(cs, 0.0, sn);
                        let along = Vec3::new(-sn, 0.0, cs);
                        let (out, along) = (rot * out, rot * along);
                        let up = along.cross(out);
                        (xf.transform_point3(Vec3::new(cs, 0.0, sn) * (major * path / s)), minor, out, up)
                    })
                    .collect();
                shells.push((m.positions.len() as u32, (0..steps).map(|j| (rings[j].0, rings[(j + 1) % steps].0, minor)).collect()));
                join_rings(&mut m, &rings, n, true, looks[i]);
                i += 1;
            }
            Piece::Stick { .. } => {
                // A run of sticks end to end (one tube's steps), unbroken by
                // a sharp bend, a change of radius at a joint or of look.
                let mut pts = Vec::new();
                let mut rs = Vec::new();
                let start = i;
                while let Some(Piece::Stick { a, b, ra, rb }) = ps.get(i) {
                    if pts.is_empty() {
                        pts.extend([*a, *b]);
                        rs.extend([*ra, *rb]);
                    } else {
                        let end = *pts.last().unwrap();
                        let gap = (*a - end).length();
                        let d0 = (end - pts[pts.len() - 2]).normalize_or_zero();
                        let d1 = (*b - *a).normalize_or_zero();
                        let same_r = (ra - rs.last().unwrap()).abs() <= ra.max(1e-9) * 1e-3;
                        if gap > ra * 1e-3 || !same_r || d0.dot(d1) < bend || looks[i] != looks[start] {
                            break;
                        }
                        pts.push(*b);
                        rs.push(*rb);
                    }
                    i += 1;
                }
                // Steps of no length dropped.
                let mut keep = vec![0usize];
                for k in 1..pts.len() {
                    if (pts[k] - pts[*keep.last().unwrap()]).length() > 1e-7 {
                        keep.push(k);
                    }
                }
                if keep.len() < 2 {
                    // A ball.
                    let (c, r) = (pts[0], rs[0].max(rs[rs.len() - 1]));
                    let n = sides(r, tol);
                    let rings = cap_rings(c, Vec3::Y, Vec3::X, Vec3::Z, r, n, true).into_iter().rev().chain(cap_rings(c, -Vec3::Y, Vec3::X, Vec3::Z, r, n, false).into_iter().skip(1)).collect::<Vec<_>>();
                    shells.push((m.positions.len() as u32, vec![(c, c, r)]));
                    join_rings(&mut m, &rings, n, false, looks[start]);
                    continue;
                }
                let pts: Vec<Vec3> = keep.iter().map(|&k| pts[k]).collect();
                let rs: Vec<f32> = keep.iter().map(|&k| rs[k]).collect();
                // (Half the tolerance for the path; the rest for the sides.)
                let keep = thin_out(&pts, &rs, tol * 0.5);
                let pts: Vec<Vec3> = keep.iter().map(|&k| pts[k]).collect();
                let rs: Vec<f32> = keep.iter().map(|&k| rs[k]).collect();
                shells.push((m.positions.len() as u32, pts.windows(2).zip(rs.windows(2)).map(|(p, r)| (p[0], p[1], r[0].max(r[1]))).collect()));
                let n = sides(rs.iter().copied().fold(0.0, f32::max), tol * 0.5);
                let dirs: Vec<Vec3> = pts.windows(2).map(|w| (w[1] - w[0]).normalize()).collect();
                let mut rings: Vec<(Vec3, f32, Vec3, Vec3)> = Vec::with_capacity(pts.len() + n);
                let mut u = dirs[0].any_orthonormal_vector();
                for k in 0..pts.len() {
                    let t = if k == 0 {
                        dirs[0]
                    } else if k == pts.len() - 1 {
                        dirs[k - 1]
                    } else {
                        (dirs[k - 1] + dirs[k]).normalize_or(dirs[k])
                    };
                    u = (u - t * u.dot(t)).normalize_or(t.any_orthonormal_vector());
                    rings.push((pts[k], rs[k], u, t.cross(u)));
                }
                // Round caps: tip first, out to the run's first ring; from
                // the last ring to the far tip.
                let (c0, r0, u0, v0) = rings[0];
                let (c1, r1, u1, v1) = *rings.last().unwrap();
                let mut all: Vec<(Vec3, f32, Vec3, Vec3)> = cap_rings(c0, -dirs[0], u0, v0, r0, n, true).into_iter().rev().collect();
                all.pop();
                all.extend(rings);
                all.extend(cap_rings(c1, *dirs.last().unwrap(), u1, v1, r1, n, false).into_iter().skip(1));
                join_rings(&mut m, &all, n, false, looks[start]);
            }
        }
    }
    // Shells that go into each other (a knot round a string), by their
    // boxes first.
    let boxes: Vec<(Vec3, Vec3)> = shells
        .iter()
        .map(|(_, segs)| segs.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), &(a, b, r)| (lo.min(a.min(b) - Vec3::splat(r)), hi.max(a.max(b) + Vec3::splat(r)))))
        .collect();
    let mut order: Vec<usize> = (0..shells.len()).collect();
    order.sort_by(|&a, &b| boxes[a].0.x.total_cmp(&boxes[b].0.x));
    let mut joined = Vec::new();
    for (oi, &i) in order.iter().enumerate() {
        for &j in &order[oi + 1..] {
            if boxes[j].0.x > boxes[i].1.x {
                break;
            }
            if boxes[i].0.cmpgt(boxes[j].1).any() || boxes[j].0.cmpgt(boxes[i].1).any() {
                continue;
            }
            let into = shells[i].1.iter().any(|&(a, b, ra)| shells[j].1.iter().any(|&(c, d, rb)| segment_gap(a, b, c, d) < (ra + rb) * 0.999));
            if into {
                joined.push([shells[i].0, shells[j].0]);
            }
        }
    }
    Some((m, joined))
}

/// The rings of a round cap on the ring (c, r, u, v), bulging toward `out`:
/// from that ring (first) to the tip (last, radius 0). `u x v` is kept the
/// same way as the run's (`toward_start`: the cap at the run's start, whose
/// `out` is against the run).
fn cap_rings(c: Vec3, out: Vec3, u: Vec3, v: Vec3, r: f32, n: usize, _toward_start: bool) -> Vec<(Vec3, f32, Vec3, Vec3)> {
    let k = (n / 4).max(2);
    (0..=k)
        .map(|j| {
            let a = std::f32::consts::FRAC_PI_2 * j as f32 / k as f32;
            let rr = if j == k { 0.0 } else { r * a.cos() };
            (c + out * (r * a.sin()), rr, u, v)
        })
        .collect()
}
