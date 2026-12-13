//! Flat sides cleaned up, after simplifying.
//!
//! The simplifier merges vertices one at a time, and on a flat side that does not
//! line up with the grid (a box turned inside its object) most merges would flip
//! or squash a small triangle, so it stops early: a turned box came out as 2 842
//! triangles instead of 12, with fans on its sides and a jagged band of small
//! triangles along each edge (the grid's stairs, within the tolerance).
//!
//! This pass:
//!
//! 1. Finds the flat sides: grown from a big triangle or one whose vertex
//!    normals agree with it (so a tightly curved surface rarely starts one) over neighbours facing the same
//!    way, with one material and color, all within half the tolerance of one
//!    plane. Sides on one plane are one side.
//! 2. Puts vertices exactly on them: a vertex near one side's plane moves onto it;
//!    near two, onto the line where they meet (the edge); near three, onto the
//!    corner. Only when the move is small, the exact shape agrees the new spot is
//!    on the surface (within the tolerance), and no triangle turns over. The
//!    jagged band then lies in the sides.
//! 3. Merges vertices along their side or edge: a vertex moves onto a neighbour
//!    that lies on every plane it lies on, when every triangle that changes stays
//!    on its plane, keeps facing the same way, and lies on the exact shape (within
//!    a quarter of the tolerance, checked inside it: a "side" may be a gently
//!    curved strip, which this leaves to the simplifier).
//!    Corners, mesh borders, and vertices touching anything that is not on a side
//!    never move; nothing merges onto a vertex where the side starts to curve
//!    (its leaning normal would smear across the long new triangles).

use crate::mesh::Mesh;
use glam::Vec3;
use std::collections::{HashMap, HashSet};

/// Vertex normals within this of the side's own direction (about 5 degrees).
const FLAT_DOT: f32 = 0.996;
/// Two sides' planes meet at an edge only when they differ by more than about
/// 20 degrees (closer than that they are one side, slightly bent).
const EDGE_DOT: f32 = 0.94;
/// How far (in tolerances) a vertex may be moved onto an edge line: the grid
/// cuts edges and corners off by up to about a cell, and the exact shape checks
/// the new spot and the triangles around it.
const REACH: f32 = 8.0;
/// Two sides meet at a sharp edge (a wedge) when their angle is under about
/// 45 degrees (outward normals' dot below this).
const SHARP_DOT: f32 = -0.7;
/// How far (in cells) the ragged end of a sharp edge may lie from the true edge,
/// and from each side's plane.
const SHARP_REACH: f32 = 12.0;
const SHARP_DEPTH: f32 = 2.0;
/// A move onto a side may leave a triangle already off the exact shape this
/// much (in tolerances) further off.
const SLACK: f32 = 0.1;
/// A triangle no higher than this (in tolerances, over its longest edge) may
/// turn over when its corners move.
const HAIR: f32 = 0.1;
/// A vertex on one side whose exact normal leans more than this (3 degrees, the
/// simplifier's limit for flat areas) is on a rim next to a curve.
const RIM_DOT: f32 = 0.9986;
/// Where the exact shape counts as flat on a side's plane: within this part of
/// the tolerance (the plane's fit is off by up to 0.2 of it; gently curved strips
/// measured 0.7 and more).
const FLAT: f32 = 0.25;

#[derive(Clone)]
struct Side {
    n: Vec3,
    c: Vec3,
    mat: u32,
    reg: u32,
    color: [f32; 3],
}

/// Cleans flat sides; None when nothing got smaller. `tol` is the simplifier's
/// tolerance, `cell` the grid's cell size, and `field` the exact shape (to
/// check that a moved vertex stays on it).
pub(crate) fn flatten(mesh: &Mesh, tol: f32, cell: f32, field: &crate::mesh::Field) -> Option<Mesh> {
    // Big batches of points spread over the cores; small ones on a probe kept
    // for them.
    let dist_for = || {
        let mut probe = field.probe();
        move |p: &[Vec3], d: &mut [f32]| if p.len() > 4096 { field.eval_par(p, d) } else { probe.eval_many(p, d) }
    };
    let mut dist = dist_for();
    // Made again from its sides when it bulges everywhere (ideal: each side
    // one polygon), else its sides cleaned.
    let rebuilt = convex_whole(mesh, tol, cell, &mut dist).or_else(|| convex_parts(mesh, tol, cell, &mut dist));
    if rebuilt.is_some() {
        return rebuilt;
    }
    // With ragged sharp edges moved onto their edge, and (when there were any)
    // without: moving them can fail part way and leave notches, so the cleaner
    // result (fewer triangles) is kept. Both at once: each takes as long as
    // the other.
    let ((with, used), without) = crate::par::join(
        || {
            let mut used = false;
            (flatten_with(mesh, tol, cell, &mut dist_for(), true, &mut used), used)
        },
        || flatten_with(mesh, tol, cell, &mut dist_for(), false, &mut false),
    );
    let count = |m: &Option<Mesh>| m.as_ref().map_or(mesh.triangle_count(), |m| m.triangle_count());
    if used && count(&without) <= count(&with) {
        without
    } else {
        with
    }
}

