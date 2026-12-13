//! Material and color borders that follow the true shape.
//!
//! The mesher gives each vertex one material and one color, so a border between
//! materials (or a sharp change of color) runs along triangle edges and zigzags
//! with the voxel grid. This pass finds where the change really happens along
//! every edge that crosses a border, puts a vertex there (on the surface), and
//! cuts the triangles so the border runs through those points.
//!
//! Each side of a sharp color border then becomes its own color region
//! (`Mesh::face_regions`). The simplifier keeps region borders in place exactly
//! like material borders, and export gives each side its own copy of the border
//! vertices, so the color jumps along a clean line. Smooth color blends are left
//! alone: they are not borders.

use std::collections::HashMap;

use glam::Vec3;

use crate::mesh::{Field, Mesh, Probe};
use crate::simplify::{color_jump, COLOR_JUMP, COLOR_MATCH};

/// Bisection steps along an edge (the border lands within 1/256 of the edge).
const STEPS: usize = 8;

/// Neighboring triangles whose colors (away from border vertices) differ by
/// more than this in some channel are on different sides of a color border.
const REGION_STEP: f32 = 0.1;

/// Region ids share a u32 with material ids while simplifying (see
/// [`pack_regions`]); this many of each fit.
pub(crate) const PACK: u32 = 1 << 16;

