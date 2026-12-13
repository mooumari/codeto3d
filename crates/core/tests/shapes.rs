//! The newer shapes and operations: tapered capsules, torus arcs, extrude, revolve,
//! slice and radial repeat.
//!
//! - The tape agrees with the reference evaluator.
//! - The fields are exact distances where they claim to be (checked against brute
//!   force or a known equal shape), and never overestimate (1-Lipschitz).
//! - Bounds contain the whole solid; meshes are closed and manifold.
//! - Bad input is rejected with a clear message.

mod common;

use codeto3d_core as core;
use common::{Rng, test_bounds};
use core::bounds::bounds;
use core::ir::Node;
use core::sdf::{compile_standalone, Sdf};
use core::tape::{Evaluator, Tape};
use glam::Vec3;
use serde_json::Value;

fn sdf(json: &str) -> Sdf {
    let node: Node = serde_json::from_str(json).unwrap();
    compile_standalone(&node, Vec3::splat(0.5)).unwrap()
}

fn compile_error(json: &str) -> String {
    let node: Node = serde_json::from_str(json).unwrap();
    match compile_standalone(&node, Vec3::splat(0.5)) {
        Ok(_) => panic!("expected an error for {json}"),
        Err(e) => e.0,
    }
}

fn random_points(r: &mut Rng, s: &Sdf, n: usize) -> Vec<Vec3> {
    let b = test_bounds(s).expand(0.4);
    (0..n).map(|_| Vec3::new(r.range(b.min.x, b.max.x), r.range(b.min.y, b.max.y), r.range(b.min.z, b.max.z))).collect()
}

const SHAPES: &[&str] = &[
    r#"{"op":"capsule","from":[-0.4,-0.3,0.1],"to":[0.3,0.5,-0.2],"radius":0.3,"radiusEnd":0.08}"#,
    r#"{"op":"capsule","from":[0,-0.5,0],"to":[0,0.5,0],"radius":0.05,"radiusEnd":0.35}"#,
    r#"{"op":"capsule","from":[0,0,0],"to":[0,0.1,0],"radius":0.5,"radiusEnd":0.1}"#,
    r#"{"op":"torus","majorRadius":0.5,"minorRadius":0.12,"arcDegrees":90}"#,
    r#"{"op":"torus","majorRadius":0.5,"minorRadius":0.12,"arcDegrees":270}"#,
    r#"{"op":"extrude","points":[[-0.5,-0.4],[0.5,-0.4],[0.5,0.4],[0.1,0.4],[0.1,0],[-0.1,0],[-0.1,0.4],[-0.5,0.4]],"depth":0.3}"#,
    r#"{"op":"extrude","points":[[0,0.6],[0.15,0.2],[0.55,0.2],[0.25,-0.05],[0.35,-0.5],[0,-0.2],[-0.35,-0.5],[-0.25,-0.05],[-0.55,0.2],[-0.15,0.2]],"depth":0.25,"round":0.05}"#,
    r#"{"op":"revolve","points":[[0,-0.5],[0.4,-0.5],[0.4,-0.4],[0.15,-0.3],[0.15,0.2],[0.35,0.45],[0,0.5]]}"#,
    r#"{"op":"revolve","points":[[0.3,-0.2],[0.6,-0.2],[0.6,0.2],[0.3,0.2]]}"#,
    r#"{"op":"slice","normal":[1,1,0],"offset":0.1,"child":{"op":"sphere","radius":0.5}}"#,
    r#"{"op":"slice","normal":[0,1,0],"child":{"op":"box","size":[0.8,0.8,0.8],"round":0.1}}"#,
    r#"{"op":"radialRepeat","count":6,"child":{"op":"transform","translate":[0.6,0,0],"child":{"op":"box","size":[0.2,0.4,0.2]}}}"#,
    r#"{"op":"radialRepeat","count":5,"child":{"op":"transform","translate":[0.1,0.2,0.7],"rotate":[0,30,0],"child":{"op":"capsule","from":[0,-0.2,0],"to":[0,0.2,0],"radius":0.1,"radiusEnd":0.2}}}"#,
    r#"{"op":"drawing","depth":0.2,"lines":[[[-0.5,-0.3,0.06],[0,0.2,0.04],[0.4,-0.1,0.02]],[[0.3,0.4,0.1]],[[-0.4,0.3,0.03],[-0.4,0.3,0.03],[-0.1,0.45,0.08]]],"fills":[[[[-0.2,-0.5],[0.3,-0.5],[0.1,-0.25]]]]}"#,
    r#"{"op":"drawing","depth":0.2,"fills":[[[[-0.5,-0.5],[0.5,-0.5],[0.5,0.5],[-0.5,0.5]],[[-0.2,-0.2],[-0.2,0.2],[0.2,0.2],[0.2,-0.2]]],[[[0,0.3],[0.6,0.3],[0.6,0.6],[0,0.6]],[[0.3,0.4],[0.8,0.4],[0.8,0.8],[0.3,0.8]]],[[[-0.6,-0.6],[-0.3,-0.1],[-0.3,-0.6],[-0.6,-0.3]]]]}"#,
    r#"{"op":"drawing","depth":0.3,"lines":[[[-0.5,0,0.1],[-0.3,0.3,0.1],[-0.1,0,0.1],[0.1,0.3,0.1],[0.3,0,0.1],[0.5,0.3,0.1]]]}"#,
];