fn flatten_with(mesh: &Mesh, tol: f32, cell: f32, dist: &mut dyn FnMut(&[Vec3], &mut [f32]), sharp_on: bool, used: &mut bool) -> Option<Mesh> {
    let nt = mesh.triangle_count();
    if nt < 4 || tol <= 0.0 || mesh.normals.len() != mesh.positions.len() {
        return None;
    }
    let nv = mesh.positions.len();
    let mut pos: Vec<Vec3> = mesh.positions.iter().map(|p| Vec3::from(*p)).collect();
    let mut tri: Vec<[u32; 3]> = mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let fmat = mesh.triangle_materials();
    let freg: Vec<u32> = if mesh.face_regions.len() == nt { mesh.face_regions.clone() } else { vec![0; nt] };
    let vn: Vec<Vec3> = mesh.normals.iter().map(|n| Vec3::from(*n).normalize_or_zero()).collect();
    let color = |v: u32| mesh.colors.get(v as usize).copied().unwrap_or([1.0; 3]);
    let face = |pos: &[Vec3], t: &[u32; 3]| (pos[t[1] as usize] - pos[t[0] as usize]).cross(pos[t[2] as usize] - pos[t[0] as usize]);

    // Edges, each vertex's triangles and neighbours.
    let mut edges: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    let mut vtris: Vec<Vec<usize>> = vec![Vec::new(); nv];
    for (f, t) in tri.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            edges.entry((a.min(b), a.max(b))).or_default().push(f);
            vtris[t[k] as usize].push(f);
        }
    }
    // Vertices on the mesh's own border (an edge without exactly two triangles)
    // never move.
    let mut border = vec![false; nv];
    for (&(a, b), fs) in &edges {
        if fs.len() != 2 {
            border[a as usize] = true;
            border[b as usize] = true;
        }
    }

    // 1. Flat sides.
    let mut flat: Vec<bool> = tri
        .iter()
        .map(|t| {
            let n = face(&pos, t).normalize_or_zero();
            n != Vec3::ZERO && t.iter().all(|&v| vn[v as usize].dot(n) >= FLAT_DOT)
        })
        .collect();
    // Or the exact shape faces the triangle's way halfway from its middle to
    // each corner: a narrow face (a thin plate's rim, two cells wide) has
    // every corner on a sharp edge, where the vertex normals lean. (At the
    // middle alone, any small triangle on a curve would pass.)
    {
        let ask: Vec<usize> = (0..nt).filter(|&f| !flat[f]).collect();
        let e = tol * 0.2;
        let mut pts = Vec::with_capacity(ask.len() * 18);
        for &f in &ask {
            let c = tri[f].iter().map(|&v| pos[v as usize]).sum::<Vec3>() / 3.0;
            for &v in &tri[f] {
                let q = (c + pos[v as usize]) * 0.5;
                for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                    pts.push(q + axis * e);
                    pts.push(q - axis * e);
                }
            }
        }
        let mut d = vec![0.0f32; pts.len()];
        dist(&pts, &mut d);
        for (&f, g) in ask.iter().zip(d.chunks_exact(18)) {
            let n = face(&pos, &tri[f]).normalize_or_zero();
            flat[f] = n != Vec3::ZERO
                && g.chunks_exact(6).all(|g| Vec3::new(g[0] - g[1], g[2] - g[3], g[4] - g[5]).normalize_or_zero().dot(n) >= FLAT_DOT);
        }
    }
    // Smaller sides are bits of edges and corners, often tilted: not trusted.
    let min_area = (cell * 2.0).powi(2);
    let big: Vec<bool> = tri.iter().map(|t| face(&pos, t).length() * 0.5 >= min_area).collect();
    let mut side_of: Vec<Option<usize>> = vec![None; nt];
    let mut sides: Vec<Side> = Vec::new();
    let fit = tol * 0.5;
    for seed in 0..nt {
        if side_of[seed].is_some() || !(flat[seed] || big[seed]) {
            continue;
        }
        let sn = face(&pos, &tri[seed]).normalize();
        let sc = tri[seed].iter().map(|&v| pos[v as usize]).sum::<Vec3>() / 3.0;
        let scol = color(tri[seed][0]);
        let id = sides.len();
        let mut members = vec![seed];
        side_of[seed] = Some(id);
        let mut i = 0;
        while i < members.len() {
            let f = members[i];
            i += 1;
            let t = tri[f];
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let fs = &edges[&(a.min(b), a.max(b))];
                if fs.len() != 2 {
                    continue;
                }
                for &g in fs {
                    if side_of[g].is_some() || fmat[g] != fmat[seed] || freg[g] != freg[seed] {
                        continue;
                    }
                    let tg = tri[g];
                    let ok = face(&pos, &tg).normalize_or_zero().dot(sn) >= FLAT_DOT
                        && tg.iter().all(|&v| (pos[v as usize] - sc).dot(sn).abs() <= fit && crate::simplify::same_color(color(v), scol));
                    if ok {
                        side_of[g] = Some(id);
                        members.push(g);
                    }
                }
            }
        }
        let Some((n, c)) = fit_plane(&members, &tri, &pos) else {
            for &f in &members {
                side_of[f] = None;
            }
            continue;
        };
        let area: f32 = members.iter().map(|&f| face(&pos, &tri[f]).length() * 0.5).sum();
        // A lone big triangle may cut a corner off: not a side by itself.
        let lone = members.len() == 1 && !flat[seed];
        if area < min_area || lone || !members.iter().all(|&f| tri[f].iter().all(|&v| (pos[v as usize] - c).dot(n).abs() <= fit)) {
            for &f in &members {
                side_of[f] = None;
            }
            continue;
        }
        sides.push(Side { n, c, mat: fmat[seed], reg: freg[seed], color: scol });
    }
    if sides.is_empty() {
        return None;
    }

    // Sides on one plane are one side (the simplifier's fans split them): each
    // side joins a bigger one when its own vertices are all near that one's
    // plane, biggest sides first. (A narrow strip along an edge, tilted a few
    // degrees, is part of the face it lies on.)
    {
        let mut members: Vec<Vec<usize>> = vec![Vec::new(); sides.len()];
        for f in 0..nt {
            if let Some(s) = side_of[f] {
                members[s].push(f);
            }
        }
        let area: Vec<f32> = members.iter().map(|m| m.iter().map(|&f| face(&pos, &tri[f]).length()).sum()).collect();
        let mut order: Vec<usize> = (0..sides.len()).collect();
        order.sort_by(|&a, &b| area[b].total_cmp(&area[a]).then(a.cmp(&b)));
        let mut root: Vec<usize> = (0..sides.len()).collect();
        let mut kept: Vec<usize> = Vec::new();
        for &i in &order {
            let a = &sides[i];
            let into = kept.iter().copied().find(|&j| {
                let b = &sides[j];
                a.mat == b.mat
                    && a.reg == b.reg
                    && crate::simplify::same_color(a.color, b.color)
                    && a.n.dot(b.n) >= EDGE_DOT
                    && members[i].iter().all(|&f| tri[f].iter().all(|&v| (pos[v as usize] - b.c).dot(b.n).abs() <= tol))
            });
            match into {
                Some(j) => root[i] = j,
                None => kept.push(i),
            }
        }
        let mut all: Vec<Vec<usize>> = vec![Vec::new(); sides.len()];
        for f in 0..nt {
            if let Some(s) = side_of[f] {
                side_of[f] = Some(root[s]);
                all[root[s]].push(f);
            }
        }
        for &r in &kept {
            if let Some((n, c)) = fit_plane(&all[r], &tri, &pos) {
                if all[r].iter().all(|&f| tri[f].iter().all(|&v| (pos[v as usize] - c).dot(n).abs() <= tol)) {
                    sides[r].n = n;
                    sides[r].c = c;
                }
            }
        }
    }
    // Truly flat sides only: the exact shape must lie on the plane under the
    // triangles (a strip around a cylinder can be within the tolerance of a plane,
    // and pushing its vertices onto it would dent the curve and its shading).
    {
        let mut at: Vec<(usize, Vec3)> = Vec::new();
        for f in 0..nt {
            if let Some(s) = side_of[f] {
                let (n, c) = (sides[s].n, sides[s].c);
                for q in samples(&pos, &tri[f]) {
                    at.push((s, q - n * (q - c).dot(n)));
                }
            }
        }
        let pts: Vec<Vec3> = at.iter().map(|x| x.1).collect();
        let mut dd = vec![0.0f32; pts.len()];
        dist(&pts, &mut dd);
        // Curved: more than 1 in 20 points off the plane (a point just past an
        // edge of the side measures the distance to that edge instead), or any
        // point off by the tolerance.
        let mut count = vec![(0usize, 0usize); sides.len()];
        let mut curved = vec![false; sides.len()];
        for ((s, _), d) in at.iter().zip(&dd) {
            count[*s].0 += 1;
            if d.abs() > tol * FLAT {
                count[*s].1 += 1;
            }
            if d.abs() > tol {
                curved[*s] = true;
            }
        }
        for (s, (all, off)) in count.iter().enumerate() {
            if off * 20 > *all {
                curved[s] = true;
            }
        }
        // Each big side's plane, fitted to the simplified triangles, sits a
        // little off: fitted again to the exact shape and checked again (a
        // face that looked curved is then flat; and where two sides meet at a
        // sharp angle, a plane a little off moves the line where they meet a
        // lot: a roof's eaves stayed ragged). A curved strip stays off its best
        // plane. Only big sides (a few triangles on a curve can fit a plane by
        // luck), turned by up to 3 degrees.
        let mut refit: Vec<Option<(Vec3, Vec3)>> = vec![None; sides.len()];
        // Each side's samples (indices into `at`), so each side reads only its own.
        let mut of_side: Vec<Vec<usize>> = vec![Vec::new(); sides.len()];
        for (i, (t, _)) in at.iter().enumerate() {
            of_side[*t].push(i);
        }
        for s in 0..sides.len() {
            if count[s].0 < REFIT_SAMPLES || of_side[s].iter().any(|&i| dd[i].abs() > tol) {
                continue;
            }
            let (n, c) = (sides[s].n, sides[s].c);
            let u = n.any_orthonormal_vector();
            let w = n.cross(u);
            // Height of the exact surface over the plane: h = a x + b y + k.
            let mut m = [[0.0f64; 3]; 3];
            let mut r = [0.0f64; 3];
            for &i in &of_side[s] {
                let (q, d) = (&at[i].1, &dd[i]);
                let row = [(*q - c).dot(u) as f64, (*q - c).dot(w) as f64, 1.0];
                let h = -*d as f64;
                for i in 0..3 {
                    for j in 0..3 {
                        m[i][j] += row[i] * row[j];
                    }
                    r[i] += row[i] * h;
                }
            }
            if let Some([a, b, k]) = solve3(m, r) {
                let n2 = (n - u * a as f32 - w * b as f32).normalize_or_zero();
                if n2.dot(n) >= REFIT_DOT {
                    refit[s] = Some((n2, c + n * k as f32));
                }
            }
        }
        if refit.iter().any(|r| r.is_some()) {
            let mut at2: Vec<(usize, Vec3)> = Vec::new();
            for f in 0..nt {
                if let Some(s) = side_of[f] {
                    if let Some((n, c)) = refit[s] {
                        for q in samples(&pos, &tri[f]) {
                            at2.push((s, q - n * (q - c).dot(n)));
                        }
                    }
                }
            }
            let pts: Vec<Vec3> = at2.iter().map(|x| x.1).collect();
            let mut d2 = vec![0.0f32; pts.len()];
            dist(&pts, &mut d2);
            let mut count2 = vec![(0usize, 0usize, false); sides.len()];
            let mut faces_of: Vec<Vec<usize>> = vec![Vec::new(); sides.len()];
            for f in 0..nt {
                if let Some(s) = side_of[f] {
                    faces_of[s].push(f);
                }
            }
            for ((s, _), d) in at2.iter().zip(&d2) {
                count2[*s].0 += 1;
                count2[*s].1 += (d.abs() > tol * FLAT) as usize;
                count2[*s].2 |= d.abs() > tol;
            }
            for s in 0..sides.len() {
                let (all, off, far) = count2[s];
                // The triangles' own corners must stay near the new plane too.
                if let Some((n, c)) = refit[s] {
                    let close = faces_of[s].iter().all(|&f| tri[f].iter().all(|&v| (pos[v as usize] - c).dot(n).abs() <= tol));
                    if all > 0 && !far && off * 50 <= all && close {
                        sides[s].n = n;
                        sides[s].c = c;
                        curved[s] = false;
                    }
                }
            }
        }
        for f in 0..nt {
            if side_of[f].is_some_and(|s| curved[s]) {
                side_of[f] = None;
            }
        }
        if side_of.iter().all(|s| s.is_none()) {
            return None;
        }
    }
    // Sides on one plane again, now that the planes are checked (one fitted
    // again to the exact shape can now meet a piece of its face it missed):
    // the smaller side's corners must lie near the bigger one's plane.
    {
        let mut area = vec![0.0f32; sides.len()];
        for f in 0..nt {
            if let Some(s) = side_of[f] {
                area[s] += face(&pos, &tri[f]).length();
            }
        }
        let mut order: Vec<usize> = (0..sides.len()).filter(|&s| area[s] > 0.0).collect();
        order.sort_by(|&a, &b| area[b].total_cmp(&area[a]).then(a.cmp(&b)));
        let mut faces_of: Vec<Vec<usize>> = vec![Vec::new(); sides.len()];
        for f in 0..nt {
            if let Some(s) = side_of[f] {
                faces_of[s].push(f);
            }
        }
        // Whether a corner of side i is off side j's plane (asked only of pairs
        // that could join).
        let far = |i: usize, j: usize| {
            let b = &sides[j];
            faces_of[i].iter().any(|&f| tri[f].iter().any(|&v| (pos[v as usize] - b.c).dot(b.n).abs() > fit))
        };
        let mut root: Vec<usize> = (0..sides.len()).collect();
        let mut kept: Vec<usize> = Vec::new();
        for &i in &order {
            let a = &sides[i];
            let into = kept.iter().copied().find(|&j| {
                let b = &sides[j];
                a.mat == b.mat && a.reg == b.reg && crate::simplify::same_color(a.color, b.color) && a.n.dot(b.n) >= FLAT_DOT && !far(i, j)
            });
            match into {
                Some(j) => root[i] = j,
                None => kept.push(i),
            }
        }
        for s in side_of.iter_mut().flatten() {
            *s = root[*s];
        }
    }
    let mut alive = vec![true; nt];
    let mut gone = vec![false; nv];
    let mut rim: Vec<Option<bool>> = vec![None; nv];
    let mut tside: Vec<Option<usize>> = side_of.clone();
    let mut total = 0;
    for _ in 0..4 {
        // Sides near each vertex (within three rings of neighbours).
        let mut vtris: Vec<Vec<usize>> = vec![Vec::new(); nv];
        let mut vadj: Vec<Vec<u32>> = vec![Vec::new(); nv];
        for (f, t) in tri.iter().enumerate() {
            if !alive[f] {
                continue;
            }
            for k in 0..3 {
                vtris[t[k] as usize].push(f);
                for o in [t[(k + 1) % 3], t[(k + 2) % 3]] {
                    if !vadj[t[k] as usize].contains(&o) {
                        vadj[t[k] as usize].push(o);
                    }
                }
            }
        }
        // The sides of the triangles at every vertex at most two steps away
        // (three rings of triangles). Each step joins the neighbours' lists, so a
        // big fan is walked once, not once per vertex near it.
        let mut near: Vec<Vec<usize>> = (0..nv)
            .map(|v| {
                let mut out: Vec<usize> = vtris[v].iter().filter_map(|&f| tside[f]).collect();
                out.sort_unstable();
                out.dedup();
                out
            })
            .collect();
        for _ in 0..2 {
            near = (0..nv)
                .map(|v| {
                    let mut out = near[v].clone();
                    for &w in &vadj[v] {
                        out.extend_from_slice(&near[w as usize]);
                    }
                    out.sort_unstable();
                    out.dedup();
                    out
                })
                .collect();
        }

        // 2. Vertices onto the sides, edges and corners.
        let mut want: Vec<(usize, Vec3)> = Vec::new();
        let mut second: HashMap<usize, Vec3> = HashMap::new();
        let mut plain: HashMap<usize, Vec3> = HashMap::new();
        let (mut sharp, group) = if sharp_on { sharp_edges(&tri, &alive, &tside, &vtris, &near, &sides, &pos, &border, tol, cell) } else { Default::default() };
        *used |= !sharp.is_empty();
        for v in 0..nv {
            if border[v] || vtris[v].is_empty() {
                continue;
            }
            let p = pos[v];
            let mut planes: Vec<(f32, usize)> = near[v].iter().map(|&s| ((p - sides[s].c).dot(sides[s].n).abs(), s)).filter(|(d, _)| *d <= REACH * tol).collect();
            planes.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            // One plane per direction. A vertex on one side near an edge is not
            // on the edge: the grid cuts an edge off about as deep into both
            // sides, so a further plane counts only when not much further.
            let mut pick: Vec<usize> = Vec::new();
            let first = planes.first().map_or(0.0, |x| x.0);
            for (d, s) in planes {
                if d <= 2.0 * (tol + first) && pick.iter().all(|&q| sides[q].n.dot(sides[s].n).abs() < EDGE_DOT) {
                    pick.push(s);
                }
            }
            // The corner of the three nearest planes, else the edge of the two
            // nearest, else the nearest plane, whichever is near enough.
            let at_corner = (pick.len() >= 3).then(|| corner(&sides[pick[0]], &sides[pick[1]], &sides[pick[2]])).flatten().filter(|q| q.distance(p) <= REACH * 1.25 * tol);
            let on_edge = || (pick.len() >= 2).then(|| line_point(&sides[pick[0]], &sides[pick[1]], p)).flatten().filter(|q| q.distance(p) <= REACH * tol);
            let on_plane = || {
                (!pick.is_empty())
                    .then(|| {
                        let s = &sides[pick[0]];
                        let d = (p - s.c).dot(s.n);
                        (d.abs() <= tol).then(|| p - s.n * d)
                    })
                    .flatten()
            };
            // A ragged sharp edge's vertices go onto it, else as usual.
            let usual = at_corner.or_else(on_edge).or_else(on_plane);
            let target = sharp.get(&v).copied().or(usual);
            // If that turns a triangle over or leaves the shape: as usual (from
            // a sharp edge), else onto the nearest plane only.
            let fallback = if sharp.contains_key(&v) { usual } else { on_plane() }.filter(|q| Some(*q) != target);
            if let (Some(_), Some(u)) = (sharp.get(&v), usual) {
                plain.insert(v, u);
            }
            if let Some(q) = target {
                want.push((v, q));
                if let Some(f) = fallback {
                    second.insert(v, f);
                }
            }
        }
        let second_list: Vec<(usize, Vec3)> = {
            let mut l: Vec<(usize, Vec3)> = second.iter().map(|(v, q)| (*v, *q)).collect();
            l.sort_by_key(|x| x.0);
            l
        };
        let pts: Vec<Vec3> = want.iter().map(|w| w.1).chain(second_list.iter().map(|w| w.1)).collect();
        let mut d = vec![0.0f32; pts.len()];
        dist(&pts, &mut d);
        // A sharp edge's spot off the exact shape (at a sharp angle, sides'
        // planes a little off move the line where they meet a lot): its whole
        // group (one ragged edge) takes the usual targets instead (part of a
        // ragged edge moved leaves notches).
        let failed: HashSet<usize> = (0..want.len()).filter(|&i| d[i].abs() > tol && sharp.contains_key(&want[i].0)).map(|i| group[&want[i].0]).collect();
        let swap: Vec<usize> = (0..want.len()).filter(|&i| group.get(&want[i].0).is_some_and(|g| failed.contains(g))).collect();
        if !swap.is_empty() {
            let q: Vec<Vec3> = swap.iter().map(|&i| plain.get(&want[i].0).copied().unwrap_or(pos[want[i].0])).collect();
            let mut dq = vec![0.0f32; q.len()];
            dist(&q, &mut dq);
            for ((&i, q), dq) in swap.iter().zip(q).zip(dq) {
                sharp.remove(&want[i].0);
                want[i].1 = q;
                d[i] = dq;
            }
        }
        let d2 = d.split_off(want.len());
        // All together; then moves that turn a real triangle over are undone, until
        // none do.
        let before: Vec<Vec3> = tri.iter().map(|t| face(&pos, t)).collect();
        let orig = pos.clone();
        let mut moved = vec![false; nv];
        for ((v, q), dq) in want.iter().zip(&d) {
            if dq.abs() <= tol {
                pos[*v] = *q;
                moved[*v] = true;
            }
        }
        let tiny = tol * tol * 0.01;
        let mut check: Vec<usize> = (0..nt).filter(|&f| alive[f]).collect();
        let mut base: HashMap<usize, f32> = HashMap::new();
        for stage in 0..2 {
            let mut retry: Vec<usize> = Vec::new();
            while !check.is_empty() {
                check.sort_unstable();
                check.dedup();
                check.retain(|&f| alive[f] && tri[f].iter().any(|&v| moved[v as usize]));
                // How far off the exact shape each triangle was before (the
                // grid's own error), measured once.
                let new: Vec<usize> = check.iter().copied().filter(|f| !base.contains_key(f)).collect();
                let pts: Vec<Vec3> = new.iter().flat_map(|&f| samples(&orig, &tri[f])).collect();
                let mut dd = vec![0.0f32; pts.len()];
                dist(&pts, &mut dd);
                for (i, &f) in new.iter().enumerate() {
                    base.insert(f, dd[i * SAMPLES..(i + 1) * SAMPLES].iter().fold(0.0f32, |a, x| a.max(x.abs())));
                }
                // Turned over, or off the exact shape between the vertices (more
                // than the tolerance and than before).
                let pts: Vec<Vec3> = check.iter().flat_map(|&f| samples(&pos, &tri[f])).collect();
                let mut dd = vec![0.0f32; pts.len()];
                dist(&pts, &mut dd);
                let mut undo: Vec<usize> = Vec::new();
                for (i, &f) in check.iter().enumerate() {
                    let n = face(&pos, &tri[f]);
                    // Already off (a ragged sharp edge the grid missed): a move
                    // may make it a hair worse (1.53 to 1.56 tolerances undid most
                    // moves along a roof's eaves).
                    let limit = tol.max(base[&f] + tol * SLACK);
                    let off = dd[i * SAMPLES..(i + 1) * SAMPLES].iter().any(|x| x.abs() > limit);
                    // A strip triangle whose corners all went onto the sharp edge
                    // folds flat onto it (it is merged away later).
                    let folds = tri[f].iter().all(|&v| moved[v as usize] && sharp.contains_key(&(v as usize)));
                    let long = (0..3).map(|i| pos[tri[f][i] as usize].distance(pos[tri[f][(i + 1) % 3] as usize])).fold(0.0f32, f32::max);
                    // A sliver flatter than a tenth of the tolerance turning over
                    // is not seen (and is merged away after).
                    let hair = n.length() <= long * tol * HAIR;
                    if off || (!folds && !hair && n.length() > tiny && n.dot(before[f]) <= 0.0) {
                        // Undo the corner that moved furthest (then look again).
                        let far = tri[f].iter().map(|&v| v as usize).filter(|&v| moved[v]).max_by(|&a, &b| pos[a].distance(orig[a]).total_cmp(&pos[b].distance(orig[b])).then(a.cmp(&b)));
                        undo.extend(far);
                    }
                }
                check.clear();
                for v in undo {
                    if moved[v] {
                        moved[v] = false;
                        pos[v] = orig[v];
                        check.extend(vtris[v].iter().copied());
                        retry.push(v);
                    }
                }
            }
            if stage == 1 {
                break;
            }
            for v in retry {
                if let Ok(i) = second_list.binary_search_by_key(&v, |x| x.0) {
                    if d2[i].abs() <= tol {
                        pos[v] = second_list[i].1;
                        moved[v] = true;
                        check.extend(vtris[v].iter().copied());
                    }
                }
            }
        }

        // Strip triangles folded flat onto a sharp edge (all three corners on
        // it): each goes by flipping its long edge with the triangle across it.
        // Its middle corner then splits that triangle in two, on the edge, and the
        // merges below can run along the edge.
        for f in 0..nt {
            if !alive[f] || !tri[f].iter().all(|&v| moved[v as usize] && sharp.contains_key(&(v as usize))) {
                continue;
            }
            for _ in 0..8 {
                let t = tri[f];
                if face(&pos, &t).length() > tiny {
                    break;
                }
                let len = |i: usize| pos[t[i] as usize].distance(pos[t[(i + 1) % 3] as usize]);
                let k = (0..3).max_by(|&i, &j| len(i).total_cmp(&len(j))).unwrap();
                let (a, b, m) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                let ab = pos[b as usize] - pos[a as usize];
                let along = (pos[m as usize] - pos[a as usize]).dot(ab) / ab.length_squared().max(1e-30);
                if !(0.0..=1.0).contains(&along) {
                    break;
                }
                let Some(g) = vtris[a as usize].iter().copied().find(|&g| g != f && alive[g] && (0..3).any(|i| tri[g][i] == b && tri[g][(i + 1) % 3] == a)) else {
                    break;
                };
                let c = tri[g].into_iter().find(|&x| x != a && x != b).unwrap();
                if c == m || fmat[f] != fmat[g] || freg[f] != freg[g] || vtris[c as usize].iter().any(|&h| alive[h] && tri[h].contains(&m)) {
                    break;
                }
                tri[f] = [a, c, m];
                tri[g] = [c, b, m];
                vtris[b as usize].retain(|&h| h != f);
                vtris[c as usize].push(f);
                vtris[a as usize].retain(|&h| h != g);
                vtris[m as usize].push(g);
                for (x, y) in [(c, m), (m, c)] {
                    if !vadj[x as usize].contains(&y) {
                        vadj[x as usize].push(y);
                    }
                }
                tside[f] = tside[g];
            }
        }

        // 3. Which planes each vertex and triangle lie on.
        let eps = tol * 0.02;
        let vplanes: Vec<Vec<usize>> = (0..nv).map(|v| near[v].iter().copied().filter(|&s| (pos[v] - sides[s].c).dot(sides[s].n).abs() <= eps).collect()).collect();
        let tplane: Vec<Option<usize>> = tri
            .iter()
            .enumerate()
            .map(|(f, t)| {
                if !alive[f] {
                    return None;
                }
                let fa = face(&pos, t);
                vplanes[t[0] as usize]
                    .iter()
                    .copied()
                    .filter(|s| vplanes[t[1] as usize].contains(s) && vplanes[t[2] as usize].contains(s))
                    .filter(|&s| sides[s].mat == fmat[f] && sides[s].reg == freg[f])
                    .max_by(|&a, &b| fa.dot(sides[a].n).total_cmp(&fa.dot(sides[b].n)))
            })
            .collect();
        let locked: Vec<bool> = (0..nv)
            .map(|v| {
                border[v]
                    || vplanes[v].is_empty()
                    || vtris[v].iter().any(|&f| tplane[f].is_none() || fmat[f] != fmat[vtris[v][0]] || freg[f] != freg[vtris[v][0]])
                    || vadj[v].iter().any(|&w| !crate::simplify::same_color(color(v as u32), color(w)))
            })
            .collect();

        // Rim vertices: on one side, next to a curve (a rounded edge), where the
        // exact shape already leans (the side may reach a little way onto the
        // curve, within the tolerance). Renderers blend corner normals, so a long
        // triangle reaching across the side from one would smear it with that
        // lean: nothing merges onto them. Measured again when a vertex moved.
        {
            for v in 0..nv {
                if moved[v] {
                    rim[v] = None;
                }
            }
            let cand: Vec<usize> = (0..nv).filter(|&v| !gone[v] && rim[v].is_none() && vplanes[v].len() == 1).collect();
            let e = tol * 0.2;
            let pts: Vec<Vec3> = cand.iter().flat_map(|&v| [Vec3::X, Vec3::Y, Vec3::Z].map(|a| [pos[v] + a * e, pos[v] - a * e])).flatten().collect();
            let mut dd = vec![0.0f32; pts.len()];
            dist(&pts, &mut dd);
            for (i, &v) in cand.iter().enumerate() {
                let g = &dd[i * 6..i * 6 + 6];
                let n = Vec3::new(g[0] - g[1], g[2] - g[3], g[4] - g[5]).normalize_or_zero();
                rim[v] = Some(n.dot(sides[vplanes[v][0]].n) < RIM_DOT);
            }
        }

        // 4. Merge vertices along their sides and edges.
        let signed = |pos: &[Vec3], t: &[u32; 3], s: usize| face(pos, t).dot(sides[s].n);
        let mut vt: Vec<Vec<usize>> = vtris.clone();
        let mut merges = 0;
        loop {
            let mut changed = false;
            for u in 0..nv {
                if locked[u] || gone[u] {
                    continue;
                }
                vt[u].retain(|&f| alive[f]);
                let nb: Vec<u32> = {
                    let mut nb: Vec<u32> = vt[u].iter().flat_map(|&f| tri[f]).filter(|&x| x as usize != u).collect();
                    nb.sort_unstable();
                    nb.dedup();
                    nb
                };
                // Neighbours on every plane u is on; the ones on more planes (corners,
                // edges) first, then the nearest.
                let mut cands: Vec<u32> = nb.iter().copied().filter(|&w| rim[w as usize] != Some(true) && vplanes[u].iter().all(|s| vplanes[w as usize].contains(s))).collect();
                cands.sort_by(|&a, &b| {
                    vplanes[b as usize].len().cmp(&vplanes[a as usize].len()).then(pos[u].distance(pos[a as usize]).total_cmp(&pos[u].distance(pos[b as usize]))).then(a.cmp(&b))
                });
                for w in cands {
                    let shared: Vec<usize> = vt[u].iter().copied().filter(|&f| tri[f].contains(&w)).collect();
                    if shared.len() != 2 {
                        continue;
                    }
                    // Only the two triangles on the edge may have both as neighbours
                    // (else the surface would pinch).
                    let opp: Vec<u32> = shared.iter().map(|&f| *tri[f].iter().find(|&&x| x as usize != u && x != w).unwrap()).collect();
                    vt[w as usize].retain(|&f| alive[f]);
                    let wn: HashSet<u32> = vt[w as usize].iter().flat_map(|&f| tri[f]).collect();
                    let common = nb.iter().filter(|&&x| x != w && wn.contains(&x)).count();
                    if common != 2 || opp[0] == opp[1] {
                        continue;
                    }
                    // Every other triangle of u stays on its plane (w is on all of u's)
                    // and keeps facing the same way.
                    let ok = vt[u].iter().filter(|f| !shared.contains(f)).all(|&f| {
                        let s = tplane[f].unwrap();
                        let t2 = tri[f].map(|x| if x as usize == u { w } else { x });
                        let (a, b) = (signed(&pos, &tri[f], s), signed(&pos, &t2, s));
                        if a > 0.0 { b > 0.0 } else { b >= a }
                    });
                    if !ok {
                        continue;
                    }
                    let pts: Vec<Vec3> = vt[u]
                        .iter()
                        .filter(|f| !shared.contains(f))
                        .flat_map(|&f| samples(&pos, &tri[f].map(|x| if x as usize == u { w } else { x })))
                        .collect();
                    let mut dd = vec![0.0f32; pts.len()];
                    dist(&pts, &mut dd);
                    // Truly flat: the exact shape is on the plane (a quarter of the
                    // tolerance allows for the plane's fit), not a gently curved
                    // strip (those measured 0.7 of it and more).
                    if dd.iter().any(|x| x.abs() > tol * FLAT) {
                        continue;
                    }
                    for &f in &shared {
                        alive[f] = false;
                    }
                    let moving: Vec<usize> = vt[u].iter().copied().filter(|f| !shared.contains(f)).collect();
                    for &f in &moving {
                        for x in tri[f].iter_mut() {
                            if *x as usize == u {
                                *x = w;
                            }
                        }
                        vt[w as usize].push(f);
                    }
                    vt[u].clear();
                    gone[u] = true;
                    merges += 1;
                    changed = true;
                    break;
                }
            }
            if !changed {
                break;
            }
        }
        for f in 0..nt {
            if tplane[f].is_some() {
                tside[f] = tplane[f];
            }
        }
        total += merges;
        if merges == 0 {
            break;
        }
    }
    if total == 0 {
        return None;
    }

    // Safety: each edge still runs once each way, and no new open edges.
    let open_edges = |tri: &[[u32; 3]], alive: &dyn Fn(usize) -> bool| -> Option<usize> {
        let mut dir: HashSet<(u32, u32)> = HashSet::new();
        for (f, t) in tri.iter().enumerate() {
            if alive(f) {
                for k in 0..3 {
                    if !dir.insert((t[k], t[(k + 1) % 3])) {
                        return None;
                    }
                }
            }
        }
        Some(dir.iter().filter(|&&(a, b)| !dir.contains(&(b, a))).count())
    };
    let orig_tri: Vec<[u32; 3]> = mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let was = open_edges(&orig_tri, &|_| true);
    let now = open_edges(&tri, &|f| alive[f]);
    if now.is_none() || (was.is_some() && now > was) {
        return None;
    }

    // The new mesh.
    let mut remap = vec![u32::MAX; nv];
    let mut m = Mesh::default();
    for f in 0..nt {
        if !alive[f] {
            continue;
        }
        for &v in &tri[f] {
            let v = v as usize;
            if remap[v] == u32::MAX {
                remap[v] = m.positions.len() as u32;
                m.positions.push(pos[v].into());
                m.normals.push(mesh.normals[v]);
                m.colors.push(color(v as u32));
                m.materials.push(mesh.materials.get(v).copied().unwrap_or(fmat[f]));
            }
            m.indices.push(remap[v]);
        }
        m.face_materials.push(fmat[f]);
        if mesh.face_regions.len() == nt {
            m.face_regions.push(freg[f]);
        }
    }
    Some(m)
}

