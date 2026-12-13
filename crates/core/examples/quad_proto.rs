//! Research prototype (not part of the library): how far plain triangle pairing
//! gets towards a quad mesh on what the pipeline exports.
//!
//! Joins neighbouring triangles into four-sided faces, best pairs first (corners
//! closest to square, flattest), and reports how much of the surface became
//! quads and how square they are. Then splits every face once (a quad into four,
//! a triangle into three) to get a mesh of quads only, the usual trick, and
//! reports how far its corners are from square.
//!
//! cargo run --release -p codeto3d-core --example quad_proto -- scene.json

use codeto3d_core as core;
use glam::Vec3;
use std::collections::HashMap;

const DEFAULT: &str = r##"{"version":2,"objects":[
 {"name":"mug","shape":{"op":"union","children":[
   {"op":"subtract","base":{"op":"cylinder","radius":0.05,"height":0.1,"round":0.005},
    "cuts":[{"op":"transform","translate":[0,0.008,0],"child":{"op":"cylinder","radius":0.044,"height":0.1}}]},
   {"op":"transform","translate":[0.055,0,0],"rotate":[90,0,0],"child":{"op":"torus","majorRadius":0.025,"minorRadius":0.006}}]}},
 {"name":"crate","shape":{"op":"box","size":[0.4,0.3,0.3],"round":0.02}},
 {"name":"blob","shape":{"op":"union","smooth":0.05,"children":[{"op":"sphere","radius":0.12},
   {"op":"transform","translate":[0.12,0.05,0],"child":{"op":"sphere","radius":0.08}}]}}]}"##;

fn corner_error(q: &[Vec3]) -> f32 {
    // Largest distance of a corner angle from 90 degrees, in degrees.
    (0..q.len())
        .map(|i| {
            let (a, b, c) = (q[(i + q.len() - 1) % q.len()], q[i], q[(i + 1) % q.len()]);
            let ang = (a - b).normalize_or_zero().dot((c - b).normalize_or_zero()).clamp(-1.0, 1.0).acos().to_degrees();
            (ang - 90.0).abs()
        })
        .fold(0.0, f32::max)
}