#[test]
fn tape_matches_reference_evaluator() {
    let mut r = Rng(0x5a9e_0001_2345_6789);
    for json in SHAPES {
        let s = sdf(json);
        let tape = Tape::compile(&s);
        let mut ev = Evaluator::new(&tape);
        let pts = random_points(&mut r, &s, 2000);
        let mut batch = vec![0.0; pts.len()];
        ev.eval_many(&pts, &mut batch);
        for (p, d) in pts.iter().zip(&batch) {
            let want = s.sample(*p).d;
            assert!((want - d).abs() <= 1e-5 * (1.0 + want.abs()), "{json}: {want} vs {d} at {p}");
        }
    }
}

/// Interval evaluation contains every value inside the box (radial repeat folds
/// boxes across sector edges, so it gets the most attention).
#[test]
fn intervals_are_sound() {
    use core::interval::Interval;
    let mut r = Rng(0x1a7e_0000_4242_0001);
    let mut scratch = core::tape::IntervalScratch::default();
    let mut culled = 0;
    for json in SHAPES {
        let s = sdf(json);
        let tape = Tape::compile(&s);
        let mut ev = Evaluator::new(&tape);
        let b = test_bounds(&s).expand(0.3);
        for _ in 0..400 {
            let c = Vec3::new(r.range(b.min.x, b.max.x), r.range(b.min.y, b.max.y), r.range(b.min.z, b.max.z));
            let half = Vec3::new(r.f(), r.f(), r.f()) * b.size().max_element() * 0.3 * r.f().powi(2) + 1e-4;
            let (lo, hi) = (c - half, c + half);
            let iv = tape.eval_interval(
                [Interval::new(lo.x, hi.x), Interval::new(lo.y, hi.y), Interval::new(lo.z, hi.z)],
                &mut scratch,
            );
            if iv.lo > 0.0 {
                culled += 1;
            }
            for _ in 0..64 {
                let p = Vec3::new(r.range(lo.x, hi.x), r.range(lo.y, hi.y), r.range(lo.z, hi.z));
                let d = ev.eval(p);
                let tol = 1e-4 * (1.0 + d.abs());
                assert!(d >= iv.lo - tol && d <= iv.hi + tol, "{json}: {d} at {p} outside [{}, {}]", iv.lo, iv.hi);
            }
        }
    }
    assert!(culled > SHAPES.len() * 50, "only {culled} boxes proven empty");
}

/// |f(p) - f(q)| <= |p - q|: the field never claims more empty space than there is.
#[test]
fn fields_never_overestimate() {
    let mut r = Rng(0x1195_c41e_0000_0001);
    for json in SHAPES {
        let s = sdf(json);
        let pts = random_points(&mut r, &s, 3000);
        for w in pts.windows(2) {
            // Mostly short steps, where violations would show.
            let q = w[0] + (w[1] - w[0]) * r.f().powi(3);
            let (a, b) = (s.dist(w[0]), s.dist(q));
            let len = w[0].distance(q);
            assert!((a - b).abs() <= len * 1.001 + 1e-5, "{json}: field changes {} over {len} at {}", (a - b).abs(), w[0]);
        }
    }
}

