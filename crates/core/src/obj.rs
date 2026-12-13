//! Wavefront OBJ export, with four-sided faces (quads) where two triangles make a
//! good one: what artists want when they open a model in Blender to edit it
//! (game engines only draw triangles, so the .glb stays as it is).
//!
//! First step of the quad plan: triangles
//! sharing an edge join when they face nearly the same way, have the same
//! material, and the four-sided face has corners near square. Best pairs
//! first. Flat parts (boxes, tables, walls) come out almost all quads; rows that
//! follow round shapes need the direction-field method, later.
//!
//! With `ObjOptions::quads`, each object is remeshed instead (see `quadmesh`):
//! quads in rows that follow the shape, from a direction field. An object
//! whose remesh fails its checks falls back to pairs.
//!
//! Colors ride on the vertices (`v x y z r g b`, read by Blender), materials in
//! a .mtl file next to it. Baked textures are not carried (yet).

use std::collections::HashMap;
use std::fmt::Write as _;

use glam::{Mat3, Mat4, Vec3};

use crate::material::Materials;
use crate::mesh::Mesh;
use crate::quadmesh::{self, QuadMesh};
use crate::{BuiltObject, Result, Scene};

/// Two triangles join only when they face within this of each other (degrees).
const MAX_BEND_DEGREES: f32 = 20.0;
/// And every corner of the four-sided face is within this of square (degrees).
const MAX_CORNER_OFF_DEGREES: f32 = 45.0;

/// How to make the faces.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ObjOptions {
    /// Remesh every object into quads in rows that follow the shape (a
    /// direction field; slower, and the mesh is evenly spaced, so often
    /// bigger), instead of joining the exported triangles in pairs.
    pub quads: bool,
}

/// What the export made.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ObjStats {
    pub quads: usize,
    pub triangles: usize,
    /// Share of the surface (by area) in quads, 0 to 1.
    pub quad_area: f32,
    /// Share of vertices with four edges (as in a regular grid), 0 to 1.
    pub valence4: f32,
    /// How far quad corners are from square (degrees): half within
    /// `corner_median`, all within `corner_worst`.
    pub corner_median: f32,
    pub corner_worst: f32,
    /// Objects whose remesh failed its checks and were paired instead (with `quads`).
    pub fallbacks: usize,
}

/// The .obj text, the .mtl text (`mtl_name` is the file name the .obj points to),
/// and what was made.
pub fn build_obj(scene: &Scene, mtl_name: &str, opts: ObjOptions) -> Result<(String, String, ObjStats)> {
    let mats = Materials::from_scene(scene)?;
    let times = std::env::var_os("CODETO3D_TIMES").is_some();
    let watch = crate::Watch::start();
    let built = crate::build_objects(scene, &mats)?;
    if times {
        eprintln!("  obj: objects built in {:.2} s", watch.secs());
    }
    let mut out = String::new();
    let _ = writeln!(out, "# codeto3d\nmtllib {mtl_name}");
    // Every object with a surface, and where it is.
    let mut list: Vec<(&BuiltObject, Mat4)> = Vec::new();
    fn walk<'a>(o: &'a BuiltObject, parent: Mat4, list: &mut Vec<(&'a BuiltObject, Mat4)>) {
        let world = parent * crate::transform_matrix(&o.transform);
        if !o.mesh.indices.is_empty() {
            list.push((o, world));
        }
        for c in &o.children {
            walk(c, world, list);
        }
    }
    for o in &built {
        walk(o, Mat4::IDENTITY, &mut list);
    }
    // Remeshed, or None: paired (Some(true): because the remesh failed).
    let remeshed: Vec<(Option<QuadMesh>, bool)> = if opts.quads {
        crate::par::par_map(&list, |(o, _)| {
            // Flat-sided objects whose triangles pair into square quads (a box,
            // a crate) are best as they are: few faces, exact corners.
            if pairs_are_square(o) {
                return (None, false);
            }
            let q = quadmesh::remesh(&o.mesh, &o.field, quadmesh::default_edge(&o.mesh, o.voxel_size), o.tolerance);
            let failed = q.is_none();
            (q, failed)
        })
    } else {
        vec![(None, false); list.len()]
    };
    if times {
        eprintln!("  obj: remeshed after {:.2} s", watch.secs());
    }
    let mut w = Writer { out, next_v: 1, next_n: 1, stats: ObjStats::default(), pos: Vec::new(), faces: Vec::new() };
    for ((o, world), (q, failed)) in list.iter().zip(remeshed) {
        match q {
            Some(q) => w.quad_mesh(&o.path, &q, *world, &mats),
            None => {
                if failed {
                    w.stats.fallbacks += 1;
                }
                let (m, _) = o.shaded();
                w.mesh(&o.path, &m, *world, &mats);
            }
        }
    }
    let st = quadmesh::quad_stats(&w.pos, &w.faces);
    w.stats.quads = st.quads;
    w.stats.triangles = st.triangles;
    w.stats.quad_area = st.quad_area;
    w.stats.valence4 = st.valence4;
    w.stats.corner_median = st.corner_median;
    w.stats.corner_worst = st.corner_worst;
    Ok((w.out, mtl(&mats), w.stats))
}

