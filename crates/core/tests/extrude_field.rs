//! The extruded outline's field against a brute-force reference: every edge
//! tried, the inside from a winding count. Outlines of many corners use a grid
//! of cells (round8: a door slab of 40 corners next to a hinge pin gave a hole
//! and a stray sheet, in the field itself).

use codeto3d_core::interval::Interval;
use codeto3d_core::ir::{Node, NodeKind as N};
use codeto3d_core::sdf::compile_standalone;
use codeto3d_core::tape::{Evaluator, IntervalScratch, Tape};
use glam::{Vec2, Vec3};

mod common;
use common::Rng;

fn ring(rx: f32, ry: f32, n: usize) -> Vec<[f32; 2]> {
    (0..n)
        .map(|i| {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            [(rx as f64 * a.cos()) as f32, (ry as f64 * a.sin()) as f32]
        })
        .collect()
}

/// Exact signed distance to a closed outline, every edge tried.
fn poly_dist(pts: &[[f32; 2]], p: Vec2) -> f32 {
    let n = pts.len();
    let mut d2 = f32::INFINITY;
    let mut inside = false;
    for i in 0..n {
        let a = Vec2::from(pts[i]);
        let b = Vec2::from(pts[(i + 1) % n]);
        let e = b - a;
        let w = p - a;
        let t = (w.dot(e) / e.length_squared()).clamp(0.0, 1.0);
        d2 = d2.min((w - e * t).length_squared());
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * e.x {
            inside = !inside;
        }
    }
    if inside { -d2.sqrt() } else { d2.sqrt() }
}

fn extrude_ref(pts: &[[f32; 2]], half_d: f32, round: f32, p: Vec3) -> f32 {
    let w = Vec2::new(poly_dist(pts, Vec2::new(p.x, p.y)) + round, p.z.abs() - half_d + round);
    w.x.max(w.y).min(0.0) + w.max(Vec2::ZERO).length() - round
}

fn extrude(pts: &[[f32; 2]], depth: f32, round: f32) -> Node {
    N::Extrude { points: pts.to_vec(), depth, round }.into()
}

#[test]
fn many_cornered_extrude_matches_brute_force() {
    let mut r = Rng(0xe17_0de5_0001);
    for (n, round) in [(40usize, 0.012f32), (40, 0.0), (64, 0.0), (200, 0.004)] {
        let pts = ring(0.31, 0.54, n);
        let sdf = compile_standalone(&extrude(&pts, 0.05, round), Vec3::ONE).unwrap();
        let tape = Tape::compile(&sdf);
        let mut ev = Evaluator::new(&tape);
        for _ in 0..200_000 {
            let p = Vec3::new(r.range(-0.7, 0.7), r.range(-1.0, 1.0), r.range(-0.1, 0.1));
            let want = extrude_ref(&pts, 0.025, round, p);
            let got = ev.eval(p);
            assert!((want - got).abs() < 1e-4, "{n} corners, round {round}: field {got} vs {want} at {p:?}");
        }
    }
}

/// Interval bounds of the field hold every sampled value (what culling and
/// meshing trust), on boxes of all sizes around the outline.
#[test]
fn many_cornered_extrude_intervals_hold() {
    let mut r = Rng(0xe17_0de5_0002);
    let mut scratch = IntervalScratch::default();
    for (n, round) in [(40usize, 0.012f32), (40, 0.0), (120, 0.004)] {
        let pts = ring(0.31, 0.54, n);
        let sdf = compile_standalone(&extrude(&pts, 0.05, round), Vec3::ONE).unwrap();
        let tape = Tape::compile(&sdf);
        let mut ev = Evaluator::new(&tape);
        for _ in 0..4000 {
            let c = Vec3::new(r.range(-0.7, 0.7), r.range(-1.0, 1.0), r.range(-0.1, 0.1));
            let h = Vec3::new(r.range(0.0, 0.1), r.range(0.0, 0.1), r.range(0.0, 0.05)) * r.f();
            let (lo, hi) = (c - h, c + h);
            let iv = tape.eval_interval([Interval::new(lo.x, hi.x), Interval::new(lo.y, hi.y), Interval::new(lo.z, hi.z)], &mut scratch);
            for _ in 0..16 {
                let p = Vec3::new(r.range(lo.x, hi.x), r.range(lo.y, hi.y), r.range(lo.z, hi.z));
                let want = extrude_ref(&pts, 0.025, round, p);
                assert!(want >= iv.lo - 1e-4 && want <= iv.hi + 1e-4, "{want} outside [{}, {}] at {p:?}", iv.lo, iv.hi);
                assert!((ev.eval(p) - want).abs() < 1e-4);
            }
        }
    }
}

/// The tester's door: a slab of 40 corners and a hinge pin beside it, and a
/// sharp slab in its sharp frame (both along x), each meshed closed.
#[test]
fn door_slab_and_frame_mesh_closed() {
    let x = |n: Node| -> Node { N::Transform { child: Box::new(n), translate: None, rotate: Some([0.0, 90.0, 0.0]), scale: None }.into() };
    let mv = |n: Node, t: [f32; 3]| -> Node { N::Transform { child: Box::new(n), translate: Some(t), rotate: None, scale: None }.into() };
    let pin = mv(N::Cylinder { radius: 0.025, height: 0.12, round: 0.0 }.into(), [-0.33, 0.3, 0.03]);
    let slab_pin: Node = N::Union { children: vec![extrude(&ring(0.31, 0.54, 40), 0.05, 0.012), pin], smooth: 0.0 }.into();
    let frame: Node = N::Subtract { base: Box::new(extrude(&ring(0.36, 0.6, 40), 0.06, 0.0)), cuts: vec![extrude(&ring(0.27, 0.5, 40), 0.2, 0.0)], smooth: 0.0 }.into();
    let slab_frame: Node = N::Union { children: vec![x(extrude(&ring(0.31, 0.54, 40), 0.05, 0.0)), mv(x(frame), [-0.04, 0.0, 0.0])], smooth: 0.0 }.into();
    for (name, node) in [("slab and pin", slab_pin), ("slab in frame", slab_frame)] {
        let sdf = compile_standalone(&node, Vec3::ONE).unwrap();
        let (mesh, _) = codeto3d_core::mesh::mesh_sdf(&sdf, 0.005);
        let mut uses: std::collections::HashMap<(u32, u32), u32> = Default::default();
        for t in mesh.indices.chunks_exact(3) {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                *uses.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            }
        }
        let open = uses.values().filter(|&&u| u != 2).count();
        assert_eq!(open, 0, "{name}: {open} open edges");
    }
}