pub fn refine_material_borders(mesh: &mut Mesh, field: &Field) {
    let tri_mat = mesh.triangle_materials();
    let nt = tri_mat.len();
    let differs = |m: &Mesh, a: u32, b: u32| {
        m.materials[a as usize] != m.materials[b as usize] || color_jump(m.colors[a as usize], m.colors[b as usize])
    };
    if !mesh.indices.chunks_exact(3).any(|t| differs(mesh, t[0], t[1]) || differs(mesh, t[1], t[2]) || differs(mesh, t[2], t[0])) {
        return;
    }
    let mut probe = field.probe();
    let h = field.cell_size();
    let pos = |m: &Mesh, i: u32| Vec3::from(m.positions[i as usize]);

    // A new vertex on every edge whose ends differ in material, or jump in color.
    let mut split: HashMap<(u32, u32), u32> = HashMap::new();
    // Vertices on a color border (they belong to both sides).
    let mut on_border: Vec<bool> = vec![false; mesh.positions.len()];
    for f in 0..nt {
        let t = [mesh.indices[f * 3], mesh.indices[f * 3 + 1], mesh.indices[f * 3 + 2]];
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let key = (a.min(b), a.max(b));
            if !differs(mesh, a, b) || split.contains_key(&key) {
                continue;
            }
            let (a, b) = key;
            let (pa, pb) = (pos(mesh, a), pos(mesh, b));
            let (ma, mb) = (mesh.materials[a as usize], mesh.materials[b as usize]);
            let (ca, cb) = (mesh.colors[a as usize], mesh.colors[b as usize]);
            let material = ma != mb;
            // Bisect for the last point that still looks like a's side.
            let on_a = |s: crate::sdf::Sample| {
                if material {
                    s.m == ma
                } else {
                    let c: [f32; 3] = s.c.into();
                    let da: f32 = (0..3).map(|i| (c[i] - ca[i]).abs()).sum();
                    let db: f32 = (0..3).map(|i| (c[i] - cb[i]).abs()).sum();
                    da <= db
                }
            };
            let (mut lo, mut hi) = (0.0f32, 1.0f32);
            for _ in 0..STEPS {
                let mid = 0.5 * (lo + hi);
                if on_a(probe.sample(pa.lerp(pb, mid))) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            if !material {
                // Only a sharp jump is a border. A smooth blend has in-between
                // colors on both sides of the bracket: about half the step off
                // each end, so the match must be tighter than that.
                let (sl, sh) = (probe.sample(pa.lerp(pb, lo)), probe.sample(pa.lerp(pb, hi)));
                let step = (Vec3::from(ca) - Vec3::from(cb)).abs().max_element();
                let near = |c: Vec3, want: [f32; 3]| (c - Vec3::from(want)).abs().max_element() <= (step * 0.2).min(COLOR_MATCH);
                if !near(sl.c, ca) || !near(sh.c, cb) {
                    continue;
                }
            }
            // Not right at a corner: that would leave a sliver.
            let p = pa.lerp(pb, (0.5 * (lo + hi)).clamp(0.05, 0.95));
            let v = add_vertex(mesh, &mut probe, h, p, a, Some(ca));
            on_border.push(!material);
            split.insert(key, v);
        }
    }
    if split.is_empty() {
        return;
    }

    // Cut the triangles. Walk each triangle's outline: corners and the new
    // border points between them.
    let mut indices = Vec::with_capacity(mesh.indices.len() + split.len() * 6);
    let mut face_materials = Vec::with_capacity(nt + split.len() * 2);
    let mut outline: Vec<(u32, bool)> = Vec::with_capacity(6);
    let vmat = mesh.materials.clone();
    let fan = |piece: &[(u32, bool)], m: u32, indices: &mut Vec<u32>, face_materials: &mut Vec<u32>| {
        for i in 1..piece.len().saturating_sub(1) {
            indices.extend_from_slice(&[piece[0].0, piece[i].0, piece[i + 1].0]);
            face_materials.push(m);
        }
    };
    let edge = |a: u32, b: u32| (a.min(b), a.max(b));
    for f in 0..nt {
        let t = [mesh.indices[f * 3], mesh.indices[f * 3 + 1], mesh.indices[f * 3 + 2]];
        outline.clear();
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            outline.push((a, true));
            if let Some(&s) = split.get(&edge(a, b)) {
                outline.push((s, false));
            }
        }
        let mat = |v: u32| vmat[v as usize];
        match outline.len() - 3 {
            0 => {
                indices.extend_from_slice(&t);
                face_materials.push(tri_mat[f]);
            }
            1 => {
                // One cut edge (the other edges blend smoothly): fan from the
                // corner across from it.
                let c = (0..3).find(|&k| split.contains_key(&edge(t[(k + 1) % 3], t[(k + 2) % 3]))).unwrap();
                let start = outline.iter().position(|&(v, corner)| corner && v == t[c]).unwrap();
                outline.rotate_left(start);
                fan(&outline, tri_mat[f], &mut indices, &mut face_materials);
            }
            2 => {
                // Two sides: the chord between the two border points splits the
                // outline into two pieces.
                let start = outline.iter().position(|&(_, corner)| !corner).unwrap();
                outline.rotate_left(start);
                let other = outline.iter().skip(1).position(|&(_, corner)| !corner).unwrap() + 1;
                let first = outline[..=other].to_vec();
                let mut second = outline[other..].to_vec();
                second.push(outline[0]);
                for piece in [first, second] {
                    let m = piece.iter().find(|&&(_, c)| c).map(|&(v, _)| mat(v)).unwrap_or(tri_mat[f]);
                    fan(&piece, m, &mut indices, &mut face_materials);
                }
            }
            _ => {
                // Three sides meet inside: fan the pieces around the center.
                let center = t.iter().map(|&v| pos(mesh, v)).sum::<Vec3>() / 3.0;
                let c = add_vertex(mesh, &mut probe, h, center, t[0], None);
                on_border.push(true);
                let n = outline.len();
                for i in 0..n {
                    let (p, q) = (outline[i], outline[(i + 1) % n]);
                    let corner = if p.1 { p.0 } else { q.0 };
                    indices.extend_from_slice(&[c, p.0, q.0]);
                    face_materials.push(mat(corner));
                }
            }
        }
    }
    mesh.indices = indices;
    mesh.face_materials = face_materials;
    if on_border.iter().any(|&b| b) {
        mesh.face_regions = color_regions(mesh, &on_border, &mut probe);
    }
}

