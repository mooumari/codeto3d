//! Texture coordinates (UVs): cuts a mesh into patches that lie nearly flat,
//! lays each patch flat, and packs them all into one square picture, like a
//! sewing pattern. Vertices on a cut get one copy per patch.
//!
//! A patch grows from its biggest triangle over neighbors that face within
//! `CHART_DEGREES` of the patch's average direction, so flattening it along that
//! direction never folds it over.

use std::collections::HashMap;

use glam::{Vec2, Vec3};

use crate::mesh::Mesh;

/// Triangles in one patch face within this many degrees of its average direction.
const CHART_DEGREES: f32 = 55.0;
/// Empty pixels around each patch, so its colors do not bleed into a neighbor's
/// (also when the picture is shrunk for distance).
pub const PADDING: f32 = 4.0;

/// A mesh with texture coordinates.
pub struct Unwrapped {
    /// The mesh, with vertices on patch cuts copied (one per patch).
    pub mesh: Mesh,
    /// For every vertex, the input vertex it came from.
    pub source: Vec<u32>,
    /// Per vertex, in 0..1 (u right, v down, as glTF expects).
    pub uvs: Vec<[f32; 2]>,
    /// Per vertex: tangent along +u, and the sign (w) that gives the bitangent
    /// (toward smaller v) as cross(normal, tangent) * w (glTF's convention).
    pub tangents: Vec<[f32; 4]>,
    /// Number of patches.
    pub charts: usize,
    /// Empty pixels left around each patch (`PADDING`, or less when packed tight).
    pub padding: f32,
    /// How many pixels the patches take across, on average (the square root
    /// of their mean area in the picture).
    pub patch_pixels: f32,
}

/// Patches may come out this much smaller than they would with no room
/// between them; past it the picture is too small for them.
const MOST_SHRINK: f32 = 0.35;

/// Splits `mesh` into patches and packs them into a `size` x `size` picture;
/// none when they do not fit well (see `MOST_SHRINK`).
pub fn unwrap(mesh: &Mesh, size: u32) -> Option<Unwrapped> {
    unwrap_with(mesh, size, PADDING, MOST_SHRINK, None)
}

/// Like [`unwrap`], with each patch laid that much larger than the others
/// as the most `boost` (one per triangle) of its triangles asks: patches
/// with fine detail get more pixels (see `bake::texel_plan`).
pub fn unwrap_boosted(mesh: &Mesh, size: u32, boost: &[f32]) -> Option<Unwrapped> {
    unwrap_with(mesh, size, PADDING, MOST_SHRINK, Some(boost))
}

/// Like [`unwrap`], for a picture size that was asked for and is kept even
/// when the patches are many and small (thousands of needle clusters): the
/// patches lie closer together (one empty pixel around each instead of
/// `PADDING`; colors bleed a little between them in a shrunk picture) and
/// may come out small. None only when they do not fit even so.
pub fn unwrap_tight(mesh: &Mesh, size: u32) -> Option<Unwrapped> {
    unwrap_with(mesh, size, 1.0, 0.0, None)
}

/// [`unwrap_tight`] with patches boosted as in [`unwrap_boosted`].
pub fn unwrap_tight_boosted(mesh: &Mesh, size: u32, boost: &[f32]) -> Option<Unwrapped> {
    unwrap_with(mesh, size, 1.0, 0.0, Some(boost))
}

