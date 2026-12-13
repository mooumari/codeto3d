//! Soft push and pull (`warp`): a warped sphere's surface lands where the
//! brushes send it, the inverse undoes the forward map, the tape matches the
//! reference evaluator, boxes hold every value, the field never changes
//! faster than its Lipschitz bound says, meshes come out closed and the same
//! every time, and brushes that fold space over are warned about.

mod common;

use codeto3d_core as core;
use common::{random_node, Rng};
use core::ir::Node;
use core::sdf::{compile_standalone, Sdf};
use core::tape::{Evaluator, Tape};
use glam::Vec3;
use serde_json::{json, Value};

fn sdf(v: &Value) -> Sdf {
    let node: Node = serde_json::from_value(v.clone()).unwrap();
    compile_standalone(&node, Vec3::splat(0.5)).unwrap()
}

fn warp_of(s: &Sdf) -> std::sync::Arc<core::warp::Warp> {
    match s {
        Sdf::Warp { warp, .. } => warp.clone(),
        other => panic!("not a warp: {other:?}"),
    }
}

fn sphere(r: f32) -> Value {
    json!({ "op": "sphere", "radius": r })
}

fn warped(child: Value, brushes: Value) -> Value {
    json!({ "op": "warp", "child": child, "brushes": brushes })
}

/// Points spread evenly over a sphere of radius `r` around `c`.
fn on_sphere(c: Vec3, r: f32, n: usize) -> Vec<Vec3> {
    let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
    (0..n)
        .map(|i| {
            let y = 1.0 - 2.0 * (i as f32 + 0.5) / n as f32;
            let rr = (1.0 - y * y).sqrt();
            let a = golden * i as f32;
            c + Vec3::new(rr * a.cos(), y, rr * a.sin()) * r
        })
        .collect()
}

/// A few brushes of every kind, egg-shaped and turned, none folding.
fn mixed_brushes() -> Value {
    json!([
        { "kind": "move", "at": [0.5, 0.0, 0.0], "radius": 0.3, "by": [0.1, 0.03, 0.0] },
        { "kind": "scale", "at": [0.0, 0.0, 0.5], "radius": [0.3, 0.2, 0.25], "turn": [0, 0, 30], "by": [0.6, 0.8, 0.7] },
        { "kind": "swell", "at": [0.0, 0.5, 0.0], "radius": [0.25, 0.15, 0.2], "by": 0.03 },
        { "kind": "scale", "at": [0.0, -0.2, 0.0], "radius": 0.6, "by": [1.25, 1.0, 1.1] },
        { "kind": "move", "at": [-0.3, 0.3, 0.3], "radius": [0.3, 0.25, 0.35], "turn": [20, 40, 0], "by": [-0.05, 0.04, 0.06] }
    ])
}

