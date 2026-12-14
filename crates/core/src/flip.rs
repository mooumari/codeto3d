//! Better triangles on flat sides: edges flipped until each flat stretch is a
//! Delaunay triangulation of the same points.
//!
//! The simplifier and the flat-side pass merge vertices one at a time, and
//! exact meshes cut each face into a fan, so a flat side often comes out as
//! fans from one vertex and long slivers from corner to corner (a laptop's lid,
//! its deck around the keys). Nothing is wrong with the surface, but artists
//! open the file in Blender to edit it, and long thin triangles there are hard
//! to work with (and shade poorly where normals or colors are interpolated).
//!
//! Two triangles sharing an edge, lying in one plane, with one material, color
//! region and color at all four corners, make a four-sided face; when
//! it is strictly convex and its other diagonal gives the better pair (the two
//! angles facing the shared edge add up to more than 180 degrees), the edge is
//! flipped. Repeated until nothing flips: the same points and the same
//! surface, the same number of triangles, the fattest triangles those points
//! allow. Vertices never move, so nothing else (joins, skins, kept data)
//! changes. Normals stay as they were at every corner; a flip that would
//! carry a rim corner's leaning normal further across a flat side is skipped.

use std::collections::HashMap;

use glam::Vec3;

use crate::mesh::Mesh;

/// Two triangles count as one plane when their normals are this close...
const SAME_PLANE_COS: f32 = 0.999_998; // about 0.1 degrees
/// ...and the fourth corner is this close to the first triangle's plane,
/// as a share of the shared edge's length (rounding in f32 alone reaches
/// about 1e-5 on a millimeter edge a third of a meter from the origin).
const OFF_PLANE: f32 = 2e-4;
/// How much more the new diagonal's corner normals may lean off the face (as
/// 1 - cos, summed over both ends) than the old one's: about half a degree.
const LEAN_SLACK: f32 = 1e-4;
/// Vertex colors this close count as the same.
const SAME_COLOR: f32 = 1e-4;
/// A flip must make the angles facing the edge this much less than 180 degrees
/// together (in radians), so near-ties never flip back and forth.
const GAIN: f32 = 1e-4;

/// Flips edges on flat stretches of `mesh` until they are Delaunay. Returns how
/// many edges were flipped.
pub fn improve(mesh: &mut Mesh) -> usize {
    let nt = mesh.indices.len() / 3;
    if nt < 2 {
        return 0;
    }
    let p = |v: u32| Vec3::from(mesh.positions[v as usize]);
    // Undirected edge -> the triangles using it (as (triangle, corner opposite)).
    let key = |a: u32, b: u32| if a < b { (a, b) } else { (b, a) };
    let mut edges: HashMap<(u32, u32), Vec<u32>> = HashMap::with_capacity(nt * 2);
    for t in 0..nt as u32 {
        for k in 0..3 {
            let a = mesh.indices[t as usize * 3 + k];
            let b = mesh.indices[t as usize * 3 + (k + 1) % 3];
            edges.entry(key(a, b)).or_default().push(t);
        }
    }
    let mut queue: Vec<(u32, u32)> = edges.iter().filter(|(_, ts)| ts.len() == 2).map(|(e, _)| *e).collect();
    queue.sort_unstable(); // the same mesh always flips the same way
    let mut flips = 0;
    // Each flip makes the triangulation strictly better, so this ends; the cap
    // only guards against a mesh broken in some way not foreseen.
    let mut budget = nt * 20 + 100;
    while let Some(e) = queue.pop() {
        if budget == 0 {
            break;
        }
        let Some(ts) = edges.get(&e) else { continue };
        if ts.len() != 2 {
            continue;
        }
        let (t1, t2) = (ts[0] as usize, ts[1] as usize);
        let tri = |t: usize| [mesh.indices[t * 3], mesh.indices[t * 3 + 1], mesh.indices[t * 3 + 2]];
        // Turn t1 so it reads (a, b, c) with a-b the shared edge; t2 is then (b, a, d).
        let r1 = tri(t1);
        let Some(i) = (0..3).find(|&i| key(r1[i], r1[(i + 1) % 3]) == e) else { continue };
        let (a, b, c) = (r1[i], r1[(i + 1) % 3], r1[(i + 2) % 3]);
        let r2 = tri(t2);
        let Some(j) = (0..3).find(|&j| r2[j] == b && r2[(j + 1) % 3] == a) else { continue };
        let d = r2[(j + 2) % 3];
        if c == d || edges.contains_key(&key(c, d)) {
            continue;
        }
        if !same_look(mesh, t1, t2, [a, b, c, d]) {
            continue;
        }
        let (pa, pb, pc, pd) = (p(a), p(b), p(c), p(d));
        let n1 = (pb - pa).cross(pc - pa);
        let n2 = (pa - pb).cross(pd - pb);
        let (l1, l2) = (n1.length(), n2.length());
        if l1 <= 0.0 || l2 <= 0.0 {
            continue;
        }
        let (n1, n2) = (n1 / l1, n2 / l2);
        let edge = pa.distance(pb);
        if n1.dot(n2) < SAME_PLANE_COS || n1.dot(pd - pa).abs() > OFF_PLANE * edge {
            continue;
        }
        // Strictly convex: both new triangles face the way the old ones did,
        // with room to spare (a corner on the new diagonal is no quad).
        let n = (n1 + n2).normalize();
        let turn = |p: Vec3, q: Vec3, r: Vec3| n.dot((q - p).cross(r - p));
        let tiny = edge * edge * 1e-6;
        if turn(pa, pd, pc) <= tiny || turn(pd, pb, pc) <= tiny {
            continue;
        }
        // Corners along a flat side's rim share their normal with the round
        // edge beside it; a diagonal between two such corners spreads that
        // lean across the flat face as a soft blotch. Never more lean along
        // the new diagonal than along the old one.
        let lean = |v: u32| 1.0 - Vec3::from(mesh.normals[v as usize]).dot(n).min(1.0);
        if lean(c) + lean(d) > lean(a) + lean(b) + LEAN_SLACK {
            continue;
        }
        let angle = |at: Vec3, u: Vec3, v: Vec3| (u - at).angle_between(v - at);
        if angle(pc, pa, pb) + angle(pd, pa, pb) <= std::f32::consts::PI + GAIN {
            continue;
        }
        // Flip: (a, b, c) + (b, a, d) -> (a, d, c) + (d, b, c).
        mesh.indices[t1 * 3..t1 * 3 + 3].copy_from_slice(&[a, d, c]);
        mesh.indices[t2 * 3..t2 * 3 + 3].copy_from_slice(&[d, b, c]);
        edges.remove(&e);
        let swap = |edges: &mut HashMap<(u32, u32), Vec<u32>>, edge: (u32, u32), from: u32, to: u32| {
            if let Some(ts) = edges.get_mut(&edge) {
                for t in ts.iter_mut() {
                    if *t == from {
                        *t = to;
                    }
                }
            }
        };
        // Edge a-d moved from t2 to t1, edge b-c from t1 to t2.
        swap(&mut edges, key(a, d), t2 as u32, t1 as u32);
        swap(&mut edges, key(b, c), t1 as u32, t2 as u32);
        edges.insert(key(c, d), vec![t1 as u32, t2 as u32]);
        // The four outer edges may now flip.
        queue.extend([key(a, d), key(d, b), key(b, c), key(c, a)]);
        flips += 1;
        budget -= 1;
    }
    flips
}