fn unwrap_with(mesh: &Mesh, size: u32, padding: f32, most_shrink: f32, boost: Option<&[f32]>) -> Option<Unwrapped> {
    let tris: Vec<[u32; 3]> = mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let pos = |i: u32| Vec3::from(mesh.positions[i as usize]);
    let fn_area: Vec<Vec3> = tris.iter().map(|t| (pos(t[1]) - pos(t[0])).cross(pos(t[2]) - pos(t[0])) * 0.5).collect();
    let fnorm: Vec<Vec3> = fn_area.iter().map(|a| a.normalize_or_zero()).collect();

    // Neighbors across shared edges, found by position: the mesh is already cut
    // at material borders and sharp edges, but a patch should run on across a
    // painted border (else every painted spot is a patch of its own, which
    // blurs away when the picture is shrunk). The direction test still cuts
    // at sharp edges.
    let mut weld: HashMap<[u32; 3], u32> = HashMap::new();
    let same: Vec<u32> = mesh
        .positions
        .iter()
        .enumerate()
        .map(|(i, p)| *weld.entry(p.map(f32::to_bits)).or_insert(i as u32))
        .collect();
    let mut edges: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    for (f, t) in tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (same[t[k] as usize], same[t[(k + 1) % 3] as usize]);
            edges.entry((a.min(b), a.max(b))).or_default().push(f as u32);
        }
    }
    let neighbors = |f: usize| -> Vec<u32> {
        let t = tris[f].map(|v| same[v as usize]);
        let mut out = Vec::new();
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            for &g in &edges[&(a.min(b), a.max(b))] {
                if g as usize != f {
                    out.push(g);
                }
            }
        }
        out
    };

    // Grow patches, biggest triangles first.
    let cos_max = CHART_DEGREES.to_radians().cos();
    let mut chart = vec![u32::MAX; tris.len()];
    let mut order: Vec<usize> = (0..tris.len()).collect();
    order.sort_by(|&a, &b| fn_area[b].length().total_cmp(&fn_area[a].length()));
    let mut charts: Vec<(Vec3, Vec<u32>)> = Vec::new();
    for &seed in &order {
        if chart[seed] != u32::MAX {
            continue;
        }
        let id = charts.len() as u32;
        let mut sum = fn_area[seed];
        let mut members = vec![seed as u32];
        chart[seed] = id;
        let mut frontier = vec![seed];
        while let Some(f) = frontier.pop() {
            for g in neighbors(f) {
                let g = g as usize;
                if chart[g] != u32::MAX {
                    continue;
                }
                let dir = sum.normalize_or_zero();
                // Every member must stay within the cone of the new average too.
                if fnorm[g].dot(dir) < cos_max || fnorm[g] == Vec3::ZERO && fn_area[g].length() > 0.0 {
                    continue;
                }
                let new_dir = (sum + fn_area[g]).normalize_or_zero();
                if fnorm[g].dot(new_dir) < cos_max || fnorm[seed].dot(new_dir) < cos_max {
                    continue;
                }
                chart[g] = id;
                sum += fn_area[g];
                members.push(g as u32);
                frontier.push(g);
            }
        }
        charts.push((sum.normalize_or_zero(), members));
    }
    // A patch can drift: drop members that ended up too far from its final
    // direction into patches of their own.
    let mut extra: Vec<(Vec3, Vec<u32>)> = Vec::new();
    for (dir, members) in charts.iter_mut() {
        if *dir == Vec3::ZERO {
            continue;
        }
        members.retain(|&f| {
            let ok = fnorm[f as usize].dot(*dir) > 0.2 || fn_area[f as usize].length() == 0.0;
            if !ok {
                extra.push((fnorm[f as usize], vec![f]));
            }
            ok
        });
    }
    charts.extend(extra);
    charts.retain(|(_, m)| !m.is_empty());
    // Facing within the cone is not enough: a surface that wraps round (the
    // outside of a balloon near its mouth, and the inside seen through the
    // mouth, both facing down) can lie over itself when flattened, and then two
    // places share one spot of the picture. Split such patches.
    let charts = untangle(charts, &tris, &pos, &fn_area, &neighbors);

    // Flatten each patch along its direction; turn it so its box is smallest.
    struct Flat {
        corners: Vec<(u32, u32, Vec2)>, // (face, corner k, point)
        min: Vec2,
        size: Vec2,
    }
    let mut flats: Vec<Flat> = Vec::with_capacity(charts.len());
    for (dir, members) in &charts {
        let (t, b) = flat_frame(*dir);
        let pts: Vec<(u32, u32, Vec2)> = members
            .iter()
            .flat_map(|&f| (0..3).map(move |k| (f, k)))
            .map(|(f, k)| {
                let p = pos(tris[f as usize][k as usize]);
                (f, k, Vec2::new(p.dot(t), p.dot(b)))
            })
            .collect();
        let mut best = (f32::INFINITY, 0.0f32);
        for step in 0..9 {
            let ang = (step as f32 * 10.0).to_radians();
            let (s, c) = ang.sin_cos();
            let (mut lo, mut hi) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
            for (_, _, q) in &pts {
                let r = Vec2::new(c * q.x - s * q.y, s * q.x + c * q.y);
                lo = lo.min(r);
                hi = hi.max(r);
            }
            let area = (hi - lo).x * (hi - lo).y;
            if area < best.0 {
                best = (area, ang);
            }
        }
        let (s, c) = best.1.sin_cos();
        let mut rot: Vec<(u32, u32, Vec2)> = pts.iter().map(|&(f, k, q)| (f, k, Vec2::new(c * q.x - s * q.y, s * q.x + c * q.y))).collect();
        // A patch with fine detail is laid larger (more pixels per meter).
        let grow = boost.map_or(1.0, |b| members.iter().map(|&f| b.get(f as usize).copied().unwrap_or(1.0)).fold(1.0f32, f32::max));
        if grow != 1.0 {
            for (_, _, q) in rot.iter_mut() {
                *q *= grow;
            }
        }
        let (mut lo, mut hi) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
        for (_, _, q) in &rot {
            lo = lo.min(*q);
            hi = hi.max(*q);
        }
        // Lay long patches on their side: the shelves are rows, so a tall
        // strip (a thin rod's side) would make its whole row tall.
        if (hi - lo).y > (hi - lo).x {
            for (_, _, q) in rot.iter_mut() {
                *q = Vec2::new(-q.y, q.x);
            }
            (lo, hi) = (Vec2::new(-hi.y, lo.x), Vec2::new(-lo.y, hi.x));
        }
        flats.push(Flat { corners: rot, min: lo, size: (hi - lo).max(Vec2::splat(1e-9)) });
    }

    // Pack: shelves of patches, tallest first. Find the largest scale (pixels per
    // meter) at which everything fits.
    let s = size as f32;
    let mut order: Vec<usize> = (0..flats.len()).collect();
    order.sort_by(|&a, &b| flats[b].size.y.total_cmp(&flats[a].size.y));
    let total: f32 = flats.iter().map(|f| f.size.x * f.size.y).sum::<f32>().max(1e-12);
    let pack = |scale: f32| -> Option<Vec<Vec2>> {
        let mut at = vec![Vec2::ZERO; flats.len()];
        let (mut x, mut y, mut shelf) = (0.0f32, 0.0f32, 0.0f32);
        for &i in &order {
            let w = flats[i].size.x * scale + padding * 2.0;
            let h = flats[i].size.y * scale + padding * 2.0;
            if w > s {
                return None;
            }
            if x + w > s {
                x = 0.0;
                y += shelf;
                shelf = 0.0;
            }
            if y + h > s {
                return None;
            }
            at[i] = Vec2::new(x + padding, y + padding);
            x += w.ceil();
            shelf = shelf.max(h.ceil());
        }
        Some(at)
    };
    // The scale if the patches filled the picture with no room between them:
    // the room around each patch takes some of that, but when it takes most
    // (many small patches in a small picture) the patches come out a few pixels
    // each, a blur of flat color; and below some size nothing fits at all.
    // A long patch (the side of a thin rod) caps it too: no scale makes it
    // longer than the picture, however small the total.
    let longest = flats.iter().map(|f| f.size.x).fold(0.0f32, f32::max).max(1e-9);
    let ideal = (s * s * 0.8 / total).sqrt().min((s - padding * 2.0 - 1.0) / longest);
    let mut scale = ideal;
    let placed = loop {
        if let Some(at) = pack(scale) {
            break at;
        }
        scale *= 0.95;
        // (Tight packing: a patch under a pixel across shows nothing.)
        if scale < ideal * most_shrink || flats.iter().all(|f| f.size.max_element() * scale < 1.0) {
            return None;
        }
    };
    // New vertices: one per (input vertex, patch).
    let mut out = Mesh::default();
    let mut source = Vec::new();
    let mut uvs = Vec::new();
    let mut key: HashMap<(u32, u32), u32> = HashMap::new();
    let mut new_tris = vec![[0u32; 3]; tris.len()];
    for (ci, fl) in flats.iter().enumerate() {
        for &(f, k, q) in &fl.corners {
            let v = tris[f as usize][k as usize];
            let id = *key.entry((v, ci as u32)).or_insert_with(|| {
                let uv = (placed[ci] + (q - fl.min) * scale) / s;
                uvs.push([uv.x, uv.y]);
                source.push(v);
                (source.len() - 1) as u32
            });
            new_tris[f as usize][k as usize] = id;
        }
    }
    for &v in &source {
        let i = v as usize;
        out.positions.push(mesh.positions[i]);
        out.normals.push(mesh.normals[i]);
        out.colors.push(mesh.colors[i]);
        out.materials.push(mesh.materials[i]);
    }
    out.indices = new_tris.iter().flatten().copied().collect();
    out.face_materials = mesh.face_materials.clone();
    out.face_regions = mesh.face_regions.clone();
    let tangents = tangents(&out, &uvs);
    let patch_pixels = (total / flats.len().max(1) as f32).sqrt() * scale;
    Some(Unwrapped { mesh: out, source, uvs, tangents, charts: flats.len(), padding, patch_pixels })
}

