//! Self-crossings: pairs of triangles of one mesh that cut through each other
//! (a surface folded through a thin wall). Triangles that share a corner are not
//! counted (their meeting is the mesh's own edge or corner).

use crate::mesh::Mesh;
use glam::Vec3;
use std::collections::HashMap;

/// Pairs of triangles that cut through each other, counted up to `most` (stops
/// early past it).
pub fn self_crossings(mesh: &Mesh, most: usize) -> usize {
    crossing_pairs(mesh, most).len()
}

/// The triangle pairs (by triangle index) that cut through each other, up to
/// `most` + 1 of them.
pub fn crossing_pairs(mesh: &Mesh, most: usize) -> Vec<(u32, u32)> {
    let tris: Vec<[u32; 3]> = mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    if tris.len() < 2 {
        return Vec::new();
    }
    let p = |i: u32| Vec3::from(mesh.positions[i as usize]);
    // Grid cells about twice the average edge.
    let edge: f32 = tris.iter().map(|t| p(t[0]).distance(p(t[1]))).sum::<f32>() / tris.len() as f32;
    let cell = (edge * 2.0).max(1e-9);
    let key = |v: Vec3| (v / cell).floor().as_ivec3();
    let mut grid: HashMap<glam::IVec3, Vec<u32>> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
        let (lo, hi) = (key(a.min(b).min(c)), key(a.max(b).max(c)));
        // A huge triangle would fill many cells; cap the walk.
        if (hi - lo).max_element() > 64 {
            continue;
        }
        for x in lo.x..=hi.x {
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    grid.entry(glam::IVec3::new(x, y, z)).or_default().push(i as u32);
                }
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();
    // Fixed order so the early stop is the same every run.
    let mut cells: Vec<_> = grid.into_iter().collect();
    cells.sort_unstable_by_key(|(k, _)| (k.x, k.y, k.z));
    for (_, list) in cells {
        for (n, &i) in list.iter().enumerate() {
            for &j in &list[n + 1..] {
                let (ti, tj) = (tris[i as usize], tris[j as usize]);
                if ti.iter().any(|v| tj.contains(v)) {
                    continue;
                }
                if !seen.insert((i.min(j), i.max(j))) {
                    continue;
                }
                if cross(ti.map(p), tj.map(p)) {
                    found.push((i.min(j), i.max(j)));
                    if found.len() > most {
                        return found;
                    }
                }
            }
        }
    }
    found
}

/// Whether two triangles cut through each other: an edge of one goes through the
/// other.
fn cross(a: [Vec3; 3], b: [Vec3; 3]) -> bool {
    (0..3).any(|k| through(a[k], a[(k + 1) % 3], b)) || (0..3).any(|k| through(b[k], b[(k + 1) % 3], a))
}

/// Whether the segment p-q passes through the inside of triangle t.
fn through(p: Vec3, q: Vec3, t: [Vec3; 3]) -> bool {
    let d = q - p;
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let h = d.cross(e2);
    let det = e1.dot(h);
    let scale = e1.length() * e2.length() * d.length();
    if det.abs() <= 1e-7 * scale {
        return false;
    }
    let s = p - t[0];
    let u = s.dot(h) / det;
    let qv = s.cross(e1);
    let v = d.dot(qv) / det;
    let w = e2.dot(qv) / det;
    // Strictly inside, so touching along an edge does not count.
    let m = 1e-5;
    u > m && v > m && u + v < 1.0 - m && w > m && w < 1.0 - m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mesh(points: &[[f32; 3]], tris: &[u32]) -> Mesh {
        Mesh { positions: points.to_vec(), indices: tris.to_vec(), ..Default::default() }
    }

    #[test]
    fn crossing_pairs_are_found_and_touching_ones_are_not() {
        // A flat triangle, one poking through it, and one beside it.
        let m = mesh(
            &[[-1.0, 0.0, -1.0], [1.0, 0.0, -1.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0], [0.1, 1.0, 0.0], [-0.1, 1.0, 0.1], [5.0, 0.0, 0.0], [6.0, 0.0, 0.0], [5.0, 1.0, 0.0]],
            &[0, 1, 2, 3, 4, 5, 6, 7, 8],
        );
        assert_eq!(self_crossings(&m, 10), 1);
        // Two triangles sharing an edge are not a crossing.
        let m = mesh(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.5]], &[0, 1, 2, 1, 3, 2]);
        assert_eq!(self_crossings(&m, 10), 0);
    }
}