#[test]
fn a_warped_spheres_surface_lands_where_the_brushes_send_it() {
    // A move: the sphere's point at +X goes 10 cm further out.
    let s = sdf(&warped(sphere(0.5), json!([{ "kind": "move", "at": [0.5, 0, 0], "radius": 0.3, "by": [0.1, 0, 0] }])));
    assert!(s.dist(Vec3::new(0.6, 0.0, 0.0)).abs() < 1e-5, "{}", s.dist(Vec3::new(0.6, 0.0, 0.0)));
    assert!(s.dist(Vec3::new(0.55, 0.0, 0.0)) < -0.04, "inside the bulge");
    // Far from the brush nothing changes: the exact sphere.
    for p in [Vec3::new(-0.5, 0.0, 0.0), Vec3::new(0.0, 0.7, 0.1), Vec3::new(0.0, 0.0, -0.9)] {
        assert!((s.dist(p) - (p.length() - 0.5)).abs() < 1e-6, "untouched at {p}");
    }
    // A swell: the top rises by the amount times the weight where it ends up
    // (about the amount: 97% here, 3 cm out on a 20 cm brush).
    for a in [0.03f32, -0.02] {
        let s = sdf(&warped(sphere(0.5), json!([{ "kind": "swell", "at": [0, 0.5, 0], "radius": 0.2, "by": a }])));
        let w = |h: f32| {
            let t = h.abs() / 0.2;
            1.0 - t * t * t * (10.0 + t * (6.0 * t - 15.0))
        };
        let mut h = a;
        for _ in 0..20 {
            h = a * w(h);
        }
        assert!(h.abs() > a.abs() * 0.95, "{h}");
        let top = Vec3::new(0.0, 0.5 + h, 0.0);
        assert!(s.dist(top).abs() < 1e-5, "swell {a}: the top at {top}: {}", s.dist(top));
    }
    // A scale: the middle of a scale brush on the surface stays, the rest
    // moves toward it (here: a nose made smaller).
    let s = sdf(&warped(sphere(0.5), json!([{ "kind": "scale", "at": [0, 0, 0.6], "radius": 0.3, "by": 0.5 }])));
    // The tip, 10 cm from the middle, comes 60% of the way (factor 1 - 0.5 w, w = 0.79 there).
    let tip = warp_of(&s).forward(Vec3::new(0.0, 0.0, 0.5));
    assert!((tip.z - (0.6 - 0.1 * (1.0 - 0.5 * 0.7901))).abs() < 1e-3 && tip.x == 0.0 && tip.y == 0.0, "{tip}");
    assert!(s.dist(tip).abs() < 1e-5, "{}", s.dist(tip));
    assert!(s.dist(Vec3::new(0.0, 0.0, 0.5)) < -0.02);
    // Every point of the sphere goes where the forward map says, for mixed brushes.
    let s = sdf(&warped(sphere(0.5), mixed_brushes()));
    let w = warp_of(&s);
    let mut moved = 0;
    for q in on_sphere(Vec3::ZERO, 0.5, 2000) {
        let p = w.forward(q);
        if (p - q).length() > 1e-3 {
            moved += 1;
        }
        // Swells push the surface along its normal: there the field reads the swell.
        let d = s.dist(p) + w.swell(p);
        assert!(d.abs() < 2e-5, "surface point {q} -> {p}: field {d}");
    }
    assert!(moved > 300, "the brushes moved {moved} of 2000 points");
}

#[test]
fn the_inverse_undoes_the_forward_map() {
    let w = warp_of(&sdf(&warped(sphere(0.5), mixed_brushes())));
    let mut r = Rng(0x3a77_0000_0000_0001);
    let mut worst: f32 = 0.0;
    for _ in 0..20000 {
        let q = Vec3::from(r.v3(-1.0, 1.0));
        let p = w.forward(q);
        worst = worst.max((w.back(p) - q).length());
        let p2 = Vec3::from(r.v3(-1.0, 1.0));
        worst = worst.max((w.forward(w.back(p2)) - p2).length());
    }
    assert!(worst < 2e-6, "forward and back differ by {worst}");
    // The stretch of space matches a finite difference of the forward map.
    for _ in 0..200 {
        let q = Vec3::from(r.v3(-0.8, 0.8));
        let j = w.jacobian(q);
        let e = 1e-3;
        for (k, axis) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().enumerate() {
            let fd = (w.forward(q + axis * e) - w.forward(q - axis * e)) / (2.0 * e);
            assert!((fd - j.col(k)).length() < 2e-3, "column {k} at {q}: {fd} vs {}", j.col(k));
        }
    }
}

/// Random shape trees (as the property tests use) under random gentle brushes.
fn random_warped(r: &mut Rng) -> Value {
    let child = serde_json::to_value(random_node(r, 2)).unwrap();
    let n = 1 + r.pick(4);
    let brushes: Vec<Value> = (0..n)
        .map(|_| {
            let at = r.v3(-0.6, 0.6);
            let radius = if r.chance(0.5) { json!(r.range(0.2, 0.8)) } else { json!(r.v3(0.2, 0.8)) };
            let small = |r: &mut Rng| -> f32 { r.range(0.0, 0.12) };
            let mut b = match r.pick(3) {
                0 => {
                    let m = small(r);
                    let d = Vec3::from(r.v3(-1.0, 1.0)).normalize_or(Vec3::X) * m;
                    json!({ "kind": "move", "at": at, "radius": radius, "by": d.to_array() })
                }
                1 => json!({ "kind": "scale", "at": at, "radius": radius, "by": if r.chance(0.5) { json!(r.range(0.6, 1.6)) } else { json!(r.v3(0.6, 1.6)) } }),
                _ => json!({ "kind": "swell", "at": at, "radius": radius, "by": r.range(-0.08, 0.08) }),
            };
            if r.chance(0.4) {
                b["turn"] = json!(r.v3(-90.0, 90.0));
            }
            b
        })
        .collect();
    warped(child, json!(brushes))
}

