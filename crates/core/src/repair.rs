//! Makes contoured meshes manifold.
//!
//! Dual contouring puts one vertex per surface sheet in each cell. Where two
//! sheets touch inside a cell (thin walls, pinches, saddles), more than two
//! triangles can end up sharing an edge, and an edge shared by four triangles
//! breaks tools that expect a proper surface. The geometry is fine; only the
//! connectivity is ambiguous. This pass:
//!
//! 1. deletes "fins": two triangles over the same three vertices facing opposite
//!    ways (zero volume, they cancel out);
//! 2. at each edge with more than two triangles, pairs the triangles up by angle
//!    around the edge, so each pair bounds one solid wedge;
//! 3. gives each vertex one copy per fan of triangles around it, so touching
//!    sheets become separate surfaces that meet at the same positions.
//!
//! Every edge then has exactly two triangles, except in rare cases where no
//! vertex split can separate them (those are left as they are).

use std::collections::HashMap;

use glam::Vec3;

use crate::mesh::Mesh;

pub fn make_manifold(mesh: &mut Mesh) {
    if !remove_fins(mesh) && !has_non_manifold_edges(mesh) {
        return;
    }
    split_fans(mesh, false);
    // Where a surface touches itself, the first pairing can leave one fan that
    // crosses the edge twice; the other pairing separates it.
    if has_non_manifold_edges(mesh) {
        split_fans(mesh, true);
    }
}

fn edge_counts(indices: &[u32]) -> HashMap<(u32, u32), u32> {
    let mut edges = HashMap::with_capacity(indices.len());
    for t in indices.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    edges
}

fn has_non_manifold_edges(mesh: &Mesh) -> bool {
    edge_counts(&mesh.indices).values().any(|&c| c > 2)
}

/// Removes pairs of opposite triangles over the same vertices. Returns whether any were found.
fn remove_fins(mesh: &mut Mesh) -> bool {
    let n = mesh.indices.len() / 3;
    let mut by_set: HashMap<[u32; 3], Vec<usize>> = HashMap::new();
    for f in 0..n {
        let mut s = [mesh.indices[f * 3], mesh.indices[f * 3 + 1], mesh.indices[f * 3 + 2]];
        s.sort_unstable();
        by_set.entry(s).or_default().push(f);
    }
    let mut dead = vec![false; n];
    let mut any = false;
    let mut groups: Vec<&Vec<usize>> = by_set.values().filter(|g| g.len() > 1).collect();
    groups.sort_unstable();
    for g in groups {
        // Cancel faces with opposite winding against each other.
        let parity = |f: usize| {
            let t = &mesh.indices[f * 3..f * 3 + 3];
            // Even rotation of the sorted order or odd.
            let m = t.iter().position(|&v| v == *t.iter().min().unwrap()).unwrap();
            t[(m + 1) % 3] < t[(m + 2) % 3]
        };
        let (mut pos, mut neg): (Vec<usize>, Vec<usize>) = g.iter().partition(|&&f| parity(f));
        while let (Some(a), Some(b)) = (pos.pop(), neg.pop()) {
            dead[a] = true;
            dead[b] = true;
            any = true;
        }
    }
    if any {
        let mut idx = Vec::with_capacity(mesh.indices.len());
        let mut fm = Vec::with_capacity(n);
        for f in 0..n {
            if !dead[f] {
                idx.extend_from_slice(&mesh.indices[f * 3..f * 3 + 3]);
                if let Some(&m) = mesh.face_materials.get(f) {
                    fm.push(m);
                }
            }
        }
        mesh.indices = idx;
        mesh.face_materials = fm;
    }
    any
}