/// Whether pairing the object's triangles gives quads only, every corner
/// within 5 degrees of square.
fn pairs_are_square(o: &BuiltObject) -> bool {
    let m = &o.mesh;
    let pos: Vec<Vec3> = m.positions.iter().map(|&p| p.into()).collect();
    let tris: Vec<[u32; 3]> = m.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let faces = pair_quads(&tris, &pos, &m.triangle_materials());
    if faces.iter().any(|f| f.0.len() != 4) {
        return false;
    }
    let st = quadmesh::quad_stats(&pos, &faces.into_iter().map(|f| f.0).collect::<Vec<_>>());
    st.corner_worst <= 5.0 && st.open_edges == 0 && st.bad_edges == 0
}

struct Writer {
    out: String,
    /// OBJ numbers vertices (and normals) from 1, across the whole file.
    next_v: usize,
    next_n: usize,
    stats: ObjStats,
    /// Every face written (world space), for measuring.
    pos: Vec<Vec3>,
    faces: Vec<Vec<u32>>,
}

impl Writer {
    fn use_mtl(&mut self, current: &mut u32, mat: u32, mats: &Materials) {
        if mat != *current {
            *current = mat;
            let name = mats.list.get(mat as usize).map_or("default", |m| m.name.as_str());
            let _ = writeln!(self.out, "usemtl {}", mtl_name_of(name));
        }
    }

    /// A remeshed object: positions once (closed where the shape is), a normal
    /// per corner.
    fn quad_mesh(&mut self, path: &str, q: &QuadMesh, world: Mat4, mats: &Materials) {
        let normal_m = Mat3::from_mat4(world).inverse().transpose();
        let flip = Mat3::from_mat4(world).determinant() < 0.0;
        let pos: Vec<Vec3> = q.positions.iter().map(|&p| world.transform_point3(p)).collect();
        let _ = writeln!(self.out, "o {}", path.replace(char::is_whitespace, "_"));
        for (i, p) in pos.iter().enumerate() {
            let c = q.colors.get(i).copied().unwrap_or([1.0; 3]).map(|v| crate::color::linear_to_srgb(v.clamp(0.0, 1.0)));
            let _ = writeln!(self.out, "v {} {} {} {:.4} {:.4} {:.4}", p.x, p.y, p.z, c[0], c[1], c[2]);
        }
        for n in &q.normals {
            let n = (normal_m * *n).normalize_or_zero();
            let _ = writeln!(self.out, "vn {:.5} {:.5} {:.5}", n.x, n.y, n.z);
        }
        let mut order: Vec<usize> = (0..q.faces.len()).collect();
        order.sort_by_key(|&i| q.faces[i].mat);
        let mut current = u32::MAX;
        let (base, nbase, pbase) = (self.next_v, self.next_n, self.pos.len() as u32);
        for i in order {
            let f = &q.faces[i];
            self.use_mtl(&mut current, f.mat, mats);
            let mut corners: Vec<(u32, u32)> = f.v.iter().copied().zip(f.n.iter().copied()).collect();
            if flip {
                corners.reverse();
            }
            self.out.push('f');
            for &(v, n) in &corners {
                let _ = write!(self.out, " {}//{}", base + v as usize, nbase + n as usize);
            }
            self.out.push('\n');
            self.faces.push(corners.iter().map(|c| pbase + c.0).collect());
        }
        self.pos.extend(pos);
        self.next_v += q.positions.len();
        self.next_n += q.normals.len();
    }

