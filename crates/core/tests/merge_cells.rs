//! Bigger cells where the surface is flat (`mesh_sdf_merged`): fewer
//! triangles, the same closed surface, the same pieces, no thin part lost.

mod common;

use std::collections::HashMap;

use codeto3d_core::ir::Node;
use codeto3d_core::mesh::{mesh_sdf, mesh_sdf_merged, Field, Mesh};
use codeto3d_core::sdf::{compile_standalone, Sdf};
use common::{random_tree, Rng};
use glam::Vec3;

fn shape(json: &str) -> Sdf {
    let node: Node = serde_json::from_str(json).unwrap();
    compile_standalone(&node, Vec3::splat(0.5)).unwrap()
}

/// Edges used by other than two triangles.
fn open_edges(m: &Mesh) -> usize {
    let mut uses: HashMap<(u32, u32), u32> = HashMap::new();
    for t in m.indices.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            *uses.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    uses.values().filter(|&&u| u != 2).count()
}

/// The farthest any triangle's middle lies off the surface.
fn worst_off(m: &Mesh, f: &Field) -> f32 {
    let pts: Vec<Vec3> = m
        .indices
        .chunks_exact(3)
        .map(|t| t.iter().map(|&i| Vec3::from(m.positions[i as usize])).sum::<Vec3>() / 3.0)
        .collect();
    let mut d = vec![0.0; pts.len()];
    f.eval_par(&pts, &mut d);
    d.iter().fold(0.0f32, |a, x| a.max(x.abs()))
}

#[test]
fn a_big_flat_block_with_one_thin_fin_gets_big_cells_but_keeps_the_fin() {
    // A 1 m slab with a 2.5 mm fin standing on it, at cells of 1 mm (as
    // automatic detail would make them for the fin).
    let s = shape(
        r#"{"op":"union","children":[
            {"op":"transform","translate":[0.003,0.002,0.001],"rotate":[0,7,0],"child":{"op":"box","size":[1,0.2,0.6]}},
            {"op":"transform","translate":[0.1,0.12,0.0],"child":{"op":"box","size":[0.0025,0.06,0.3]}}
        ]}"#,
    );
    let h = 0.001;
    let (fine, field) = mesh_sdf(&s, h);
    let (merged, _) = mesh_sdf_merged(&s, h, 3, 0);
    let (nf, nm) = (fine.triangle_count(), merged.triangle_count());
    assert!(nm * 8 < nf, "{nf} triangles at small cells, {nm} merged: flat sides should merge");
    assert_eq!(open_edges(&merged), 0, "merged mesh is closed");
    assert_eq!(merged.piece_count(h * 2.0), fine.piece_count(h * 2.0));
    assert!(worst_off(&merged, &field) <= worst_off(&fine, &field) + h * 0.1 + 1e-6);
    // The fin is still there, at its own small cells: vertices on both its
    // sides along its whole length.
    let on_fin = |x: f32| merged.positions.iter().filter(|p| (p[0] - x).abs() < h * 0.2 && p[1] > 0.13 && p[1] < 0.14).count();
    assert!(on_fin(0.1 - 0.00125) > 20 && on_fin(0.1 + 0.00125) > 20, "fin sides: {} and {}", on_fin(0.1 - 0.00125), on_fin(0.1 + 0.00125));
}

#[test]
fn a_ball_merges_and_stays_round_and_closed() {
    let s = shape(r#"{"op":"sphere","radius":0.3}"#);
    let h = 0.004;
    let (fine, field) = mesh_sdf(&s, h);
    let (merged, _) = mesh_sdf_merged(&s, h, 2, 0);
    assert!(merged.triangle_count() * 3 < fine.triangle_count(), "{} -> {}", fine.triangle_count(), merged.triangle_count());
    assert_eq!(open_edges(&merged), 0);
    assert!(worst_off(&merged, &field) <= h * 0.1 + 1e-6, "off by {}", worst_off(&merged, &field));
}

#[test]
fn random_shapes_merge_without_holes_or_lost_pieces() {
    let mut r = Rng(0x00c0_ffee);
    let mut done = 0;
    let mut fewer = 0;
    for _ in 0..400 {
        if done == 40 {
            break;
        }
        let s = random_tree(&mut r);
        let h = 0.01;
        let (fine, field) = mesh_sdf(&s, h);
        if fine.triangle_count() < 200 {
            continue;
        }
        done += 1;
        let (merged, _) = mesh_sdf_merged(&s, h, 2, 0);
        assert!(merged.triangle_count() <= fine.triangle_count());
        fewer += (merged.triangle_count() < fine.triangle_count()) as usize;
        // Closed where the small cells' mesh was closed.
        if open_edges(&fine) == 0 {
            assert_eq!(open_edges(&merged), 0, "case {done}: merging opened the surface");
        }
        assert_eq!(merged.piece_count(h * 2.0).0, fine.piece_count(h * 2.0).0, "case {done}: pieces changed");
        let (wf, wm) = (worst_off(&fine, &field), worst_off(&merged, &field));
        assert!(wm <= wf + h * 0.1 + 1e-5, "case {done}: off the surface by {wm} (small cells {wf})");
    }
    assert!(done >= 30, "only {done} shapes");
    assert!(fewer * 2 >= done, "only {fewer} of {done} merged anything");
}