#[test]
fn tape_intervals_and_lipschitz_hold_on_random_trees() {
    use core::interval::Interval;
    let mut r = Rng(0x3a77_0000_0000_0002);
    let mut scratch = core::tape::IntervalScratch::default();
    let mut culled = 0;
    let cases = 160;
    for case in 0..cases {
        let v = random_warped(&mut r);
        let s = sdf(&v);
        let tape = Tape::compile(&s);
        let mut ev = Evaluator::new(&tape);
        let lip = core::bounds::lipschitz(&s);
        let b = core::bounds::bounds(&s);
        if b.is_empty() || !b.min.is_finite() || !b.max.is_finite() {
            continue;
        }
        let b = b.expand(0.2);
        let rnd = |r: &mut Rng| Vec3::new(r.range(b.min.x, b.max.x), r.range(b.min.y, b.max.y), r.range(b.min.z, b.max.z));
        // The tape matches the reference tree.
        for _ in 0..300 {
            let p = rnd(&mut r);
            let (want, got) = (s.sample(p).d, ev.eval(p));
            assert!((want - got).abs() <= 1e-5 * (1.0 + want.abs()), "case {case}: {want} vs {got} at {p}: {v}");
        }
        // Never faster than the bound says (repeats cut their copies at the
        // cell edges, so their own fields jump: left out).
        let cut = v.to_string().contains("epeat");
        for _ in 0..if cut { 0 } else { 300 } {
            let p = rnd(&mut r);
            let q = p + Vec3::from(r.v3(-1.0, 1.0)) * 0.05 * r.f().powi(2);
            let (a, c) = (ev.eval(p), ev.eval(q));
            let gap = (p - q).length();
            assert!((a - c).abs() <= lip * gap * 1.001 + 2e-5, "case {case}: |{a} - {c}| over {gap} beats lipschitz {lip}: {v}");
        }
        // Boxes hold every value inside them.
        for _ in 0..60 {
            let c = rnd(&mut r);
            let half = Vec3::new(r.f(), r.f(), r.f()) * b.size().max_element() * 0.25 * r.f().powi(2) + Vec3::splat(1e-4);
            let (lo, hi) = (c - half, c + half);
            let iv = tape.eval_interval([Interval::new(lo.x, hi.x), Interval::new(lo.y, hi.y), Interval::new(lo.z, hi.z)], &mut scratch);
            if iv.lo > 0.0 || iv.hi < 0.0 {
                culled += 1;
            }
            for _ in 0..32 {
                let p = Vec3::new(r.range(lo.x, hi.x), r.range(lo.y, hi.y), r.range(lo.z, hi.z));
                let d = ev.eval(p);
                let tol = 1e-4 * (1.0 + d.abs());
                assert!(d >= iv.lo - tol && d <= iv.hi + tol, "case {case}: {d} at {p} outside [{}, {}]: {v}", iv.lo, iv.hi);
            }
        }
        // The bounds hold the whole solid.
        let tight = core::bounds::bounds(&s);
        for _ in 0..400 {
            let p = rnd(&mut r);
            if ev.eval(p) < -1e-4 {
                let inside = p.cmpge(tight.min - Vec3::splat(1e-3)).all() && p.cmple(tight.max + Vec3::splat(1e-3)).all();
                assert!(inside, "case {case}: solid point {p} outside the bounds {tight:?}: {v}");
            }
        }
    }
    assert!(culled > cases * 10, "only {culled} boxes proven empty");
}

fn edge_stats(indices: &[u32]) -> (usize, usize) {
    let mut edges = std::collections::HashMap::new();
    for t in indices.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_insert(0u32) += 1;
        }
    }
    (edges.values().filter(|&&c| c == 1).count(), edges.values().filter(|&&c| c > 2).count())
}

fn scene(shape: Value, settings: Value) -> core::Scene {
    core::parse_scene(&json!({ "version": 2, "settings": settings, "objects": [{ "name": "x", "shape": shape }] }).to_string()).unwrap()
}