    fn mesh(&mut self, path: &str, m: &Mesh, world: Mat4, mats: &Materials) {
        let normal_m = Mat3::from_mat4(world).inverse().transpose();
        let flip = Mat3::from_mat4(world).determinant() < 0.0;
        let pos: Vec<Vec3> = m.positions.iter().map(|&p| world.transform_point3(p.into())).collect();
        let _ = writeln!(self.out, "o {}", path.replace(char::is_whitespace, "_"));
        for (i, p) in pos.iter().enumerate() {
            let c = m.colors.get(i).copied().unwrap_or([1.0; 3]).map(|v| crate::color::linear_to_srgb(v.clamp(0.0, 1.0)));
            let _ = writeln!(self.out, "v {} {} {} {:.4} {:.4} {:.4}", p.x, p.y, p.z, c[0], c[1], c[2]);
        }
        for n in &m.normals {
            let n = (normal_m * Vec3::from(*n)).normalize_or_zero();
            let _ = writeln!(self.out, "vn {:.5} {:.5} {:.5}", n.x, n.y, n.z);
        }
        let mut tris: Vec<[u32; 3]> = m.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
        if flip {
            tris.iter_mut().for_each(|t| t.swap(1, 2));
        }
        let fmat = m.triangle_materials();
        let faces = pair_quads(&tris, &pos, &fmat);
        // By material, so each `usemtl` comes once.
        let mut order: Vec<usize> = (0..faces.len()).collect();
        order.sort_by_key(|&i| faces[i].1);
        let mut current = u32::MAX;
        // Normals are numbered like the vertices here (one each).
        let (base, nbase, pbase) = (self.next_v, self.next_n, self.pos.len() as u32);
        for i in order {
            let (f, mat) = &faces[i];
            self.use_mtl(&mut current, *mat, mats);
            self.out.push('f');
            for &v in f {
                let _ = write!(self.out, " {}//{}", base + v as usize, nbase + v as usize);
            }
            self.out.push('\n');
            self.faces.push(f.iter().map(|&v| pbase + v).collect());
        }
        self.pos.extend(pos.iter().copied());
        self.next_v += pos.len();
        self.next_n += m.normals.len();
    }
}