/// Two directions across a patch facing `dir`: where it lies flat.
fn flat_frame(dir: Vec3) -> (Vec3, Vec3) {
    let n = if dir == Vec3::ZERO { Vec3::Z } else { dir };
    let a = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let t = a.cross(n).normalize();
    (t, n.cross(t))
}

/// Whether two flat triangles overlap (more than touching: each is first
/// shrunk a little toward its middle, so neighbors sharing an edge or a
/// corner do not count).
fn flat_overlap(a: &[Vec2; 3], b: &[Vec2; 3]) -> bool {
    let shrink = |t: &[Vec2; 3]| {
        let c = (t[0] + t[1] + t[2]) / 3.0;
        t.map(|p| c + (p - c) * 0.99)
    };
    let (a, b) = (shrink(a), shrink(b));
    for t in [&a, &b] {
        for k in 0..3 {
            let e = t[(k + 1) % 3] - t[k];
            let n = Vec2::new(-e.y, e.x);
            if n == Vec2::ZERO {
                continue;
            }
            let span = |q: &[Vec2; 3]| q.iter().map(|p| p.dot(n)).fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
            let ((alo, ahi), (blo, bhi)) = (span(&a), span(&b));
            if ahi <= blo || bhi <= alo {
                return false;
            }
        }
    }
    true
}

