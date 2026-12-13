//! Bands: a thin shell on a shape's surface over a range of angles around an
//! axis. It hugs the surface, stops at its angles with a rounded edge, turns
//! with a bone about its middle while staying flush, and says what is wrong.

use codeto3d_core as core;
use glam::Vec3;
use serde_json::{json, Value};

const R: f32 = 0.012;

fn lid(from: Value, to: Value) -> Value {
    json!({ "op": "band", "child": { "op": "sphere", "radius": R }, "axis": [1, 0, 0],
        "from": from, "to": to, "thickness": 0.0016, "gap": 0.0003, "round": 0.0008 })
}

fn world(shape: Value) -> core::sdf::Sdf {
    let doc = json!({ "version": 2, "settings": { "ground": false },
        "objects": [{ "name": "lid", "voxelSize": 0.0002, "shape": shape }] });
    let s = core::parse_scene(&doc.to_string()).unwrap();
    core::sdf::compile_world(&s, &core::material::Materials::from_scene(&s).unwrap(), None).unwrap()
}

/// The point on the ball's middle plane (x = 0) at `deg` degrees around +X from
/// +Z (right-hand turn: positive goes down), `r` from the middle.
fn at(deg: f32, r: f32) -> Vec3 {
    let a = deg.to_radians();
    Vec3::new(0.0, -a.sin() * r, a.cos() * r)
}

#[test]
fn a_band_hugs_the_surface_inside_its_angles_only() {
    let w = world(lid(json!(-170), json!(-20)));
    let mid = R + 0.0003 + 0.0008; // the middle of the shell
    for deg in [-150.0, -90.0, -40.0] {
        assert!(w.dist(at(deg, mid)) < -0.0006, "inside the shell at {deg} degrees");
        assert!(w.dist(at(deg, R)) > 0.0, "the gap under the shell at {deg} degrees");
        assert!(w.dist(at(deg, R + 0.0025)) > 0.0, "outside the shell at {deg} degrees");
        // The outside is a sphere: flat along the surface, no bumps.
        let d = w.dist(at(deg, R + 0.0019 + 0.0001));
        assert!((d - 0.0001).abs() < 2e-5, "flush outside at {deg}: {d}");
    }
    for deg in [0.0, 30.0, 90.0, 160.0] {
        assert!(w.dist(at(deg, mid)) > 0.0, "no shell at {deg} degrees");
    }
    // The edge is rounded: just past the edge along the surface, outside.
    assert!(w.dist(at(-19.0, mid)) > 0.0);
    assert!(w.dist(at(-21.0, mid)) < 0.0);
}

#[test]
fn a_turned_band_stays_flush_and_two_lids_meet() {
    // Closed lids: the upper from -175 to -24 turned by 46, the lower from 32
    // to 175 turned by -10: they meet at 22 degrees, on the same sphere.
    let turn = |deg: f32, child: Value| json!({ "op": "transform", "rotate": [deg, 0, 0], "child": child });
    let upper = world(turn(46.0, lid(json!(-175), json!(-24))));
    let lower = world(turn(-10.0, lid(json!(32), json!(175))));
    let outer = R + 0.0003 + 0.0016;
    for deg in [-100.0f32, -40.0, 0.0, 15.0] {
        let d = upper.dist(at(deg, outer + 0.0001));
        assert!((d - 0.0001).abs() < 3e-5, "upper flush at {deg}: {d}");
    }
    for deg in [30.0f32, 60.0, 120.0] {
        let d = lower.dist(at(deg, outer + 0.0001));
        assert!((d - 0.0001).abs() < 3e-5, "lower flush at {deg}: {d}");
    }
    // Where they meet, the two edges touch: no gap to see the ball through.
    let mid = R + 0.0003 + 0.0008;
    let both = upper.dist(at(22.0, mid)).min(lower.dist(at(22.0, mid)));
    assert!(both <= 1e-4, "the lids meet at 22 degrees: {both}");
}

/// Skin-colored (orange) pixels in a picture.
fn skin_pixels(png: &[u8]) -> usize {
    let p = core::compare::decode(png).unwrap();
    p.rgb.iter().filter(|c| c[0] > 0.5 && c[0] > c[2] + 0.15).count()
}

#[test]
fn a_band_follows_a_bone_in_a_pose() {
    let doc = |pose: Option<&str>| {
        let mut settings = json!({ "ground": false });
        if let Some(p) = pose {
            settings["pose"] = json!(p);
        }
        json!({ "version": 2, "settings": settings,
            "materials": { "skin": { "color": "#e08a50" }, "white": { "color": "#f4f4f4" } },
            "objects": [{ "name": "ball", "voxelSize": 0.0004, "material": "white", "shape": { "op": "sphere", "radius": R },
                "skeleton": {
                    "bones": [{ "name": "lid", "head": [0, 0, 0], "tail": [0, 0.006, 0.017] }],
                    "poses": { "shut": { "lid": { "rotate": [60, 0, 0] } } }
                },
                "children": [{ "name": "lid", "voxelSize": 0.0004, "material": "skin", "attach": "lid",
                    "shape": lid(json!(-170), json!(-40)) }] }] })
    };
    let opts = core::RenderOptions { size: 96, views: vec![core::View::Front], labels: false, bloom: false,
        source: core::render::Source::Mesh, ..core::RenderOptions::default() };
    let open = core::render_png(&core::parse_scene(&doc(None).to_string()).unwrap(), &opts).unwrap();
    let shut = core::render_png(&core::parse_scene(&doc(Some("shut")).to_string()).unwrap(), &opts).unwrap();
    let (a, b) = (skin_pixels(&open), skin_pixels(&shut));
    assert!(b > a + a / 4, "turned down, the lid covers more of the ball: {a} open, {b} shut");
}

#[test]
fn angles_can_change_along_the_axis() {
    // The edge goes from -30 degrees at x = -R to -10 degrees at x = +R.
    let shape = json!({ "op": "band", "child": { "op": "sphere", "radius": R }, "axis": [1, 0, 0],
        "from": -170, "to": [[-R, -30], [R, -10]], "thickness": 0.0016 });
    let w = world(shape);
    let mid = R + 0.0008;
    let p = |x: f32, deg: f32| {
        let q = at(deg, (mid * mid - x * x).sqrt());
        Vec3::new(x, q.y, q.z)
    };
    assert!(w.dist(p(-0.006, -20.0)) > 0.0, "on the left the edge is higher");
    assert!(w.dist(p(0.006, -20.0)) < 0.0, "on the right it reaches lower");
}

#[test]
fn band_errors_say_what_is_wrong() {
    let err = |shape: Value| -> String {
        let doc = json!({ "version": 2, "objects": [{ "name": "lid", "shape": shape }] });
        match core::parse_scene(&doc.to_string()).and_then(|s| core::inspect_json(&s)) {
            Ok(_) => panic!("expected an error for {shape}"),
            Err(e) => e.0,
        }
    };
    let base = lid(json!(-170), json!(-20));
    let with = |k: &str, v: Value| {
        let mut b = base.clone();
        b[k] = v;
        b
    };
    let e = err(with("thickness", json!(0)));
    assert!(e.contains("thickness"), "{e}");
    let e = err(with("to", json!(-180)));
    assert!(e.contains("to") || e.contains("from"), "{e}");
    let e = err(with("axis", json!([0, 0, 0])));
    assert!(e.contains("axis"), "{e}");
    let e = err(with("round", json!(-0.001)));
    assert!(e.contains("round"), "{e}");
}
