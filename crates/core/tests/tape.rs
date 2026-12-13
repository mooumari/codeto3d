//! Property tests for the evaluator, on thousands of random shape trees.
//!
//! 1. The tape computes the same distances and colors as the reference tree evaluator.
//! 2. Interval evaluation is sound: every point value inside a box lies in its interval.
//! 3. A tape specialized to a box gives the same results as the full tape inside that box.

use codeto3d_core::interval::Interval;
use codeto3d_core::ir::{Node, NodeKind as N};
use codeto3d_core::sdf::{compile_standalone, Sdf};
use codeto3d_core::tape::{Evaluator, IntervalScratch, Tape};
use glam::Vec3;

mod common;
use common::{random_tree, reused_tree, test_bounds, Rng};

/// Every third tree reuses its pieces (shared work in the tape). Their copies in
/// other colors tie exactly with the original, so which color wins there is down
/// to rounding: color checks skip them.
fn tree(r: &mut Rng, i: usize) -> Sdf {
    if i % 3 == 0 {
        reused_tree(r)
    } else {
        random_tree(r)
    }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 * (1.0 + a.abs().max(b.abs()))
}

fn region(r: &mut Rng, sdf: &Sdf) -> ([Interval; 3], Vec3, Vec3) {
    let b = test_bounds(sdf).expand(0.3);
    let c = Vec3::new(r.range(b.min.x, b.max.x), r.range(b.min.y, b.max.y), r.range(b.min.z, b.max.z));
    let size = b.size().max_element();
    let half = Vec3::new(r.range(0.001, 0.5), r.range(0.001, 0.5), r.range(0.001, 0.5)) * size * r.f().powi(2);
    let (lo, hi) = (c - half, c + half);
    ([Interval::new(lo.x, hi.x), Interval::new(lo.y, hi.y), Interval::new(lo.z, hi.z)], lo, hi)
}

fn point_in(r: &mut Rng, lo: Vec3, hi: Vec3) -> Vec3 {
    Vec3::new(r.range(lo.x, hi.x), r.range(lo.y, hi.y), r.range(lo.z, hi.z))
}

const TREES: usize = 1500;

#[test]
fn tape_matches_reference_evaluator() {
    let mut r = Rng(0x1234_5678_9abc_def1);
    let (mut checked, mut color_mismatch) = (0usize, 0usize);
    for i in 0..TREES {
        let sdf = tree(&mut r, i);
        let tape = Tape::compile(&sdf);
        let mut ev = Evaluator::new(&tape);
        let b = test_bounds(&sdf).expand(0.5);
        let pts: Vec<Vec3> = (0..100).map(|_| point_in(&mut r, b.min, b.max)).collect();
        let mut batch = vec![0.0; pts.len()];
        ev.eval_many(&pts, &mut batch);
        for (p, d_batch) in pts.iter().zip(&batch) {
            let want = sdf.sample(*p);
            let got = ev.sample(*p);
            assert!(close(want.d, got.d), "sample distance {} vs {} at {p:?}\n{sdf:#?}", want.d, got.d);
            assert!(close(want.d, *d_batch), "batch distance {} vs {} at {p:?}\n{sdf:#?}", want.d, d_batch);
            if i % 3 != 0 && (want.c - got.c).abs().max_element() > 1e-3 {
                color_mismatch += 1;
            }
            checked += 1;
        }
    }
    // Colors may differ only where two parts tie to the last bit (rounding decides the winner).
    assert!(color_mismatch * 10_000 <= checked, "{color_mismatch} color mismatches out of {checked}");
}

#[test]
fn intervals_are_sound() {
    let mut r = Rng(0x0dd_ba11_cafe_f00d);
    let mut scratch = IntervalScratch::default();
    let mut proven_empty = 0;
    for i in 0..TREES {
        let sdf = tree(&mut r, i);
        let tape = Tape::compile(&sdf);
        let mut ev = Evaluator::new(&tape);
        for _ in 0..8 {
            let (reg, lo, hi) = region(&mut r, &sdf);
            let iv = tape.eval_interval(reg, &mut scratch);
            if iv.lo > 0.0 || iv.hi < 0.0 {
                proven_empty += 1;
            }
            // Include the corners: the extremes often sit there.
            let mut pts: Vec<Vec3> = (0..8)
                .map(|i| Vec3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z }))
                .collect();
            pts.extend((0..56).map(|_| point_in(&mut r, lo, hi)));
            for p in pts {
                let d = ev.eval(p);
                let tol = 1e-4 * (1.0 + d.abs());
                assert!(
                    d >= iv.lo - tol && d <= iv.hi + tol,
                    "value {d} at {p:?} outside interval [{}, {}] for box {lo:?}..{hi:?}\n{sdf:#?}",
                    iv.lo,
                    iv.hi
                );
            }
        }
    }
    // Make sure the test exercises culling, not only trivially wide intervals.
    assert!(proven_empty > TREES, "only {proven_empty} boxes proven empty");
}