/// Whether two triangles and their four corners look the same: one material
/// and color region, and the same color at every corner (so the colors
/// across the new pair are what they were across the old one). Normals may
/// differ (the corners along a flat side's rim share theirs with the rounded
/// edge beside it); `improve` keeps them off the new diagonal instead.
fn same_look(m: &Mesh, t1: usize, t2: usize, vs: [u32; 4]) -> bool {
    if m.face_materials.get(t1) != m.face_materials.get(t2) || m.face_regions.get(t1) != m.face_regions.get(t2) {
        return false;
    }
    let v0 = vs[0] as usize;
    let c0 = Vec3::from(m.colors[v0]);
    vs[1..].iter().all(|&v| {
        let v = v as usize;
        Vec3::from(m.colors[v]).distance_squared(c0) <= SAME_COLOR * SAME_COLOR
            && m.materials.get(v) == m.materials.get(v0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat square with one corner fanned to points along the far sides
    /// comes out with no sliver, the same area and the same triangle count.
    #[test]
    fn a_fan_on_a_flat_side_becomes_fat_triangles() {
        // Corner (0,0); points along the top and right sides of a unit square.
        let mut positions = vec![[0.0, 0.0, 0.0]];
        for i in 0..=8 {
            positions.push([i as f32 / 8.0, 1.0, 0.0]);
        }
        for i in (0..8).rev() {
            positions.push([1.0, i as f32 / 8.0, 0.0]);
        }
        let n = positions.len() as u32;
        let mut indices = Vec::new();
        for v in 1..n - 1 {
            indices.extend([0, v + 1, v]);
        }
        let nt = indices.len() / 3;
        let mut mesh = Mesh {
            normals: vec![[0.0, 0.0, 1.0]; positions.len()],
            colors: vec![[0.5; 3]; positions.len()],
            materials: vec![0; positions.len()],
            positions,
            indices,
            face_materials: vec![0; nt],
            face_regions: Vec::new(),
        };
        let area = |m: &Mesh| -> f32 {
            m.indices.chunks_exact(3).map(|t| {
                let p = |i: u32| Vec3::from(m.positions[i as usize]);
                (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length() / 2.0
            }).sum()
        };
        let min_angle = |m: &Mesh| -> f32 {
            m.indices.chunks_exact(3).map(|t| {
                let p = |i: u32| Vec3::from(m.positions[i as usize]);
                let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                (b - a).angle_between(c - a).min((a - b).angle_between(c - b)).min((a - c).angle_between(b - c))
            }).fold(f32::MAX, f32::min).to_degrees()
        };
        let before = (area(&mesh), min_angle(&mesh));
        let flips = improve(&mut mesh);
        assert!(flips > 0);
        assert_eq!(mesh.indices.len() / 3, nt);
        assert!((area(&mesh) - before.0).abs() < 1e-5, "the surface changed");
        // The two long bare sides from the corner leave little room (about 6
        // degrees at best there), but the fan's 3.8-degree slivers are gone.
        assert!(min_angle(&mesh) > before.1 * 1.5, "smallest angle {} (was {})", min_angle(&mesh), before.1);
        assert_eq!(improve(&mut mesh), 0, "a second pass found more to flip");
        // Every triangle still faces the same way.
        for t in mesh.indices.chunks_exact(3) {
            let p = |i: u32| Vec3::from(mesh.positions[i as usize]);
            assert!((p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).z > 0.0);
        }
    }

    /// A bend between two faces is not flat: nothing flips across it.
    #[test]
    fn a_fold_never_flips() {
        let mut mesh = Mesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.1, 1.0, 0.0], [0.9, -1.0, 0.2]],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            colors: vec![[0.5; 3]; 4],
            materials: vec![0; 4],
            indices: vec![0, 1, 2, 1, 0, 3],
            face_materials: vec![0; 2],
            face_regions: Vec::new(),
        };
        assert_eq!(improve(&mut mesh), 0);
    }
}