/// Splits the surface into regions separated by sharp color borders: triangles
/// joined by an edge are in one region unless their colors (away from border
/// vertices) differ clearly. A border that fades out somewhere leaves both
/// sides one region (its color blends there, as before).
fn color_regions(mesh: &Mesh, on_border: &[bool], probe: &mut Probe) -> Vec<u32> {
    let tris: Vec<[u32; 3]> = mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let tri_mat = mesh.triangle_materials();
    let color: Vec<Vec3> = tris
        .iter()
        .zip(&tri_mat)
        .map(|(t, &m)| {
            // A corner on a material border carries the other material's color;
            // it says nothing about this side.
            let off: Vec<Vec3> = t
                .iter()
                .filter(|&&v| !on_border[v as usize] && mesh.materials[v as usize] == m)
                .map(|&v| Vec3::from(mesh.colors[v as usize]))
                .collect();
            if off.is_empty() {
                let c = t.iter().map(|&v| Vec3::from(mesh.positions[v as usize])).sum::<Vec3>() / 3.0;
                probe.sample(c).c
            } else {
                off.iter().sum::<Vec3>() / off.len() as f32
            }
        })
        .collect();
    let mut edge_faces: HashMap<(u32, u32), Vec<u32>> = HashMap::with_capacity(tris.len() * 3 / 2);
    for (f, t) in tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            edge_faces.entry((a.min(b), a.max(b))).or_default().push(f as u32);
        }
    }
    let mut parent: Vec<u32> = (0..tris.len() as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    for (&(a, b), fs) in &edge_faces {
        // Across an edge on a border (both ends on it), a smaller step already
        // tells the sides apart: subtle stripes are borders too.
        let step = if on_border[a as usize] && on_border[b as usize] { COLOR_JUMP * 0.5 } else { REGION_STEP };
        for w in fs.windows(2) {
            let (f, g) = (w[0] as usize, w[1] as usize);
            if (color[f] - color[g]).abs().max_element() <= step {
                let (a, b) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
                parent[a as usize] = b;
            }
        }
    }
    let mut ids: HashMap<u32, u32> = HashMap::new();
    let regions: Vec<u32> = (0..tris.len() as u32)
        .map(|f| {
            let r = find(&mut parent, f);
            let n = ids.len() as u32;
            *ids.entry(r).or_insert(n)
        })
        .collect();
    if ids.len() <= 1 { Vec::new() } else { regions }
}

/// Packs color regions into the face materials, so the simplifier keeps region
/// borders like material borders. Returns false (and changes nothing) when there
/// are no regions or too many to pack.
pub fn pack_regions(mesh: &mut Mesh) -> bool {
    let nt = mesh.triangle_count();
    if mesh.face_regions.len() != nt {
        return false;
    }
    let fm = mesh.triangle_materials();
    if fm.iter().any(|&m| m >= PACK) || mesh.face_regions.iter().any(|&r| r >= PACK) {
        mesh.face_regions.clear();
        return false;
    }
    mesh.face_materials = fm.iter().zip(&mesh.face_regions).map(|(&m, &r)| m | (r * PACK)).collect();
    true
}

/// Undoes [`pack_regions`] on the simplified mesh.
/// The material part of a (possibly packed) face material.
pub fn face_material(packed: u32) -> u32 {
    packed % PACK
}

pub fn unpack_regions(mesh: &mut Mesh) {
    mesh.face_regions = mesh.face_materials.iter().map(|&m| m / PACK).collect();
    for m in &mut mesh.face_materials {
        *m %= PACK;
    }
}

/// Adds a vertex near `p`, moved onto the surface, with the field's normal. It
/// takes `like`'s material and the given color (or the field's color there).
fn add_vertex(mesh: &mut Mesh, probe: &mut Probe, h: f32, p: Vec3, like: u32, color: Option<[f32; 3]>) -> u32 {
    let e = h * 0.05;
    let grad = |probe: &mut Probe, p: Vec3| {
        let pts = [p + Vec3::X * e, p - Vec3::X * e, p + Vec3::Y * e, p - Vec3::Y * e, p + Vec3::Z * e, p - Vec3::Z * e];
        let mut d = [0.0f32; 6];
        probe.eval_many(&pts, &mut d);
        Vec3::new(d[0] - d[1], d[2] - d[3], d[4] - d[5]) / (2.0 * e)
    };
    // Onto the surface: one Newton step along the field's gradient.
    let mut p = p;
    let g = grad(probe, p);
    let s = probe.sample(p);
    if g.length_squared() > 1e-12 && s.d.abs() < h {
        let q = p - g * (s.d / g.length_squared());
        // Stay near the edge: the step is a correction, not a jump.
        if q.distance(p) < h * 0.5 {
            p = q;
        }
    }
    let n = grad(probe, p).normalize_or_zero();
    let n = if n == Vec3::ZERO { Vec3::from(mesh.normals[like as usize]) } else { n };
    let color = color.unwrap_or_else(|| probe.sample(p).c.into());
    let idx = mesh.positions.len() as u32;
    mesh.positions.push(p.into());
    mesh.normals.push(n.into());
    mesh.colors.push(color);
    mesh.materials.push(mesh.materials[like as usize]);
    idx
}