#[test]
fn specialized_tapes_match_inside_their_region() {
    let mut r = Rng(0x5eed_1e55_b0a7_0001);
    let mut scratch = IntervalScratch::default();
    let (mut specialized, mut checked, mut color_mismatch) = (0usize, 0usize, 0usize);
    for i in 0..TREES {
        let sdf = tree(&mut r, i);
        let tape = Tape::compile(&sdf);
        let mut full = Evaluator::new(&tape);
        for _ in 0..8 {
            let (reg, lo, hi) = region(&mut r, &sdf);
            tape.eval_interval(reg, &mut scratch);
            let Some(spec) = tape.specialize(&scratch.choices) else { continue };
            assert!(spec.len() < tape.len());
            specialized += 1;
            let mut ev = Evaluator::new(&spec);
            for _ in 0..32 {
                let p = point_in(&mut r, lo, hi);
                let (a, b) = (full.sample(p), ev.sample(p));
                assert!(close(a.d, b.d), "specialized {} vs full {} at {p:?}\n{sdf:#?}", b.d, a.d);
                assert!(close(full.eval(p), ev.eval(p)));
                if i % 3 != 0 && (a.c - b.c).abs().max_element() > 1e-3 {
                    color_mismatch += 1;
                }
                checked += 1;
            }
        }
    }
    assert!(specialized > TREES, "only {specialized} regions specialized");
    assert!(color_mismatch * 10_000 <= checked, "{color_mismatch} color mismatches out of {checked}");
}

#[test]
fn specialization_prunes_far_parts() {
    // 100 spheres in a row; a small box around one of them should keep only that one.
    let children: Vec<Node> = (0..100)
        .map(|i| N::Transform {
            child: Box::new(N::Sphere { radius: 0.4 }.into()),
            translate: Some([i as f32, 0.0, 0.0]),
            rotate: None,
            scale: None,
        }
        .into())
        .collect();
    let sdf = compile_standalone(&N::Union { children, smooth: 0.1 }.into(), Vec3::ONE).unwrap();
    let tape = Tape::compile(&sdf);
    let mut scratch = IntervalScratch::default();
    tape.eval_interval([Interval::new(49.9, 50.1), Interval::new(-0.1, 0.1), Interval::new(-0.1, 0.1)], &mut scratch);
    let spec = tape.specialize(&scratch.choices).unwrap();
    assert_eq!(tape.prim_count(), 100);
    assert_eq!(spec.prim_count(), 1, "kept {} spheres", spec.prim_count());
}

/// A long union of separate parts keeps only the nearby ones in a small box,
/// even when the near part comes late in the chain (far parts before it lose
/// to no single neighbor, only to the whole union).
#[test]
fn far_parts_of_a_long_union_are_dropped() {
    for shape in [serde_json::json!({ "op": "sphere", "radius": 0.04 }), serde_json::json!({ "op": "ellipsoid", "radii": [0.04, 0.036, 0.04] })] {
        let parts: Vec<serde_json::Value> = (0..40)
            .map(|i| serde_json::json!({ "op": "transform", "translate": [(i % 8) as f32 * 0.09, (i / 8) as f32 * 0.09, 0.0], "child": shape }))
            .collect();
        let node: Node = serde_json::from_value(serde_json::json!({ "op": "union", "children": parts })).unwrap();
        let sdf = compile_standalone(&node, Vec3::ONE).unwrap();
        let tape = Tape::compile(&sdf);
        let mut s = IntervalScratch::default();
        // A 4 cm box on part 34's side (at 0.18, 0.36).
        let b = [Interval::new(0.15, 0.19), Interval::new(0.31, 0.35), Interval::new(-0.01, 0.03)];
        tape.eval_interval(b, &mut s);
        let kept = tape.specialize(&s.choices).map_or(40, |t| t.prim_count());
        assert!(kept <= 4, "{shape:?}: {kept} of 40 parts kept");
    }
}

#[test]
fn a_shape_used_again_is_worked_out_once() {
    use codeto3d_core::sdf::{compile_standalone, Sdf as S};
    let body = Node {
        name: None,
        kind: N::Union {
            children: (0..6)
                .map(|i| Node { name: None, kind: N::Transform { child: Box::new(Node { name: None, kind: N::Sphere { radius: 0.3 } }), translate: Some([i as f32 * 0.2, 0.0, 0.0]), rotate: None, scale: None } })
                .collect(),
            smooth: 0.1,
        },
    };
    let colored = |c: &str| Node { name: None, kind: N::Color { child: Box::new(body.clone()), color: c.into() } };
    // The body, then two panels: the same body grown a little, in other colors.
    let node = Node {
        name: None,
        kind: N::Union {
            children: vec![
                colored("#ffffff"),
                Node { name: None, kind: N::Round { child: Box::new(colored("#ff0000")), radius: 0.01 } },
                Node { name: None, kind: N::Round { child: Box::new(colored("#0000ff")), radius: 0.01 } },
            ],
            smooth: 0.0,
        },
    };
    let sdf: S = compile_standalone(&node, Vec3::splat(0.5)).unwrap();
    let tape = Tape::compile(&sdf);
    assert_eq!(tape.prim_count(), 6, "the six spheres are worked out once");
    let mut ev = Evaluator::new(&tape);
    let mut r = Rng(7);
    for _ in 0..500 {
        let p = Vec3::new(r.range(-0.5, 1.5), r.range(-0.5, 0.5), r.range(-0.5, 0.5));
        let (want, got) = (sdf.sample(p), ev.sample(p));
        assert!(close(want.d, got.d), "{} vs {} at {p:?}", want.d, got.d);
        assert!((want.c - got.c).abs().max_element() < 1e-6, "{:?} vs {:?} at {p:?}", want.c, got.c);
    }
}
