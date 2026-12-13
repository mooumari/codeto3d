//! Round 9: work done again or not shared. Look-alikes share one mesh
//! whatever they are set into and whatever children they carry; when the
//! very same shape is meshed apart, inspect says the real reason; copies
//! share their thin-wall check; a copy's body is the pattern's moved.

use codeto3d_core as core;
use serde_json::{json, Value};

fn report(doc: &Value) -> Value {
    let s = core::parse_scene(&doc.to_string()).unwrap();
    serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap()
}

fn object<'a>(r: &'a Value, path: &str) -> &'a Value {
    r["objects"].as_array().unwrap().iter().find(|o| o["path"] == path).unwrap_or_else(|| panic!("no {path}"))
}

/// A fish: a body and a tail, moved inside its own shape (as `fish()` in the
/// longhouse returned it).
fn fish() -> Value {
    json!({"op": "transform", "translate": [0, -0.06, 0], "child": {"op": "union", "children": [
        {"op": "ellipsoid", "radii": [0.09, 0.03, 0.02]},
        {"op": "transform", "translate": [0.1, 0, 0], "rotate": [0, 0, 45], "child": {"op": "box", "size": [0.04, 0.04, 0.01]}}
    ]}})
}

/// Fish on three lines, each fish set into its own line (and one counted in
/// pieces): one mesh for all, and nothing said about moving shapes.
#[test]
fn set_into_and_pieces_do_not_stop_sharing() {
    let mut objects = Vec::new();
    for line in 0..3 {
        objects.push(json!({"name": format!("line_{line}"), "transform": {"translate": [0, 1, line as f32]},
            "shape": {"op": "box", "size": [2.0, 0.01, 0.01]}}));
        for k in 0..3 {
            let mut f = json!({"name": format!("line_{line}_fish_{k}"), "transform": {"translate": [k as f32 * 0.4 - 0.4, 0.95, line as f32]},
                "shape": fish(), "setInto": [format!("line_{line}")]});
            if line == 2 && k == 0 {
                f["pieces"] = json!(1);
            }
            objects.push(f);
        }
    }
    let r = report(&json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": objects}));
    for line in 0..3 {
        for k in 0..3 {
            let p = format!("line_{line}_fish_{k}");
            if p != "line_0_fish_0" {
                assert_eq!(object(&r, &p)["sameMeshAs"], "line_0_fish_0", "{p}");
            }
        }
    }
    assert!(!r.to_string().contains("same shape"), "{}", object(&r, "line_0_fish_0")["warnings"]);
}

/// Fence panels, some with a sign on them: every panel shares one mesh, and
/// the signs (the same on each panel) share one too.
#[test]
fn a_child_does_not_stop_the_parent_sharing() {
    let panel = json!({"op": "union", "children": [
        {"op": "box", "size": [1.0, 0.8, 0.04]},
        {"op": "transform", "translate": [0, 0.45, 0], "child": {"op": "cylinder", "radius": 0.03, "height": 1.0}, "rotate": [0, 0, 90]}
    ]});
    let sign = json!({"name": "sign", "transform": {"translate": [0, 0.1, 0.04]}, "shape": {"op": "box", "size": [0.3, 0.2, 0.02], "round": 0.005}});
    let objects: Vec<Value> = (0..4)
        .map(|k| {
            let mut p = json!({"name": format!("panel_{k}"), "transform": {"translate": [k as f32 * 1.2, 0.4, 0]}, "shape": panel});
            if k > 0 {
                p["children"] = json!([sign]);
            }
            p
        })
        .collect();
    let s = core::parse_scene(&json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": objects}).to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let b = core::build_objects(&s, &mats).unwrap();
    for k in 1..4 {
        assert!(std::sync::Arc::ptr_eq(&b[0].field, &b[k].field), "panel_{k} shares panel_0's mesh");
        assert_eq!(b[k].children.len(), 1, "panel_{k} keeps its own sign");
        assert_eq!(b[k].children[0].path, format!("panel_{k}/sign"));
        assert!(std::sync::Arc::ptr_eq(&b[1].children[0].field, &b[k].children[0].field), "the signs share one mesh");
    }
    assert!(b[0].children.is_empty(), "panel_0 has no sign");
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    assert_eq!(object(&r, "panel_3")["sameMeshAs"], "panel_0");
    assert_eq!(object(&r, "panel_3/sign")["sameMeshAs"], "panel_1/sign");
}

/// The very same shape meshed apart because a setting differs: inspect names
/// the setting, and does not tell to move the shape out (that is not why).
#[test]
fn the_same_shape_meshed_apart_is_told_its_real_reason() {
    let objects: Vec<Value> = (0..2)
        .map(|k| json!({"name": format!("fish_{k}"), "transform": {"translate": [k as f32, 0, 0]}, "shape": fish(), "voxelSize": 0.01 + 0.002 * k as f32}))
        .collect();
    let r = report(&json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": objects}));
    let w = object(&r, "fish_0")["warnings"].to_string();
    assert!(w.contains("same shape") && w.contains("voxelSize"), "{w}");
    assert!(!w.contains(".position(x, y, z)"), "{w}");
}

/// Beams turned by a turn inside their shapes (`beam(...).aim(...)`), made
/// straight from their flat sides: a mesh of their own costs nothing, so
/// nothing is said.
#[test]
fn cheap_exact_look_alikes_are_not_warned_about() {
    let beam = |name: &str, turn: f32| {
        json!({"name": name, "shape": {"op": "transform", "translate": [0, 0.5, 0], "rotate": [0, turn, 0], "child": {"op": "box", "size": [3.0, 0.2, 0.2]}}})
    };
    let r = report(&json!({"version": 2, "settings": {"voxelSize": 0.04}, "objects": [beam("cross_x", 0.0), beam("cross_z", 90.0)]}));
    assert!(!r.to_string().contains("same shape"), "{}", object(&r, "cross_x")["warnings"]);
}

/// Copies sharing a mesh with thin walls: each still gets the thin-wall
/// warning, said where that copy stands.
#[test]
fn copies_share_the_thin_wall_check() {
    let cup = json!({"op": "subtract", "base": {"op": "sphere", "radius": 0.3},
        "cuts": [{"op": "sphere", "radius": 0.285}, {"op": "transform", "translate": [0, 0.3, 0], "child": {"op": "box", "size": [1.0, 0.4, 1.0]}}]});
    let objects: Vec<Value> = (0..4)
        .map(|k| json!({"name": format!("cup_{k}"), "transform": {"translate": [k as f32 * 3.0, 0, 0]}, "shape": cup, "voxelSize": 0.02}))
        .collect();
    let r = report(&json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": objects}));
    let said: Vec<String> = (0..4)
        .map(|k| object(&r, &format!("cup_{k}"))["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.contains("walls thinner")).collect::<Vec<_>>().join(" "))
        .collect();
    assert!(said.iter().all(|w| !w.is_empty()), "every copy is told: {said:?}");
    // Each where it stands (cup_3 is 9 m along x).
    assert!(said[3].contains("[8.99") && !said[0].contains("[8.99"), "{said:?}");
    assert_eq!(object(&r, "cup_3")["sameMeshAs"], "cup_0");
}

/// A body of a moved shape is the shape's body moved (measured once for
/// every copy of a scattered pattern).
#[test]
fn a_moved_body_is_the_body_moved() {
    use core::sdf::Sdf;
    let shape = || Sdf::transform(glam::Vec3::ZERO, [0.0, 30.0, 0.0], glam::Vec3::ONE, Sdf::Prim { prim: core::prim::Prim::Box { half: glam::Vec3::new(0.3, 0.1, 0.2), round: 0.0 }, c: glam::Vec3::ONE, m: 0 });
    let at = |t: glam::Vec3| match shape() {
        Sdf::Transform { rot, inv_rot, s, s_min, child, .. } => Sdf::Transform { t, rot, inv_rot, s, s_min, child },
        _ => unreachable!(),
    };
    let here = core::spatial::Body::new("a".into(), "a".into(), None, &at(glam::Vec3::new(0.0, 0.0, 0.0)), 0.01);
    let moved = glam::Vec3::new(4.0, 1.0, -2.5);
    let there = core::spatial::Body::new("b".into(), "b".into(), None, &at(moved), 0.01);
    assert!((there.bounds.min - here.bounds.min - moved).abs().max_element() < 1e-5, "{:?} {:?}", here.bounds, there.bounds);
    assert!((there.bounds.max - here.bounds.max - moved).abs().max_element() < 1e-5);
    assert_eq!((here.lip, here.lip_in, here.stretch), (there.lip, there.lip_in, there.stretch));
}

/// A scattered set on a bumpy ground: the same copies every time, and quick
/// (each copy's body is the pattern's moved, the spots are tried at once).
#[test]
fn scatter_on_bumpy_ground_is_quick_and_the_same_every_time() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.05}, "objects": [
        {"name": "ground", "shape": {"op": "displace", "amplitude": 0.04, "frequency": 0.6, "seed": 9,
            "child": {"op": "transform", "translate": [0, -0.2, 0], "child": {"op": "cylinder", "radius": 6.0, "height": 0.4}}}},
        {"name": "fern", "shape": {"op": "union", "children": [
            {"op": "transform", "translate": [0, 0.15, 0], "rotate": [0, 0, 30], "child": {"op": "box", "size": [0.4, 0.02, 0.1]}},
            {"op": "transform", "translate": [0, 0.15, 0], "rotate": [0, 60, -30], "child": {"op": "box", "size": [0.4, 0.02, 0.1]}},
            {"op": "cylinder", "radius": 0.03, "height": 0.3}]},
            "scatter": {"count": 20, "on": "ground", "gap": 0.05, "seed": 3, "fill": true}},
        {"name": "rock", "shape": {"op": "sphere", "radius": 0.15},
            "scatter": {"count": 8, "on": "ground", "gap": -0.03, "seed": 8, "fill": true}}
    ]});
    let place = || {
        let t = std::time::Instant::now();
        let s = core::parse_scene(&doc.to_string()).unwrap();
        let at: Vec<(String, [f32; 3])> = s.objects.iter().map(|o| (o.name.clone(), o.transform.translate)).collect();
        (at, t.elapsed().as_secs_f32())
    };
    let (a, secs) = place();
    let (b, _) = place();
    assert_eq!(a, b, "the same copies every time");
    assert!(a.iter().filter(|o| o.0.starts_with("fern_")).count() >= 10, "{a:?}");
    assert!(a.iter().filter(|o| o.0.starts_with("rock_")).count() >= 4, "{a:?}");
    assert!(secs < 60.0, "{secs} s");
}