/// Splits patches whose flattened triangles lie over each other: from the
/// biggest triangle, a patch keeps growing over its own triangles that land
/// on free ground; the rest (each connected piece) becomes a new patch, laid
/// flat along its own direction, and is checked the same way.
fn untangle(
    charts: Vec<(Vec3, Vec<u32>)>,
    tris: &[[u32; 3]],
    pos: &dyn Fn(u32) -> Vec3,
    fn_area: &[Vec3],
    neighbors: &dyn Fn(usize) -> Vec<u32>,
) -> Vec<(Vec3, Vec<u32>)> {
    // Which patch (in `queue` order) a triangle is in now, and whether it was taken.
    let mut mark = vec![u32::MAX; tris.len()];
    let mut stamp = 0u32;
    let mut queue = charts;
    let mut done = Vec::with_capacity(queue.len());
    while let Some((dir, members)) = queue.pop() {
        if members.len() < 2 {
            done.push((dir, members));
            continue;
        }
        stamp += 2;
        let (inside, taken) = (stamp, stamp + 1);
        for &f in &members {
            mark[f as usize] = inside;
        }
        let (t, b) = flat_frame(dir);
        let flat = |f: u32| tris[f as usize].map(|v| {
            let p = pos(v);
            Vec2::new(p.dot(t), p.dot(b))
        });
        // A grid of cells about one triangle wide, listing the taken triangles over each.
        let reach: f32 = members
            .iter()
            .map(|&f| {
                let q = flat(f);
                let (lo, hi) = (q[0].min(q[1]).min(q[2]), q[0].max(q[1]).max(q[2]));
                (hi - lo).max_element()
            })
            .sum::<f32>()
            / members.len() as f32;
        let cell = reach.max(1e-9);
        let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        let cells = |q: &[Vec2; 3]| {
            let (lo, hi) = (q[0].min(q[1]).min(q[2]) / cell, q[0].max(q[1]).max(q[2]) / cell);
            let (lo, hi) = (lo.floor(), hi.floor());
            // A huge triangle (rare) is checked against many cells; cap the work.
            let (lo, hi) = (lo.max(Vec2::splat(-1e6)), hi.min(lo + Vec2::splat(4096.0)));
            (lo.x as i32..=hi.x as i32).flat_map(move |x| (lo.y as i32..=hi.y as i32).map(move |y| (x, y)))
        };
        let seed = *members.iter().max_by(|&&x, &&y| fn_area[x as usize].length().total_cmp(&fn_area[y as usize].length())).unwrap();
        let mut kept = vec![seed];
        mark[seed as usize] = taken;
        for c in cells(&flat(seed)) {
            grid.entry(c).or_default().push(seed);
        }
        let mut frontier = vec![seed];
        let mut seen: Vec<u32> = Vec::new();
        while let Some(f) = frontier.pop() {
            for g in neighbors(f as usize) {
                if mark[g as usize] != inside {
                    continue;
                }
                let q = flat(g);
                let mut clash = false;
                seen.clear();
                'look: for c in cells(&q) {
                    if let Some(list) = grid.get(&c) {
                        for &h in list {
                            if !seen.contains(&h) {
                                seen.push(h);
                                if flat_overlap(&q, &flat(h)) {
                                    clash = true;
                                    break 'look;
                                }
                            }
                        }
                    }
                }
                if clash {
                    continue;
                }
                mark[g as usize] = taken;
                for c in cells(&q) {
                    grid.entry(c).or_default().push(g);
                }
                kept.push(g);
                frontier.push(g);
            }
        }
        if kept.len() == members.len() {
            done.push((dir, members));
            continue;
        }
        // The rest, in connected pieces.
        for &f in &members {
            if mark[f as usize] != inside {
                continue;
            }
            stamp += 2;
            let piece_mark = stamp;
            let mut piece = vec![f];
            mark[f as usize] = piece_mark;
            let mut i = 0;
            while i < piece.len() {
                for g in neighbors(piece[i] as usize) {
                    if mark[g as usize] == inside {
                        mark[g as usize] = piece_mark;
                        piece.push(g);
                    }
                }
                i += 1;
            }
            let sum: Vec3 = piece.iter().map(|&g| fn_area[g as usize]).sum();
            let d = sum.normalize_or_zero();
            queue.push((if d == Vec3::ZERO { dir } else { d }, piece));
        }
        // Kept along the direction it was checked in.
        done.push((dir, kept));
    }
    done
}