/// Exact fields have a unit gradient almost everywhere.
#[test]
fn exact_fields_have_unit_gradient() {
    let mut r = Rng(0x9ead_0000_1111_2222);
    // Slice and the rounded extrude are bounds, not exact, near their cut edges.
    // A drawing is exact only near its lines (it is capped beyond them).
    let exact: Vec<&&str> = SHAPES.iter().filter(|s| !s.contains("slice") && !s.contains("round\"") && !s.contains("drawing")).collect();
    for json in exact {
        let s = sdf(json);
        let (mut good, mut total) = (0, 0);
        for p in random_points(&mut r, &s, 2000) {
            let e = 1e-3;
            let g = Vec3::new(
                s.dist(p + Vec3::X * e) - s.dist(p - Vec3::X * e),
                s.dist(p + Vec3::Y * e) - s.dist(p - Vec3::Y * e),
                s.dist(p + Vec3::Z * e) - s.dist(p - Vec3::Z * e),
            ) / (2.0 * e);
            total += 1;
            if (g.length() - 1.0).abs() < 0.02 {
                good += 1;
            }
        }
        // Points near creases (the medial axis) have no gradient.
        assert!(good * 100 >= total * 95, "{json}: only {good} of {total} points have a unit gradient");
    }
}

#[test]
fn extrude_and_revolve_match_known_shapes() {
    let mut r = Rng(0x3333_4444_5555_6666);
    let pairs = [
        // A rectangle extruded is a box (either winding).
        (r#"{"op":"extrude","points":[[-0.3,-0.2],[0.3,-0.2],[0.3,0.2],[-0.3,0.2]],"depth":0.5}"#, r#"{"op":"box","size":[0.6,0.4,0.5]}"#),
        (r#"{"op":"extrude","points":[[-0.3,0.2],[0.3,0.2],[0.3,-0.2],[-0.3,-0.2]],"depth":0.5,"round":0.05}"#, r#"{"op":"box","size":[0.6,0.4,0.5],"round":0.05}"#),
        // A rectangle touching the axis, revolved, is a cylinder.
        (r#"{"op":"revolve","points":[[0,-0.4],[0.3,-0.4],[0.3,0.4],[0,0.4]]}"#, r#"{"op":"cylinder","radius":0.3,"height":0.8}"#),
        // Equal radii keep the plain capsule; a full arc is the plain torus.
        (r#"{"op":"capsule","from":[0,0,0],"to":[0.5,0.2,0],"radius":0.2,"radiusEnd":0.2}"#, r#"{"op":"capsule","from":[0,0,0],"to":[0.5,0.2,0],"radius":0.2}"#),
        (r#"{"op":"torus","majorRadius":0.5,"minorRadius":0.1,"arcDegrees":360}"#, r#"{"op":"torus","majorRadius":0.5,"minorRadius":0.1}"#),
    ];
    for (a, b) in pairs {
        let (sa, sb) = (sdf(a), sdf(b));
        // Rounded boxes and rounded extrusions differ at the vertical edges (the
        // extrusion keeps the outline's corners sharp), so compare away from them.
        let rounded = a.contains("round");
        for p in random_points(&mut r, &sb, 3000) {
            if rounded && p.x.abs() > 0.2 && p.y.abs() > 0.1 {
                continue;
            }
            let (da, db) = (sa.dist(p), sb.dist(p));
            assert!((da - db).abs() < 1e-4, "{a} vs {b} at {p}: {da} vs {db}");
        }
    }
}

#[test]
fn round_cone_and_torus_arc_are_exact() {
    let mut r = Rng(0x7777_8888_9999_aaaa);
    // Round cone: outside, the distance to the union of the swept spheres.
    let (a, b, r1, r2) = (Vec3::new(-0.4, -0.3, 0.1), Vec3::new(0.3, 0.5, -0.2), 0.3, 0.08);
    let s = sdf(SHAPES[0]);
    for p in random_points(&mut r, &s, 2000) {
        let brute = (0..=4000)
            .map(|i| {
                let t = i as f32 / 4000.0;
                p.distance(a.lerp(b, t)) - (r1 + (r2 - r1) * t)
            })
            .fold(f32::INFINITY, f32::min);
        if brute > 0.0 {
            let d = s.dist(p);
            assert!((d - brute).abs() < 1e-3, "round cone at {p}: {d} vs brute force {brute}");
        }
    }
    // Torus arc: distance to the arc of center points, minus the tube radius,
    // everywhere. The arc spans -45..45 degrees around +Z.
    let s = sdf(SHAPES[3]);
    for p in random_points(&mut r, &s, 2000) {
        let brute = (0..=4000)
            .map(|i| {
                let t = (-45.0 + 90.0 * i as f32 / 4000.0f32).to_radians();
                p.distance(Vec3::new(0.5 * t.sin(), 0.0, 0.5 * t.cos()))
            })
            .fold(f32::INFINITY, f32::min)
            - 0.12;
        let d = s.dist(p);
        assert!((d - brute).abs() < 1e-3, "torus arc at {p}: {d} vs brute force {brute}");
    }
}

#[test]
fn bounds_contain_the_solid() {
    let mut r = Rng(0xb0b0_cafe_0000_0003);
    for json in SHAPES {
        let s = sdf(json);
        let b = bounds(&s);
        let e = 1e-4;
        let mut inside = 0;
        for p in random_points(&mut r, &s, 20_000) {
            if s.dist(p) <= 0.0 {
                inside += 1;
                assert!(
                    p.cmpge(b.min - e).all() && p.cmple(b.max + e).all(),
                    "{json}: solid point {p} outside bounds {:?}",
                    b
                );
            }
        }
        assert!(inside > 100, "{json}: only {inside} points inside; test samples badly");
    }
}

#[test]
fn bounds_are_tight_for_simple_cases() {
    let close = |a: Vec3, b: Vec3| (a - b).abs().max_element() < 1e-4;
    // Axis-aligned slice: half a sphere.
    let b = bounds(&sdf(r#"{"op":"slice","normal":[0,1,0],"child":{"op":"sphere","radius":0.5}}"#));
    assert!(close(b.min, Vec3::new(-0.5, -0.5, -0.5)) && close(b.max, Vec3::new(0.5, 0.0, 0.5)), "{b:?}");
    // A quarter torus around +Z.
    let b = bounds(&sdf(SHAPES[3]));
    let s = 0.5 * 45f32.to_radians().sin();
    assert!(close(b.min, Vec3::new(-s - 0.12, -0.12, s - 0.12)) && close(b.max, Vec3::new(s + 0.12, 0.12, 0.62)), "{b:?}");
    // Revolve: the profile's radius and height.
    let b = bounds(&sdf(SHAPES[8]));
    assert!(close(b.min, Vec3::new(-0.6, -0.2, -0.6)) && close(b.max, Vec3::new(0.6, 0.2, 0.6)), "{b:?}");
    // Slicing everything away leaves nothing.
    assert!(bounds(&sdf(r#"{"op":"slice","normal":[0,1,0],"offset":-2,"child":{"op":"sphere","radius":0.5}}"#)).is_empty());
}

#[test]
fn radial_copies_sit_around_the_axis() {
    // Copy 0 stays where the child is, wherever that is around the axis.
    for (start, count) in [(Vec3::new(1.0, 0.2, 0.0), 4), (Vec3::new(0.3, 0.0, 0.9), 7), (Vec3::new(-0.7, 0.0, -0.4), 3)] {
        let s = sdf(&format!(
            r#"{{"op":"radialRepeat","count":{count},"child":{{"op":"transform","translate":[{},{},{}],"child":{{"op":"sphere","radius":0.1}}}}}}"#,
            start.x, start.y, start.z
        ));
        for k in 0..count {
            let a = std::f32::consts::TAU * k as f32 / count as f32;
            let p = glam::Quat::from_rotation_y(a) * start;
            assert!((s.dist(p) + 0.1).abs() < 1e-4, "copy {k} of {count} missing at {p}: {}", s.dist(p));
        }
        // And nothing halfway between copies.
        let half = glam::Quat::from_rotation_y(std::f32::consts::PI / count as f32) * start;
        assert!(s.dist(half) > 0.0);
    }
}

#[test]
fn slice_keeps_the_side_away_from_the_normal() {
    let s = sdf(r#"{"op":"slice","normal":[0,2,0],"offset":0.1,"child":{"op":"sphere","radius":0.5}}"#);
    assert!(s.dist(Vec3::new(0.0, -0.3, 0.0)) < 0.0);
    assert!(s.dist(Vec3::new(0.0, 0.3, 0.0)) > 0.0);
    // The normal is normalized: the cut is at y = 0.1.
    assert!((s.dist(Vec3::new(0.0, 0.15, 0.0)) - 0.05).abs() < 1e-5);
}

fn report(shape: &str, tolerance: &str) -> Value {
    let json = format!(r#"{{"settings":{{"tolerance":{tolerance}}},"objects":[{{"name":"x","shape":{shape}}}]}}"#);
    serde_json::from_str(&core::inspect_json(&core::parse_scene(&json).unwrap()).unwrap()).unwrap()
}

#[test]
fn shapes_mesh_closed_and_manifold() {
    for s in SHAPES {
        for tol in ["0", "null"] {
            let r = report(s, tol);
            let o = &r["objects"][0];
            assert!(o["triangles"].as_u64().unwrap() > 0, "no mesh for {s}");
            assert_eq!(o["openEdges"], 0, "holes in {s} (tolerance {tol})");
            assert_eq!(o["nonManifoldEdges"], 0, "non-manifold {s} (tolerance {tol})");
        }
    }
    // The six radial copies are separate pieces.
    assert_eq!(report(SHAPES[11], "null")["objects"][0]["pieces"], 6);
}

#[test]
fn bad_input_is_rejected_clearly() {
    let cases = [
        (r#"{"op":"extrude","points":[[0,0],[1,0]],"depth":1}"#, "at least 3"),
        (r#"{"op":"extrude","points":[[0,0],[1,0],[1,0],[0,0]],"depth":1}"#, "at least 3"),
        (r#"{"op":"extrude","points":[[0,0],[1,1],[2,2]],"depth":1}"#, "zero area"),
        (r#"{"op":"extrude","points":[[0,0],[2,2],[2,0],[0,1]],"depth":1}"#, "crosses itself"),
        (r#"{"op":"extrude","points":[[0,0],[1,0],[0,1]],"depth":0}"#, "depth"),
        (r#"{"op":"revolve","points":[[0,0],[-1,0],[0,1]]}"#, "radius -1 < 0"),
        (r#"{"op":"torus","majorRadius":1,"minorRadius":0.2,"arcDegrees":0}"#, "arcDegrees"),
        (r#"{"op":"torus","majorRadius":1,"minorRadius":0.2,"arcDegrees":400}"#, "arcDegrees"),
        (r#"{"op":"capsule","from":[0,0,0],"to":[1,0,0],"radius":0.2,"radiusEnd":-1}"#, "radiusEnd"),
        (r#"{"op":"slice","normal":[0,0,0],"child":{"op":"sphere","radius":1}}"#, "normal"),
        (r#"{"op":"radialRepeat","count":0,"child":{"op":"sphere","radius":1}}"#, "count"),
        (r#"{"op":"drawing","depth":1}"#, "empty"),
        (r#"{"op":"drawing","depth":1,"lines":[[[0,0,-1]]]}"#, "radius -1 < 0"),
        (r#"{"op":"drawing","depth":1,"lines":[[]]}"#, "no points"),
        (r#"{"op":"drawing","depth":1,"fills":[[[[0,0],[2,2]]]]}"#, "fill 0: "),
        (r#"{"op":"drawing","depth":1,"fills":[[[[0,0],[1,0],[0,1]],[[0,0],[1,1]]]]}"#, "fill 0: outline 1: "),
        (r#"{"op":"drawing","depth":1,"fills":[[]]}"#, "fill 0: has no outlines"),
        (r#"{"op":"drawing","depth":0,"lines":[[[0,0,1]]]}"#, "depth"),
    ];
    for (json, want) in cases {
        let e = compile_error(json);
        assert!(e.contains(want), "{json}: error {e:?} should mention {want:?}");
    }
    // A closing point equal to the first one is fine.
    sdf(r#"{"op":"extrude","points":[[0,0],[1,0],[0,1],[0,0]],"depth":1}"#);
}

#[test]
fn drawing_fills_follow_the_font_rule() {
    // A square with a square hole running the other way, two squares overlapping
    // (same way round: they join), and a bow tie (an outline crossing itself).
    let s = sdf(r#"{"op":"drawing","depth":0.2,"fills":[[[[-0.5,-0.5],[0.5,-0.5],[0.5,0.5],[-0.5,0.5]],[[-0.2,-0.2],[-0.2,0.2],[0.2,0.2],[0.2,-0.2]]],[[[1,0],[1.6,0],[1.6,0.6],[1,0.6]],[[1.3,0.1],[1.8,0.1],[1.8,0.8],[1.3,0.8]]],[[[3,0],[3.4,0.6],[3.4,0],[3,0.4]]]]}"#);
    let d = |x: f32, y: f32| s.sample(Vec3::new(x, y, 0.0)).d;
    assert!((d(0.0, 0.0) - 0.2).abs() < 1e-4, "the hole is outside: {}", d(0.0, 0.0));
    assert!((d(0.35, 0.0) + 0.1).abs() < 1e-4, "the ring is inside: {}", d(0.35, 0.0));
    assert!(d(1.45, 0.35) < -0.09, "where two outlines overlap is inside, not a hole: {}", d(1.45, 0.35));
    assert!(d(3.05, 0.2) < 0.0 && d(3.3, 0.3) < 0.0 && d(3.16, 0.1) > 0.0, "a bow tie fills both wings: {} {} {}", d(3.05, 0.2), d(3.3, 0.3), d(3.16, 0.1));
}

#[test]
fn a_slice_that_leaves_nothing_is_warned_about_by_name() {
    // Cut in the shape's own frame before it is moved: all of the knob is past the plane.
    let doc = r#"{"version":2,"objects":[{"name":"jar","shape":{"op":"union","children":[
        {"op":"cylinder","radius":0.04,"height":0.1},
        {"op":"transform","translate":[0,0.06,0],"child":{"op":"slice","normal":[0,0,-1],"offset":-0.2,
            "child":{"op":"box","size":[0.02,0.02,0.02],"name":"knob"}}}]}}]}"#;
    let s = codeto3d_core::parse_scene(doc).unwrap();
    let r: serde_json::Value = serde_json::from_str(&codeto3d_core::inspect_json(&s).unwrap()).unwrap();
    let w = r["objects"][0]["warnings"].to_string();
    assert!(w.contains("slice leaves nothing (the part knob)"), "{w}");
    // A slice that keeps some of it says nothing.
    let kept = doc.replace("-0.2", "0.0");
    let r: serde_json::Value = serde_json::from_str(&codeto3d_core::inspect_json(&codeto3d_core::parse_scene(&kept).unwrap()).unwrap()).unwrap();
    assert!(!r["objects"][0]["warnings"].to_string().contains("slice leaves nothing"));
}

/// Shared fills placed by `placed` (a font's letters, stored once) make the same
/// shape as the same outlines written out in `fills`, mirrored copies included.
#[test]
fn placed_shared_fills_match_written_out_fills() {
    let ring = |c: [f32; 2], r: f32, n: usize, cw: bool| -> Vec<[f32; 2]> {
        let mut v: Vec<[f32; 2]> = (0..n).map(|k| {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        }).collect();
        if cw {
            v.reverse();
        }
        v
    };
    // An "o" (a ring with a hole) and a wedge, in "font units".
    let o = vec![ring([0.0, 0.0], 400.0, 24, false), ring([0.0, 0.0], 250.0, 24, true)];
    let wedge = vec![vec![[0.0, 0.0], [500.0, 0.0], [100.0, 700.0]]];
    let glyphs = vec![o.clone(), wedge.clone()];
    let k = 0.0004;
    let placed: Vec<(u32, [f32; 6])> = vec![
        (0, [k, 0.0, 0.0, k, -0.3, 0.0]),
        (1, [k, 0.0, 0.0, k, 0.0, 0.0]),
        (0, [k * 0.8, k * 0.6, -k * 0.6, k * 0.8, 0.3, 0.1]),
        (1, [-k, 0.0, 0.0, k, 0.0, -0.4]),
    ];
    let mut fills: Vec<Vec<Vec<[f32; 2]>>> = Vec::new();
    for (g, m) in &placed {
        let flip = m[0] * m[3] - m[1] * m[2] < 0.0;
        fills.push(glyphs[*g as usize].iter().map(|c| {
            let mut r: Vec<[f32; 2]> = c.iter().map(|&[x, y]| [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]).collect();
            if flip {
                r.reverse();
            }
            r
        }).collect());
    }
    let shared = sdf(&serde_json::json!({"op": "drawing", "depth": 0.1, "glyphs": glyphs, "placed": placed}).to_string());
    let plain = sdf(&serde_json::json!({"op": "drawing", "depth": 0.1, "fills": fills}).to_string());
    let mut r = Rng(0x6c79_7068_0000_0001);
    for p in random_points(&mut r, &plain, 3000) {
        let (a, b) = (shared.dist(p), plain.dist(p));
        assert!((a - b).abs() <= 1e-5, "{a} vs {b} at {p}");
    }
    // A placement naming a glyph that is not there is an error, not a crash.
    let bad: Node = serde_json::from_value(serde_json::json!({"op": "drawing", "depth": 0.1, "glyphs": [wedge], "placed": [[3, [1, 0, 0, 1, 0, 0]]]})).unwrap();
    let e = compile_standalone(&bad, Vec3::ONE).unwrap_err().to_string();
    assert!(e.contains("glyph 3"), "{e}");
}