fn main() {
    let json = std::env::args().nth(1).map(|p| std::fs::read_to_string(p).unwrap()).unwrap_or_else(|| DEFAULT.to_string());
    let scene = core::parse_scene(&json).unwrap();
    let mats = core::Materials::from_scene(&scene).unwrap();
    // Every object with a surface, children too (a group has none of its own).
    fn all(o: core::BuiltObject, out: &mut Vec<core::BuiltObject>) {
        let mut o = o;
        let kids = std::mem::take(&mut o.children);
        if !o.mesh.indices.is_empty() {
            out.push(o);
        }
        for c in kids {
            all(c, out);
        }
    }
    let mut objs = Vec::new();
    for o in core::build_objects(&scene, &mats).unwrap() {
        all(o, &mut objs);
    }
    for obj in objs {
        // The mesher's own output, before simplifying: every two triangles in a row
        // are one grid quad.
        {
            let (raw, _) = core::mesh::mesh_sdf(&obj.shape, obj.voxel_size);
            let rp: Vec<Vec3> = raw.positions.iter().map(|&p| p.into()).collect();
            let mut errs: Vec<f32> = raw
                .indices
                .chunks_exact(6)
                .map(|t| {
                    let mut q: Vec<u32> = Vec::new();
                    // The quad's corners in order: first triangle, plus the second's new corner.
                    let extra = *t[3..].iter().find(|v| !t[..3].contains(v)).unwrap();
                    let shared: Vec<u32> = t[..3].iter().copied().filter(|v| t[3..].contains(v)).collect();
                    let lone = *t[..3].iter().find(|v| !shared.contains(v)).unwrap();
                    q.extend([lone, shared[0], extra, shared[1]]);
                    corner_error(&q.iter().map(|&v| rp[v as usize]).collect::<Vec<_>>())
                })
                .collect();
            errs.sort_by(f32::total_cmp);
            let pct = |p: f32| errs[((errs.len() - 1) as f32 * p) as usize];
            println!(
                "{}: the grid's own {} quads: corners {:.0} deg (half), {:.0} deg (9 in 10) from square",
                obj.name,
                errs.len(),
                pct(0.5),
                pct(0.9)
            );
        }
        let m = &obj.mesh;
        let pos: Vec<Vec3> = m.positions.iter().map(|&p| p.into()).collect();
        let tris: Vec<[u32; 3]> = m.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
        let area = |t: &[u32; 3]| (pos[t[1] as usize] - pos[t[0] as usize]).cross(pos[t[2] as usize] - pos[t[0] as usize]).length() * 0.5;
        let total: f32 = tris.iter().map(area).sum();
        // Each edge's two triangles.
        let mut edges: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        for (f, t) in tris.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                edges.entry((a.min(b), a.max(b))).or_default().push(f);
            }
        }
        // Candidate pairs, scored.
        let mut cands: Vec<(f32, usize, usize, [u32; 4])> = Vec::new();
        for (&(a, b), fs) in &edges {
            if fs.len() != 2 || m.face_materials.get(fs[0]) != m.face_materials.get(fs[1]) {
                continue;
            }
            let other = |t: &[u32; 3]| *t.iter().find(|&&v| v != a && v != b).unwrap();
            let (c, d) = (other(&tris[fs[0]]), other(&tris[fs[1]]));
            let quad = [a, c, b, d];
            let q: Vec<Vec3> = quad.iter().map(|&v| pos[v as usize]).collect();
            let n0 = (q[1] - q[0]).cross(q[2] - q[0]).normalize_or_zero();
            let n1 = (q[2] - q[0]).cross(q[3] - q[0]).normalize_or_zero();
            let bend = n0.dot(n1).clamp(-1.0, 1.0).acos().to_degrees();
            let err = corner_error(&q);
            if err < 45.0 && bend < 30.0 {
                cands.push((err + bend, fs[0], fs[1], quad));
            }
        }
        cands.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut used = vec![false; tris.len()];
        let mut quads = Vec::new();
        for (_, f0, f1, q) in cands {
            if !used[f0] && !used[f1] {
                used[f0] = true;
                used[f1] = true;
                quads.push((q, area(&tris[f0]) + area(&tris[f1])));
            }
        }
        let quad_area: f32 = quads.iter().map(|q| q.1).sum();
        let errs: Vec<f32> = quads.iter().map(|(q, _)| corner_error(&q.iter().map(|&v| pos[v as usize]).collect::<Vec<_>>())).collect();
        let mean = errs.iter().sum::<f32>() / errs.len().max(1) as f32;
        let left = used.iter().filter(|u| !**u).count();
        // Split once: quads into 4, triangles into 3 (each corner, edge middles, center).
        let mut all_err = Vec::new();
        let mut split = |face: &[Vec3]| {
            let c = face.iter().copied().sum::<Vec3>() / face.len() as f32;
            for i in 0..face.len() {
                let prev = (face[(i + face.len() - 1) % face.len()] + face[i]) * 0.5;
                let next = (face[i] + face[(i + 1) % face.len()]) * 0.5;
                all_err.push(corner_error(&[face[i], next, c, prev]));
            }
        };
        for (q, _) in &quads {
            split(&q.iter().map(|&v| pos[v as usize]).collect::<Vec<_>>());
        }
        for (f, t) in tris.iter().enumerate() {
            if !used[f] {
                split(&t.iter().map(|&v| pos[v as usize]).collect::<Vec<_>>());
            }
        }
        all_err.sort_by(f32::total_cmp);
        let pct = |p: f32| all_err[((all_err.len() - 1) as f32 * p) as usize];
        println!(
            "{}: {} triangles -> {} quads + {} triangles ({:.0}% of the area in quads, corners {:.0} deg from square on average); split to {} quads only: corners {:.0} deg (half), {:.0} deg (9 in 10) from square",
            obj.name,
            tris.len(),
            quads.len(),
            left,
            quad_area / total * 100.0,
            mean,
            all_err.len(),
            pct(0.5),
            pct(0.9)
        );
    }
}