/// Per-vertex tangents from the UVs: each triangle's direction of +u, summed
/// over a vertex's triangles, made square to the vertex normal.
pub fn tangents(mesh: &Mesh, uvs: &[[f32; 2]]) -> Vec<[f32; 4]> {
    let n = mesh.positions.len();
    let mut tan = vec![Vec3::ZERO; n];
    let mut bit = vec![Vec3::ZERO; n];
    for t in mesh.indices.chunks_exact(3) {
        let [a, b, c] = [t[0] as usize, t[1] as usize, t[2] as usize];
        let (p0, p1, p2) = (Vec3::from(mesh.positions[a]), Vec3::from(mesh.positions[b]), Vec3::from(mesh.positions[c]));
        let (w0, w1, w2) = (Vec2::from(uvs[a]), Vec2::from(uvs[b]), Vec2::from(uvs[c]));
        let (e1, e2) = (p1 - p0, p2 - p0);
        let (d1, d2) = (w1 - w0, w2 - w0);
        let det = d1.x * d2.y - d2.x * d1.y;
        if det.abs() < 1e-20 {
            continue;
        }
        let r = 1.0 / det;
        let tu = (e1 * d2.y - e2 * d1.y) * r;
        let tv = (e2 * d1.x - e1 * d2.x) * r;
        // Weight by the triangle's area in space.
        let w = e1.cross(e2).length();
        let (tu, tv) = (tu.normalize_or_zero() * w, tv.normalize_or_zero() * w);
        for i in [a, b, c] {
            tan[i] += tu;
            bit[i] += tv;
        }
    }
    (0..n)
        .map(|i| {
            let nrm = Vec3::from(mesh.normals[i]).normalize_or_zero();
            let mut t = tan[i] - nrm * nrm.dot(tan[i]);
            if t.length_squared() < 1e-20 {
                let a = if nrm.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
                t = a.cross(nrm);
            }
            let t = t.normalize_or_zero();
            // The bitangent points toward smaller v: "up" in the picture, as normal
            // maps expect (and as viewers that make their own tangents assume).
            let w = if nrm.cross(t).dot(-bit[i]) < 0.0 { -1.0 } else { 1.0 };
            [t.x, t.y, t.z, w]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> Mesh {
        // 24 vertices (split per face, like an export with sharp edges).
        let mut m = Mesh::default();
        let faces = [
            (Vec3::X, Vec3::Y, Vec3::Z),
            (Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z),
            (Vec3::Y, Vec3::Z, Vec3::X),
            (Vec3::NEG_Y, Vec3::Z, Vec3::NEG_X),
            (Vec3::Z, Vec3::NEG_X, Vec3::NEG_Y),
            (Vec3::NEG_Z, Vec3::X, Vec3::NEG_Y),
        ];
        for (n, u, v) in faces {
            let base = m.positions.len() as u32;
            for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                m.positions.push((n + u * a + v * b).to_array());
                m.normals.push(n.to_array());
                m.colors.push([1.0; 3]);
                m.materials.push(0);
            }
            // Counter-clockwise seen from outside.
            let (o0, o1, o2) = (u.cross(v).dot(n) > 0.0, 1, 2);
            let _ = (o1, o2);
            if o0 {
                m.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
            } else {
                m.indices.extend([base, base + 2, base + 1, base, base + 3, base + 2]);
            }
        }
        m
    }

    #[test]
    fn a_cube_unwraps_into_six_patches_without_overlap() {
        let u = unwrap(&cube(), 256).unwrap();
        assert_eq!(u.charts, 6);
        assert_eq!(u.mesh.positions.len(), 24);
        // Every UV inside the picture, and patches' boxes apart.
        for uv in &u.uvs {
            assert!(uv[0] >= 0.0 && uv[0] <= 1.0 && uv[1] >= 0.0 && uv[1] <= 1.0, "{uv:?}");
        }
        let mut boxes = Vec::new();
        for f in u.mesh.indices.chunks_exact(6) {
            let (mut lo, mut hi) = (Vec2::splat(9.0), Vec2::splat(-9.0));
            for &i in f {
                lo = lo.min(Vec2::from(u.uvs[i as usize]));
                hi = hi.max(Vec2::from(u.uvs[i as usize]));
            }
            boxes.push((lo, hi));
        }
        for i in 0..6 {
            for j in i + 1..6 {
                let (a, b) = (boxes[i], boxes[j]);
                let apart = a.1.x <= b.0.x || b.1.x <= a.0.x || a.1.y <= b.0.y || b.1.y <= a.0.y;
                assert!(apart, "patches {i} and {j} overlap");
            }
        }
        // Squares stay square, and the patches use a good part of the picture.
        let (lo, hi) = boxes[0];
        assert!(((hi - lo).x - (hi - lo).y).abs() < 1e-3);
        assert!((hi - lo).x * (hi - lo).y * 6.0 > 0.4, "{:?}", hi - lo);
    }

    #[test]
    fn tangents_follow_u() {
        let u = unwrap(&cube(), 64).unwrap();
        for (i, t) in u.tangents.iter().enumerate() {
            let n = Vec3::from(u.mesh.normals[i]);
            let t3 = Vec3::new(t[0], t[1], t[2]);
            assert!(t3.dot(n).abs() < 1e-4);
            assert!((t3.length() - 1.0).abs() < 1e-4);
        }
    }
}