/// Points inside a triangle where it is checked against the exact shape.
/// A side refitted to the exact shape needs this many sample points, and may
/// turn by at most this (cosine of about 3 degrees).
const REFIT_SAMPLES: usize = 40;
const REFIT_DOT: f32 = 0.9986;
const SAMPLES: usize = 4;
fn samples(pos: &[Vec3], t: &[u32; 3]) -> [Vec3; SAMPLES] {
    let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
    [(a + b + c) / 3.0, (a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5]
}

/// The plane through triangles: their area-weighted direction, through their
/// area-weighted middle.
fn fit_plane(members: &[usize], tri: &[[u32; 3]], pos: &[Vec3]) -> Option<(Vec3, Vec3)> {
    let (mut an, mut ac, mut w) = (Vec3::ZERO, Vec3::ZERO, 0.0f32);
    for &f in members {
        let t = tri[f];
        let fa = (pos[t[1] as usize] - pos[t[0] as usize]).cross(pos[t[2] as usize] - pos[t[0] as usize]);
        an += fa;
        ac += t.iter().map(|&v| pos[v as usize]).sum::<Vec3>() / 3.0 * fa.length();
        w += fa.length();
    }
    let n = an.normalize_or_zero();
    (n != Vec3::ZERO && w > 0.0).then(|| (n, ac / w))
}

/// The ragged end of a sharp edge (a thin wedge's tip), each vertex with its
/// spot on the true edge. Where a wedge gets thinner than a cell the grid misses
/// it, so it ends in a jagged strip of triangles on neither side, up to several
/// cells back from where its two sides meet. Every vertex of that strip moves
/// onto the edge, all together (one at a time, a vertex passing its unmoved
/// neighbours would turn triangles over); one that also touches a third side
/// (where the edge ends) moves onto the corner. A vertex qualifies when it is on
/// a strip triangle (on no side), near both sides' planes and the line, and all
/// of its triangles are on the two sides, in the strip, or on one third side.
/// Sides on one plane (a face the jagged tip split in pieces) count as one.
#[allow(clippy::too_many_arguments)]
fn sharp_edges(
    tri: &[[u32; 3]],
    alive: &[bool],
    tside: &[Option<usize>],
    vtris: &[Vec<usize>],
    near: &[Vec<usize>],
    sides: &[Side],
    pos: &[Vec3],
    border: &[bool],
    tol: f32,
    cell: f32,
) -> (HashMap<usize, Vec3>, HashMap<usize, usize>) {
    // Each side's stand-in: the first side on its plane.
    let canon: Vec<usize> = (0..sides.len())
        .map(|s| (0..=s).find(|&t| sides[t].n.dot(sides[s].n) > 0.9995 && (sides[s].c - sides[t].c).dot(sides[t].n).abs() < tol).unwrap_or(s))
        .collect();
    let on = |g: usize| tside[g].map(|s| canon[s]);
    let mut out: HashMap<usize, Vec3> = HashMap::new();
    let mut clash: HashSet<usize> = HashSet::new();
    let mut strips: Vec<usize> = Vec::new();
    let ok = |v: usize, a: usize, b: usize| -> Option<Vec3> {
        if border[v] {
            return None;
        }
        let p = pos[v];
        let (sa, sb) = (&sides[a], &sides[b]);
        if (p - sa.c).dot(sa.n).abs() > SHARP_DEPTH * cell || (p - sb.c).dot(sb.n).abs() > SHARP_DEPTH * cell {
            return None;
        }
        let q = line_point(sa, sb, p)?;
        (q.distance(p) <= SHARP_REACH * cell).then_some(q)
    };
    // A strip triangle: on no side, its vertices all near the same sharp pair.
    let strip = |f: usize, a: usize, b: usize| alive[f] && tside[f].is_none() && tri[f].iter().all(|&v| ok(v as usize, a, b).is_some());
    // Or a triangle next to the strip that lies on one of the two sides' planes
    // but was not counted as part of it (the faces near a jagged tip are bumpy).
    let flatish = |f: usize, a: usize, b: usize| {
        tside[f].is_none()
            && tri[f].iter().all(|&v| {
                let p = pos[v as usize];
                ok(v as usize, a, b).is_some() || [a, b].iter().any(|&s| (p - sides[s].c).dot(sides[s].n).abs() <= tol)
            })
    };
    for f in 0..tri.len() {
        if !alive[f] || tside[f].is_some() {
            continue;
        }
        let mut cand: Vec<usize> = tri[f].iter().flat_map(|&v| near[v as usize].iter().map(|&s| canon[s])).collect();
        cand.sort_unstable();
        cand.dedup();
        for (i, &a) in cand.iter().enumerate() {
            for &b in &cand[i + 1..] {
                if sides[a].n.dot(sides[b].n) >= SHARP_DOT || !strip(f, a, b) {
                    continue;
                }
                strips.push(f);
                for &v in &tri[f] {
                    let v = v as usize;
                    // Its triangles' other sides: none (on the edge), or one (its end).
                    let mut third: Option<usize> = None;
                    let mut fits = true;
                    for &g in &vtris[v] {
                        if !alive[g] || flatish(g, a, b) {
                            continue;
                        }
                        match on(g) {
                            Some(s) if s == a || s == b => {}
                            Some(s) if third.is_none_or(|t| t == s) => third = Some(s),
                            _ => fits = false,
                        }
                    }
                    if !fits {
                        continue;
                    }
                    let q = match third {
                        None => ok(v, a, b).unwrap(),
                        Some(c) => match corner(&sides[a], &sides[b], &sides[c]).filter(|q| q.distance(pos[v]) <= SHARP_REACH * cell) {
                            Some(q) => q,
                            None => continue,
                        },
                    };
                    match out.get(&v) {
                        Some(o) if o.distance(q) > cell * 0.01 => {
                            clash.insert(v);
                        }
                        _ => {
                            out.insert(v, q);
                        }
                    }
                }
            }
        }
    }
    for v in clash {
        out.remove(&v);
    }
    // Groups: vertices joined by strip triangles.
    let mut root: HashMap<usize, usize> = out.keys().map(|&v| (v, v)).collect();
    fn find(root: &mut HashMap<usize, usize>, v: usize) -> usize {
        let r = root[&v];
        if r == v {
            return v;
        }
        let top = find(root, r);
        root.insert(v, top);
        top
    }
    for f in strips {
        let vs: Vec<usize> = tri[f].iter().map(|&v| v as usize).filter(|v| out.contains_key(v)).collect();
        for w in vs.windows(2) {
            let (x, y) = (find(&mut root, w[0]), find(&mut root, w[1]));
            if x != y {
                root.insert(x.max(y), x.min(y));
            }
        }
    }
    let keys: Vec<usize> = out.keys().copied().collect();
    let group: HashMap<usize, usize> = keys.into_iter().map(|v| (v, find(&mut root, v))).collect();
    (out, group)
}

/// The point on the line where two sides' planes meet that is nearest `p`.
fn line_point(a: &Side, b: &Side, p: Vec3) -> Option<Vec3> {
    let k = a.n.dot(b.n);
    let det = 1.0 - k * k;
    if det < 1e-4 {
        return None;
    }
    // p moved by a mix of both normals, onto both planes.
    let (da, db) = ((p - a.c).dot(a.n), (p - b.c).dot(b.n));
    let (x, y) = ((da - k * db) / det, (db - k * da) / det);
    Some(p - a.n * x - b.n * y)
}

/// Where three sides' planes meet.
fn corner(a: &Side, b: &Side, c: &Side) -> Option<Vec3> {
    let det = a.n.dot(b.n.cross(c.n));
    if det.abs() < 0.1 {
        return None;
    }
    let (da, db, dc) = (a.n.dot(a.c), b.n.dot(b.c), c.n.dot(c.c));
    Some((b.n.cross(c.n) * da + c.n.cross(a.n) * db + a.n.cross(b.n) * dc) / det)
}

/// Solves a 3x3 linear system (Cramer's rule); None when it is nearly singular.
fn solve3(m: [[f64; 3]; 3], r: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(m);
    let scale = m.iter().flatten().fold(0.0f64, |a, &b| a.max(b.abs()));
    if !(d.abs() > 1e-12 * scale.powi(3)) {
        return None;
    }
    let mut out = [0.0; 3];
    for (i, o) in out.iter_mut().enumerate() {
        let mut mi = m;
        for row in 0..3 {
            mi[row][i] = r[row];
        }
        *o = det(mi) / d;
    }
    Some(out)
}

/// Made again from its sides: first with patches a few degrees off a bigger
/// side taken as part of it (they are, mostly: bits near an edge that fitted
/// by luck), else with every patch its own side (a 0.1 degree bend is real).
fn convex_whole(mesh: &Mesh, tol: f32, cell: f32, dist: &mut dyn FnMut(&[Vec3], &mut [f32])) -> Option<Mesh> {
    convex_rebuild(mesh, tol, cell, dist, true).or_else(|| convex_rebuild(mesh, tol, cell, dist, false))
}

/// Separate pieces (two wedges in one object) each made again from its sides
/// where it can be; a piece that cannot stays as it is. None when none could.
fn convex_parts(mesh: &Mesh, tol: f32, cell: f32, dist: &mut dyn FnMut(&[Vec3], &mut [f32])) -> Option<Mesh> {
    let nt = mesh.triangle_count();
    if nt <= 12 || nt > 200_000 || mesh.face_regions.iter().any(|&r| r != mesh.face_regions[0]) {
        return None;
    }
    let mut root: Vec<u32> = (0..mesh.positions.len() as u32).collect();
    fn find(r: &mut [u32], mut v: u32) -> u32 {
        while r[v as usize] != v {
            r[v as usize] = r[r[v as usize] as usize];
            v = r[v as usize];
        }
        v
    }
    for t in mesh.indices.chunks_exact(3) {
        for k in 0..2 {
            let (a, b) = (find(&mut root, t[k]), find(&mut root, t[k + 1]));
            root[a.max(b) as usize] = a.min(b);
        }
    }
    let mut parts: std::collections::BTreeMap<u32, Vec<usize>> = Default::default();
    for (f, t) in mesh.indices.chunks_exact(3).enumerate() {
        parts.entry(find(&mut root, t[0])).or_default().push(f);
    }
    if parts.len() < 2 || parts.len() > 64 {
        return None;
    }
    let fmat = mesh.triangle_materials();
    let mut out = Mesh::default();
    let mut any = false;
    for faces in parts.values() {
        // The piece as a mesh of its own.
        let mut remap: HashMap<u32, u32> = HashMap::new();
        let mut part = Mesh::default();
        for &f in faces {
            for &v in &mesh.indices[f * 3..f * 3 + 3] {
                let i = *remap.entry(v).or_insert_with(|| {
                    let vi = v as usize;
                    part.positions.push(mesh.positions[vi]);
                    part.normals.push(mesh.normals.get(vi).copied().unwrap_or([0.0, 1.0, 0.0]));
                    part.colors.push(mesh.colors.get(vi).copied().unwrap_or([1.0; 3]));
                    part.materials.push(mesh.materials.get(vi).copied().unwrap_or(fmat[f]));
                    part.positions.len() as u32 - 1
                });
                part.indices.push(i);
            }
            part.face_materials.push(fmat[f]);
        }
        let part = match convex_whole(&part, tol, cell, dist) {
            Some(m) => {
                any = true;
                m
            }
            None => part,
        };
        let base = out.positions.len() as u32;
        out.positions.extend(part.positions);
        out.normals.extend(part.normals);
        out.colors.extend(part.colors);
        out.materials.extend(part.materials);
        out.indices.extend(part.indices.iter().map(|i| i + base));
        out.face_materials.extend(part.face_materials);
    }
    if !mesh.face_regions.is_empty() {
        out.face_regions = vec![mesh.face_regions[0]; out.triangle_count()];
    }
    any.then_some(out)
}

/// A shape with flat sides only that bulges everywhere (a wedge, a roof, a
/// ramp, a box), made again straight from its sides' planes: each corner where
/// three meet, each side one polygon. Moving vertices one by one onto a thin
/// edge (a roof's 20 degree eaves turned at odd angles) passed them over each
/// other and left fans of slivers (1 058 triangles for 8). Only when the mesh is
/// closed, of one material and color, its big flat sides (fitted again
/// to the exact shape) bound it, the new triangles lie on the exact shape and
/// every old vertex lies on the new surface (so nothing is cut off or added
/// that the grid saw). Else None, and the sides are cleaned as before.
fn convex_rebuild(mesh: &Mesh, tol: f32, cell: f32, dist: &mut dyn FnMut(&[Vec3], &mut [f32]), merge: bool) -> Option<Mesh> {
    let nt = mesh.triangle_count();
    if nt <= 12 || nt > 200_000 || tol <= 0.0 {
        return None;
    }
    let pos: Vec<Vec3> = mesh.positions.iter().map(|p| Vec3::from(*p)).collect();
    let tri: Vec<[u32; 3]> = mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let fmat = mesh.triangle_materials();
    if fmat.iter().any(|&m| m != fmat[0]) || mesh.face_regions.iter().any(|&r| r != mesh.face_regions[0]) {
        return None;
    }
    let col0 = mesh.colors.first().copied().unwrap_or([1.0; 3]);
    if mesh.colors.iter().any(|&c| !crate::simplify::same_color(c, col0)) {
        return None;
    }
    // Closed (a crumb beside it must lie on the new surface, below).
    let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
    for t in &tri {
        for k in 0..3 {
            *edges.entry((t[k], t[(k + 1) % 3])).or_default() += 1;
        }
    }
    if edges.iter().any(|(&(a, b), &n)| n != 1 || edges.get(&(b, a)) != Some(&1)) {
        return None;
    }
    let face = |t: &[u32; 3]| (pos[t[1] as usize] - pos[t[0] as usize]).cross(pos[t[2] as usize] - pos[t[0] as usize]);
    // Triangles on one plane, biggest first.
    let mut order: Vec<usize> = (0..nt).collect();
    order.sort_by(|&a, &b| face(&tri[b]).length().total_cmp(&face(&tri[a]).length()).then(a.cmp(&b)));
    // (Looked up by direction: groups whose direction is within a tenth of
    // this one's, each way.)
    let mut groups: Vec<(Vec3, Vec3, Vec<usize>)> = Vec::new();
    let mut by_dir: HashMap<[i32; 3], Vec<usize>> = HashMap::new();
    let key = |n: Vec3| (n * 10.0).round().as_ivec3().to_array();
    for f in order {
        let n = face(&tri[f]).normalize_or_zero();
        if n == Vec3::ZERO {
            continue;
        }
        let c = tri[f].iter().map(|&v| pos[v as usize]).sum::<Vec3>() / 3.0;
        let k = key(n);
        let mut found = None;
        for x in -1..=1 {
            for y in -1..=1 {
                for z in -1..=1 {
                    for &g in by_dir.get(&[k[0] + x, k[1] + y, k[2] + z]).map_or(&[][..], |v| &v[..]) {
                        let gr = &groups[g];
                        if gr.0.dot(n) >= FLAT_DOT && tri[f].iter().all(|&v| (pos[v as usize] - gr.1).dot(gr.0).abs() <= tol * 0.5) && found.is_none_or(|h| g < h) {
                            found = Some(g);
                        }
                    }
                }
            }
        }
        match found {
            Some(g) => groups[g].2.push(f),
            None => {
                by_dir.entry(k).or_default().push(groups.len());
                groups.push((n, c, vec![f]));
            }
        }
    }
    let min_area = (cell * 2.0).powi(2);
    // Biggest first: a patch a degree or two off a bigger side is a bit of
    // that side, not one of its own.
    let area_of = |m: &Vec<usize>| -> f32 { m.iter().map(|&f| face(&tri[f]).length() * 0.5).sum() };
    groups.sort_by(|a, b| area_of(&b.2).total_cmp(&area_of(&a.2)));
    let same = if merge { 0.998 } else { 0.99999 };
    let mut planes: Vec<(Vec3, Vec3)> = Vec::new();
    let mut queue: std::collections::VecDeque<(Vec3, Vec<usize>)> = groups.into_iter().map(|g| (g.0, g.2)).collect();
    while let Some((gn, members)) = queue.pop_front() {
        let area: f32 = area_of(&members);
        if area < min_area || planes.iter().any(|p| p.0.dot(gn) >= same) {
            continue;
        }
        let Some((mut n, mut c)) = fit_plane(&members, &tri, &pos) else { continue };
        // Fitted to the exact shape (until it settles, at most 4 times), and
        // kept only when the shape lies on it under its triangles. Settled, the
        // corners do not depend on how the simplifier left the side.
        let mut good = false;
        for _ in 0..4 {
            let at: Vec<Vec3> = members.iter().flat_map(|&f| samples(&pos, &tri[f])).map(|q| q - n * (q - c).dot(n)).collect();
            let mut d = vec![0.0f32; at.len()];
            dist(&at, &mut d);
            // Most points on it (a narrow face's points near its ends
            // measure to the sides past them: left out of the fit).
            let near = d.iter().filter(|x| x.abs() <= tol).count();
            good = near >= 8 && near * 5 >= at.len() * 3;
            if !good {
                break;
            }
            let u = n.any_orthonormal_vector();
            let w = n.cross(u);
            let mut m = [[0.0f64; 3]; 3];
            let mut r = [0.0f64; 3];
            for (q, d) in at.iter().zip(&d).filter(|(_, d)| d.abs() <= tol) {
                let row = [(*q - c).dot(u) as f64, (*q - c).dot(w) as f64, 1.0];
                for i in 0..3 {
                    for j in 0..3 {
                        m[i][j] += row[i] * row[j];
                    }
                    r[i] -= row[i] * *d as f64;
                }
            }
            let Some([a, b, k]) = solve3(m, r) else { break };
            let n2 = (n - u * a as f32 - w * b as f32).normalize_or_zero();
            if n2.dot(n) < REFIT_DOT {
                break;
            }
            c += n * k as f32;
            n = n2;
            if (k.abs() as f32) < tol * 1e-4 && a.abs().max(b.abs()) < 1e-6 {
                break;
            }
        }
        if !good {
            continue;
        }
        // Each side its own: two sides a fraction of a degree apart fall in
        // one patch, and its plane fits neither. Its triangles well off the
        // plane are a patch of their own (and the rest fitted again).
        if !merge {
            let at: Vec<Vec3> = members.iter().flat_map(|&f| samples(&pos, &tri[f])).map(|q| q - n * (q - c).dot(n)).collect();
            let mut d = vec![0.0f32; at.len()];
            dist(&at, &mut d);
            let (mut off, mut on) = (Vec::new(), Vec::new());
            for (i, &f) in members.iter().enumerate() {
                if d[i * SAMPLES..(i + 1) * SAMPLES].iter().all(|x| x.abs() > tol * FLAT) {
                    off.push(f);
                } else {
                    on.push(f);
                }
            }
            if !off.is_empty() && area_of(&off) >= min_area && area_of(&on) >= min_area {
                queue.push_back((gn, on));
                queue.push_back((gn, off));
                continue;
            }
        }
        if !planes.iter().any(|p| p.0.dot(n) >= same && (merge || (c - p.1).dot(p.0).abs() <= tol * 0.1)) {
            planes.push((n, c));
        }
    }
    if planes.len() < 4 || planes.len() > 64 {
        return None;
    }
    // A real side of a bulging shape has nothing in front of it further than
    // the exact shape's distance there (outside, the distance to it is at
    // least the distance to each side's plane). A plane with more in front is a
    // patch near an edge or corner that happened to fit: dropped (a missing
    // side shows below). (Measured against the exact shape: a crumb or the
    // grid's own error may stand a little in front of a real side.)
    let mut exact = vec![0.0f32; pos.len()];
    dist(&pos, &mut exact);
    planes.retain(|(n, c)| pos.iter().zip(&exact).all(|(p, e)| (*p - *c).dot(*n) <= e.max(0.0) + tol));
    if planes.len() < 4 {
        return None;
    }
    // Corners: where three planes meet, behind all the others (in double
    // precision: at a thin wedge's tip the planes meet at a few degrees).
    let eps = tol * 0.05;
    let meet = |a: &(Vec3, Vec3), b: &(Vec3, Vec3), c: &(Vec3, Vec3)| -> Option<Vec3> {
        let (na, nb, nc) = (a.0.as_dvec3(), b.0.as_dvec3(), c.0.as_dvec3());
        let det = na.dot(nb.cross(nc));
        if det.abs() < 1e-6 {
            return None;
        }
        let (da, db, dc) = (na.dot(a.1.as_dvec3()), nb.dot(b.1.as_dvec3()), nc.dot(c.1.as_dvec3()));
        Some(((nb.cross(nc) * da + nc.cross(na) * db + na.cross(nb) * dc) / det).as_vec3())
    };
    // Corners and sides from the planes, checked; or the plane to blame (a
    // patch that fitted by luck), or nothing when it cannot work.
    type Built = (Vec<Vec3>, Vec<u32>, Vec<f32>);
    let mut solve = |planes: &[(Vec3, Vec3)]| -> Result<Built, Option<usize>> {
        let mut corners: Vec<Vec3> = Vec::new();
        for i in 0..planes.len() {
            for j in i + 1..planes.len() {
                for k in j + 1..planes.len() {
                    let Some(q) = meet(&planes[i], &planes[j], &planes[k]) else { continue };
                    if planes.iter().all(|(n, c)| (q - *c).dot(*n) <= eps) && !corners.iter().any(|o| o.distance(q) <= eps) {
                        corners.push(q);
                    }
                }
            }
        }
        // Each side: its corners in order round it, as a fan.
        let mut indices: Vec<u32> = Vec::new();
        let mut areas = vec![0.0f32; planes.len()];
        for (pi, (n, c)) in planes.iter().enumerate() {
            let on: Vec<usize> = (0..corners.len()).filter(|&i| (corners[i] - *c).dot(*n).abs() <= eps).collect();
            if on.len() < 3 {
                continue;
            }
            let mid = on.iter().map(|&i| corners[i]).sum::<Vec3>() / on.len() as f32;
            let u = n.any_orthonormal_vector();
            let w = n.cross(u);
            let mut ring: Vec<(f32, usize)> = on.iter().map(|&i| ((corners[i] - mid).dot(w).atan2((corners[i] - mid).dot(u)), i)).collect();
            ring.sort_by(|a, b| a.0.total_cmp(&b.0));
            for k in 1..ring.len() - 1 {
                let t = [ring[0].1 as u32, ring[k].1 as u32, ring[k + 1].1 as u32];
                let fa = (corners[t[1] as usize] - corners[t[0] as usize]).cross(corners[t[2] as usize] - corners[t[0] as usize]);
                areas[pi] += fa.length() * 0.5;
                if fa.length() <= tol * tol * 1e-3 {
                    continue;
                }
                if fa.dot(*n) > 0.0 {
                    indices.extend(t);
                } else {
                    indices.extend([t[0], t[2], t[1]]);
                }
            }
        }
        let smallest = (0..planes.len()).min_by(|&a, &b| areas[a].total_cmp(&areas[b]));
        // A tiny side: a patch that fitted by luck.
        if let Some(pi) = smallest.filter(|&pi| areas[pi] < min_area) {
            return Err(Some(pi));
        }
        if corners.len() < 4 || indices.len() / 3 < 4 || indices.len() / 3 >= nt {
            return Err(None);
        }
        // Closed, each edge once each way (else two planes nearly alike met in
        // corners almost on each other: the smallest side goes).
        let mut dir: HashSet<(u32, u32)> = HashSet::new();
        let open = indices.chunks_exact(3).any(|t| (0..3).any(|k| !dir.insert((t[k], t[(k + 1) % 3]))));
        if open || dir.iter().any(|&(a, b)| !dir.contains(&(b, a))) {
            return Err(smallest);
        }
        // On the exact shape: points over each new triangle about a cell apart.
        let mut pts: Vec<Vec3> = Vec::new();
        for t in indices.chunks_exact(3) {
            let (a, b, c) = (corners[t[0] as usize], corners[t[1] as usize], corners[t[2] as usize]);
            let long = a.distance(b).max(b.distance(c)).max(c.distance(a));
            let k = ((long / cell).ceil() as usize).clamp(2, 40);
            for i in 0..=k {
                for j in 0..=k - i {
                    let (x, y) = (i as f32 / k as f32, j as f32 / k as f32);
                    pts.push(a + (b - a) * x + (c - a) * y);
                }
            }
        }
        let mut d = vec![0.0f32; pts.len()];
        dist(&pts, &mut d);
        // (Within half the tolerance: a true side lies on the shape, and a
        // thin round bar must not pass as a prism of a few sides.)
        let near = tol * 0.5;
        if d.iter().any(|x| x.abs() > near) {
            // Off the shape: a plane near a real side, a degree or two off, cut
            // into it (an 8 degree wedge's tip): the plane under most of the
            // points off.
            let mut bad = vec![0usize; planes.len()];
            for (q, x) in pts.iter().zip(&d) {
                if x.abs() > near {
                    for (pi, (n, c)) in planes.iter().enumerate() {
                        if (*q - *c).dot(*n).abs() <= eps {
                            bad[pi] += 1;
                        }
                    }
                }
            }
            return Err((0..planes.len()).max_by_key(|&p| (bad[p], usize::MAX - p)));
        }
        // Every old vertex on the new surface where it is on the exact one,
        // and inside or outside both alike elsewhere: nothing the grid saw is
        // cut off or added. (Where the grid missed a thin tip, its ragged end
        // lies inside both.) Else the plane most of the vertices off measure
        // to (a patch a few degrees off a side cut into it).
        let mut blame = vec![0usize; planes.len()];
        for (p, e) in pos.iter().zip(&exact) {
            let (pi, s) = planes.iter().enumerate().map(|(i, (n, c))| (i, (*p - *c).dot(*n))).fold((0, f32::MIN), |a, b| if b.1 > a.1 { b } else { a });
            // (A stretched shape's distance is only a bound: on its surface,
            // inside or outside alike is what is checked.)
            let off = if e.abs() <= tol { s.abs() > tol * 2.0 } else { (s > tol) != (*e > 0.0) && s.abs() > tol };
            if off {
                blame[pi] += 1;
            }
        }
        if blame.iter().any(|&b| b > 0) {
            return Err((0..planes.len()).max_by_key(|&p| (blame[p], usize::MAX - p)));
        }
        Ok((corners, indices, areas))
    };
    let mut tries = 0;
    let mut best = loop {
        match solve(&planes) {
            Ok(b) => break b,
            Err(Some(pi)) if tries < 6 && planes.len() > 4 => {
                planes.remove(pi);
                tries += 1;
            }
            Err(_) => return None,
        }
    };
    // Fewer sides where the shape allows: a small side (a patch a few degrees
    // off a big one, cutting a sliver off an edge, within the tolerance) is
    // left out when the rest still pass.
    loop {
        let total: f32 = best.2.iter().sum();
        let mut small: Vec<usize> = (0..planes.len()).filter(|&i| best.2[i] < total * 0.05).collect();
        small.sort_by(|&a, &b| best.2[a].total_cmp(&best.2[b]));
        let mut better = None;
        for i in small {
            let mut fewer = planes.clone();
            fewer.remove(i);
            if fewer.len() < 4 {
                break;
            }
            if let Ok(b) = solve(&fewer) {
                if b.1.len() < best.1.len() {
                    better = Some((fewer, b));
                    break;
                }
            }
        }
        match better {
            Some((p, b)) => {
                planes = p;
                best = b;
            }
            None => break,
        }
    }
    let (corners, indices, _) = best;
    let new_nt = indices.len() / 3;
    let normal = mesh.normals.first().copied().unwrap_or([0.0, 1.0, 0.0]);
    let mat = mesh.materials.first().copied().unwrap_or(fmat[0]);
    let mut m = Mesh::default();
    m.positions = corners.iter().map(|q| (*q).into()).collect();
    m.normals = vec![normal; corners.len()];
    m.colors = vec![col0; corners.len()];
    m.materials = vec![mat; corners.len()];
    m.indices = indices;
    m.face_materials = vec![fmat[0]; new_nt];
    if mesh.face_regions.len() == nt {
        m.face_regions = vec![mesh.face_regions[0]; new_nt];
    }
    Some(m)
}