fn split_fans(mesh: &mut Mesh, flip: bool) {
    let nf = mesh.indices.len() / 3;
    let tri = |f: usize| [mesh.indices[f * 3], mesh.indices[f * 3 + 1], mesh.indices[f * 3 + 2]];
    let pos = |v: u32| Vec3::from(mesh.positions[v as usize]);

    // Faces on each undirected edge, in a fixed order.
    let mut edge_faces: HashMap<(u32, u32), Vec<u32>> = HashMap::with_capacity(nf * 3 / 2);
    for f in 0..nf {
        let t = tri(f);
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            edge_faces.entry((a.min(b), a.max(b))).or_default().push(f as u32);
        }
    }
    // partner[f*3+k]: the face across edge k (from t[k] to t[k+1]) of face f.
    let mut partner = vec![u32::MAX; nf * 3];
    let slot = |f: u32, a: u32, b: u32| {
        let t = tri(f as usize);
        (0..3).find(|&k| (t[k] == a && t[(k + 1) % 3] == b) || (t[k] == b && t[(k + 1) % 3] == a)).unwrap()
    };
    let mut link = |f: u32, g: u32, a: u32, b: u32| {
        partner[f as usize * 3 + slot(f, a, b)] = g;
        partner[g as usize * 3 + slot(g, a, b)] = f;
    };
    let mut keys: Vec<(u32, u32)> = edge_faces.keys().copied().collect();
    keys.sort_unstable();
    // Edges whose faces cannot be paired: all their faces stay connected, so the
    // edge keeps its faces (non-manifold, but never opened into a hole).
    let mut unpaired: Vec<(u32, u32)> = Vec::new();
    for (a, b) in keys {
        let fs = &edge_faces[&(a, b)];
        match fs.len() {
            2 => link(fs[0], fs[1], a, b),
            1 => {}
            n if n % 2 == 1 => unpaired.push((a, b)),
            n => {
                // Angle of each face around the edge, and whether it runs a -> b.
                let (pa, pb) = (pos(a), pos(b));
                let axis = (pb - pa).normalize_or_zero();
                let u = axis.any_orthonormal_vector();
                let w = axis.cross(u);
                let mut around: Vec<(f32, bool, u32)> = fs
                    .iter()
                    .map(|&f| {
                        let t = tri(f as usize);
                        let c = *t.iter().find(|&&v| v != a && v != b).unwrap();
                        let d = pos(c) - pa;
                        let forward = (0..3).any(|k| t[k] == a && t[(k + 1) % 3] == b);
                        (d.dot(w).atan2(d.dot(u)), forward, f)
                    })
                    .collect();
                around.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.2.cmp(&y.2)));
                // A face running a -> b can only pair with one running b -> a.
                if around.iter().filter(|x| x.1).count() * 2 != n {
                    unpaired.push((a, b));
                    continue;
                }
                // Pair each a -> b face with the nearest free b -> a face on its
                // solid (back) side, so touching solids are separated. With
                // `flip`, use the open (front) side instead.
                let mut taken = vec![false; n];
                for i in 0..n {
                    let (ang, forward, f) = around[i];
                    if !forward {
                        continue;
                    }
                    let t = tri(f as usize);
                    let normal = (pos(t[1]) - pos(t[0])).cross(pos(t[2]) - pos(t[0]));
                    // Direction of increasing angle at this face.
                    let ahead = -ang.sin() * u + ang.cos() * w;
                    let step = if (normal.dot(ahead) < 0.0) != flip { 1 } else { n - 1 };
                    let mut j = (i + step) % n;
                    while j != i && (around[j].1 || taken[j]) {
                        j = (j + step) % n;
                    }
                    if j != i {
                        taken[j] = true;
                        link(f, around[j].2, a, b);
                    }
                }
            }
        }
    }
    let unpaired: HashMap<(u32, u32), &Vec<u32>> = unpaired.iter().map(|e| (*e, &edge_faces[e])).collect();

    // Around each vertex, faces linked through edges at that vertex form fans.
    let nv = mesh.positions.len();
    let mut vfaces: Vec<Vec<u32>> = vec![Vec::new(); nv];
    for f in 0..nf {
        for v in tri(f) {
            vfaces[v as usize].push(f as u32);
        }
    }
    let mut new_indices = mesh.indices.clone();
    let mut comp: HashMap<u32, usize> = HashMap::new();
    for v in 0..nv as u32 {
        let fs = &vfaces[v as usize];
        if fs.len() < 2 {
            continue;
        }
        comp.clear();
        let mut fans = 0;
        let mut stack = Vec::new();
        for &f0 in fs {
            if comp.contains_key(&f0) {
                continue;
            }
            stack.push(f0);
            comp.insert(f0, fans);
            while let Some(f) = stack.pop() {
                let t = tri(f as usize);
                for k in 0..3 {
                    // Edges of f that touch v.
                    if t[k] != v && t[(k + 1) % 3] != v {
                        continue;
                    }
                    let g = partner[f as usize * 3 + k];
                    if g != u32::MAX {
                        if !comp.contains_key(&g) {
                            comp.insert(g, fans);
                            stack.push(g);
                        }
                    } else {
                        let (p, q) = (t[k], t[(k + 1) % 3]);
                        if let Some(gs) = unpaired.get(&(p.min(q), p.max(q))) {
                            for &g in gs.iter() {
                                if !comp.contains_key(&g) {
                                    comp.insert(g, fans);
                                    stack.push(g);
                                }
                            }
                        }
                    }
                }
            }
            fans += 1;
        }
        for fan in 1..fans {
            let copy = mesh.positions.len() as u32;
            mesh.positions.push(mesh.positions[v as usize]);
            mesh.normals.push(mesh.normals[v as usize]);
            mesh.colors.push(mesh.colors[v as usize]);
            mesh.materials.push(mesh.materials[v as usize]);
            for &f in fs {
                if comp[&f] == fan {
                    for c in 0..3 {
                        if mesh.indices[f as usize * 3 + c] == v {
                            new_indices[f as usize * 3 + c] = copy;
                        }
                    }
                }
            }
        }
    }
    mesh.indices = new_indices;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mesh(positions: &[[f32; 3]], indices: &[u32]) -> Mesh {
        let n = positions.len();
        Mesh {
            positions: positions.to_vec(),
            normals: vec![[0.0, 0.0, 1.0]; n],
            colors: vec![[1.0; 3]; n],
            materials: vec![0; n],
            indices: indices.to_vec(),
            face_materials: Vec::new(),
            face_regions: Vec::new(),
        }
    }

    /// Two tetrahedra sharing one edge: 4 faces on that edge.
    #[test]
    fn touching_tetrahedra_are_separated() {
        let p = [
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.5],
            [0.5, 1.0, 0.5],
            [-1.0, 0.0, 0.5],
            [-0.5, -1.0, 0.5],
        ];
        // Outward-facing tetrahedra (0,1,2,3) and (0,1,4,5).
        let tet = |a: u32, b: u32, c: u32, d: u32| {
            let pts = [p[a as usize], p[b as usize], p[c as usize], p[d as usize]].map(Vec3::from);
            let center = (pts[0] + pts[1] + pts[2] + pts[3]) / 4.0;
            let mut out = Vec::new();
            for [i, j, k] in [[a, b, c], [a, b, d], [a, c, d], [b, c, d]] {
                let (x, y, z) = (Vec3::from(p[i as usize]), Vec3::from(p[j as usize]), Vec3::from(p[k as usize]));
                let n = (y - x).cross(z - x);
                if n.dot(x - center) > 0.0 { out.extend([i, j, k]) } else { out.extend([i, k, j]) }
            }
            out
        };
        let mut idx = tet(0, 1, 2, 3);
        idx.extend(tet(0, 1, 4, 5));
        let mut m = mesh(&p, &idx);
        assert!(has_non_manifold_edges(&m));
        make_manifold(&mut m);
        assert!(edge_counts(&m.indices).values().all(|&c| c == 2));
        assert_eq!(m.indices.len(), 24);
    }

    #[test]
    fn fins_are_removed() {
        let p = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut m = mesh(&p, &[0, 1, 2, 0, 2, 1]);
        make_manifold(&mut m);
        assert!(m.indices.is_empty());
    }
}