#[test]
fn warped_shapes_mesh_closed_on_the_surface_and_the_same_every_time() {
    let shapes = [
        warped(sphere(0.5), mixed_brushes()),
        // A warp over a blend of a sphere and a box, cut.
        warped(
            json!({ "op": "subtract", "smooth": 0.03, "base": { "op": "union", "smooth": 0.1, "children": [sphere(0.4),
                { "op": "box", "size": [0.5, 0.3, 0.9], "round": 0.05 }] },
                "cuts": [{ "op": "transform", "translate": [0, 0.35, 0], "child": sphere(0.15) }] }),
            json!([{ "kind": "move", "at": [0, 0, 0.45], "radius": [0.3, 0.3, 0.4], "by": [0, 0.12, 0.05] },
                   { "kind": "swell", "at": [0, 0.3, 0], "radius": 0.25, "by": -0.04 }]),
        ),
    ];
    for v in shapes {
        let s = sdf(&v);
        for tol in [Some(0.0), None] {
            let mut settings = json!({ "resolution": 64 });
            if let Some(t) = tol {
                settings["tolerance"] = json!(t);
            }
            let sc = scene(v.clone(), settings);
            let mats = core::Materials::from_scene(&sc).unwrap();
            let o = core::build_objects(&sc, &mats).unwrap().remove(0);
            let m = &o.mesh;
            assert!(m.triangle_count() > 100);
            let (open, nm) = edge_stats(&m.indices);
            assert_eq!((open, nm), (0, 0), "open and non-manifold edges: {v}");
            assert_eq!(o.crumbs.len(), 0, "no loose crumbs");
            // Every vertex lies on the warped surface (within the tolerance and a little).
            let worst = m.positions.iter().map(|p| s.dist(Vec3::from(*p)).abs()).fold(0.0, f32::max);
            assert!(worst < o.voxel_size * 0.5, "vertices off the surface by {worst} (voxel {}): {v}", o.voxel_size);
        }
        let sc = scene(v.clone(), json!({ "resolution": 48 }));
        let (a, b) = (core::build_glb(&sc).unwrap(), core::build_glb(&sc).unwrap());
        assert_eq!(a, b, "the same bytes every time");
    }
}

#[test]
fn a_brush_that_folds_space_is_warned_about() {
    let warnings = |brushes: Value| -> Vec<String> {
        let r: Value = serde_json::from_str(&core::inspect_json(&scene(warped(sphere(0.5), brushes), json!({ "resolution": 32 }))).unwrap()).unwrap();
        let mut all = Vec::new();
        fn find(v: &Value, out: &mut Vec<String>) {
            match v {
                Value::Object(m) => {
                    for (k, x) in m {
                        if k == "warnings" {
                            if let Value::Array(a) = x {
                                out.extend(a.iter().filter_map(|w| w.as_str().map(str::to_string)));
                            }
                        }
                        find(x, out);
                    }
                }
                Value::Array(a) => a.iter().for_each(|x| find(x, out)),
                _ => {}
            }
        }
        find(&r, &mut all);
        all.into_iter().filter(|w| w.contains("folds space")).collect()
    };
    assert!(warnings(mixed_brushes()).is_empty(), "{:?}", warnings(mixed_brushes()));
    let w = warnings(json!([{ "kind": "move", "at": [0.5, 0, 0], "radius": 0.1, "by": [0.15, 0, 0] }]));
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].contains("warp brush 0 (move)") && w[0].contains("radius"), "{}", w[0]);
    // Along a long radius a bigger move is fine; across a short one it folds.
    assert!(warnings(json!([{ "kind": "move", "at": [0.5, 0, 0], "radius": [0.4, 0.05, 0.05], "by": [0.15, 0, 0] }])).is_empty());
    assert_eq!(warnings(json!([{ "kind": "move", "at": [0.5, 0, 0], "radius": [0.05, 0.4, 0.4], "by": [0.15, 0, 0] }])).len(), 1);
    assert_eq!(warnings(json!([{ "kind": "scale", "at": [0.5, 0, 0], "radius": 0.2, "by": 2.5 }])).len(), 1);
    assert_eq!(warnings(json!([{ "kind": "swell", "at": [0.5, 0, 0], "radius": 0.02, "by": 0.05 }])).len(), 1);
    // inspect lists the brushes, the stretch and the fold.
    let r: Value = serde_json::from_str(&core::inspect_json(&scene(warped(sphere(0.5), mixed_brushes()), json!({ "resolution": 32 }))).unwrap()).unwrap();
    let w = &r["warps"][0];
    assert_eq!(w["object"], "x");
    assert_eq!(w["brushes"].as_array().unwrap().len(), 5);
    assert_eq!(w["brushes"][2]["kind"], "swell");
    assert_eq!(w["folds"], false);
    assert!(w["stretch"].as_f64().unwrap() > 1.0);
}