/// Joins triangles in pairs into four-sided faces, best pairs first. Returns
/// each face (3 or 4 vertices, counter-clockwise like the triangles) and its
/// material.
pub fn pair_quads(tris: &[[u32; 3]], pos: &[Vec3], fmat: &[u32]) -> Vec<(Vec<u32>, u32)> {
    let normal = |t: &[u32; 3]| (pos[t[1] as usize] - pos[t[0] as usize]).cross(pos[t[2] as usize] - pos[t[0] as usize]).normalize_or_zero();
    let normals: Vec<Vec3> = tris.iter().map(normal).collect();
    // Each directed edge's triangle.
    let mut edge: HashMap<(u32, u32), usize> = HashMap::with_capacity(tris.len() * 3);
    for (f, t) in tris.iter().enumerate() {
        for k in 0..3 {
            edge.insert((t[k], t[(k + 1) % 3]), f);
        }
    }
    let cos_bend = MAX_BEND_DEGREES.to_radians().cos();
    let mut cands: Vec<(f32, usize, usize, [u32; 4])> = Vec::new();
    for (f, t) in tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            let Some(&g) = edge.get(&(b, a)) else { continue };
            if g <= f || fmat.get(f) != fmat.get(g) || normals[f] == Vec3::ZERO || normals[f].dot(normals[g]) < cos_bend {
                continue;
            }
            let u = tris[g];
            let Some(d) = u.iter().copied().find(|&x| x != a && x != b) else { continue };
            if d == c {
                continue;
            }
            // Around the face: c, a, d, b (a -> b is t's edge, b -> a is u's).
            let q = [c, a, d, b];
            if let Some(off) = corners_off(&q, pos, (normals[f] + normals[g]).normalize_or_zero()) {
                if off <= MAX_CORNER_OFF_DEGREES {
                    cands.push((off, f, g, q));
                }
            }
        }
    }
    cands.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
    let mut used = vec![false; tris.len()];
    let mut faces: Vec<(Vec<u32>, u32)> = Vec::with_capacity(tris.len());
    for (_, f, g, q) in cands {
        if used[f] || used[g] {
            continue;
        }
        used[f] = true;
        used[g] = true;
        faces.push((q.to_vec(), fmat.get(f).copied().unwrap_or(0)));
    }
    for (f, t) in tris.iter().enumerate() {
        if !used[f] {
            faces.push((t.to_vec(), fmat.get(f).copied().unwrap_or(0)));
        }
    }
    faces
}

use quadmesh::corners_off;

/// A material name usable in .obj and .mtl files (no spaces).
fn mtl_name_of(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_whitespace() { '_' } else { c }).collect();
    if s.is_empty() { "default".into() } else { s }
}

/// The .mtl file: color, roughness, metal, glow and how solid (the PBR
/// extension Blender reads: Pr, Pm, Ke).
fn mtl(mats: &Materials) -> String {
    let mut out = String::from("# codeto3d\nnewmtl default\nKd 0.8 0.8 0.8\n");
    for m in &mats.list {
        let name = mtl_name_of(&m.name);
        if name == "default" {
            continue;
        }
        let c = m.color.unwrap_or(Vec3::splat(1.0));
        let e = m.emissive * m.emissive_strength;
        let _ = writeln!(
            out,
            "\nnewmtl {name}\nKd {:.4} {:.4} {:.4}\nPr {:.3}\nPm {:.3}\nKe {:.4} {:.4} {:.4}\nd {:.3}",
            c.x, c.y, c.z, m.roughness, m.metallic, e.x, e.y, e.z, m.opacity
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_square_of_two_triangles_is_one_quad() {
        let pos = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
        let f = pair_quads(&[[0, 1, 2], [0, 2, 3]], &pos, &[0, 0]);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].0.len(), 4);
        // Same turning as the triangles.
        let q = &f[0].0;
        let n = (pos[q[1] as usize] - pos[q[0] as usize]).cross(pos[q[2] as usize] - pos[q[0] as usize]);
        assert!(n.z > 0.0, "{q:?}");
    }

    #[test]
    fn a_fold_a_thin_sliver_or_two_materials_stay_triangles() {
        let pos = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 1.0)];
        // Folded 45 degrees.
        assert_eq!(pair_quads(&[[0, 1, 2], [0, 2, 3]], &pos, &[0, 0]).len(), 2);
        // Two materials.
        let flat = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
        assert_eq!(pair_quads(&[[0, 1, 2], [0, 2, 3]], &flat, &[0, 1]).len(), 2);
        // A long thin kite: corners far from square.
        let kite = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, -0.05, 0.0), Vec3::new(2.0, 0.0, 0.0), Vec3::new(1.0, 0.05, 0.0)];
        assert_eq!(pair_quads(&[[0, 1, 2], [0, 2, 3]], &kite, &[0, 0]).len(), 2);
    }
}