#[test]
fn bad_brushes_are_errors() {
    let err = |brushes: Value| -> String {
        let node: Node = match serde_json::from_value(warped(sphere(0.5), brushes)) {
            Ok(n) => n,
            Err(e) => return e.to_string(),
        };
        match compile_standalone(&node, Vec3::ONE) {
            Ok(_) => panic!("expected an error"),
            Err(e) => e.0,
        }
    };
    assert!(err(json!([{ "kind": "move", "at": [0, 0, 0], "radius": 0.1, "by": 0.1 }])).contains("by must be a move"));
    assert!(err(json!([{ "kind": "move", "at": [0, 0, 0], "radius": 0.0, "by": [0, 0, 0.1] }])).contains("radius"));
    assert!(err(json!([{ "kind": "scale", "at": [0, 0, 0], "radius": 0.1, "by": -1 }])).contains("scale factor"));
    assert!(err(json!([{ "kind": "swell", "at": [0, 0, 0], "radius": 0.1, "by": [0, 0, 1] }])).contains("one number"));
    assert!(!err(json!([{ "kind": "pinch", "at": [0, 0, 0], "radius": 0.1, "by": 1 }])).is_empty());
    // No brushes: the shape as it is.
    let s = sdf(&warped(sphere(0.5), json!([])));
    assert!(matches!(s, Sdf::Prim { .. }));
}

#[test]
fn a_warp_changes_what_is_kept() {
    // The brushes are part of the object's shape, so the scene's text (what
    // the kept results are keyed by) changes with them, and so does the shape.
    let a = sdf(&warped(sphere(0.5), json!([{ "kind": "swell", "at": [0, 0.5, 0], "radius": 0.2, "by": 0.03 }])));
    let b = sdf(&warped(sphere(0.5), json!([{ "kind": "swell", "at": [0, 0.5, 0], "radius": 0.2, "by": 0.031 }])));
    assert_ne!(a.shape_digest(), b.shape_digest());
    let sa = scene(warped(sphere(0.5), json!([{ "kind": "swell", "at": [0, 0.5, 0], "radius": 0.2, "by": 0.03 }])), json!({ "resolution": 32 }));
    let sb = scene(warped(sphere(0.5), json!([{ "kind": "swell", "at": [0, 0.5, 0], "radius": 0.2, "by": 0.031 }])), json!({ "resolution": 32 }));
    let (ga, gb) = (core::build_glb(&sa).unwrap(), core::build_glb(&sb).unwrap());
    assert_ne!(ga, gb);
}

#[test]
fn a_warped_part_follows_a_bone() {
    // A warped ball on a bone, posed: the frozen pose moves the warped surface.
    let doc = json!({ "version": 2, "settings": { "resolution": 40 }, "objects": [{ "name": "x",
        "shape": { "op": "union", "children": [
            { "op": "box", "size": [0.4, 0.2, 0.2], "name": "body" },
            { "op": "warp", "name": "arm", "child": { "op": "transform", "translate": [0.4, 0, 0], "child": sphere(0.15) },
              "brushes": [{ "kind": "move", "at": [0.55, 0, 0], "radius": 0.1, "by": [0.04, 0, 0] }] }
        ] },
        "skeleton": { "bones": [{ "name": "root", "head": [0, 0, 0], "tail": [0.2, 0, 0], "parts": ["body"] },
            { "name": "arm", "parent": "root", "head": [0.25, 0, 0], "tail": [0.6, 0, 0], "parts": ["arm"] }],
            "poses": { "up": { "arm": { "rotate": [0, 0, 60] } } } } }] });
    let sc = core::parse_scene(&doc.to_string()).unwrap();
    let rest = core::build_glb_posed(&sc, None).unwrap();
    let posed = core::build_glb_posed(&sc, Some("up")).unwrap();
    assert_ne!(rest, posed);
}
