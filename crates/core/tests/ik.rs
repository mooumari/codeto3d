//! Reaching (IK) in poses, and warnings when a posed limb goes through the body.

use codeto3d_core as core;
use serde_json::{json, Value};

/// A body with a two-bone arm sticking out to the right (+X).
fn scene(poses: Value) -> Value {
    json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [{
        "name": "figure",
        "shape": {"op": "union", "smooth": 0.03, "children": [
            {"op": "box", "size": [0.4, 0.8, 0.3], "round": 0.05, "name": "body"},
            {"op": "capsule", "from": [0.2, 0.25, 0], "to": [0.55, 0.25, 0], "radius": 0.06, "name": "upper"},
            {"op": "capsule", "from": [0.55, 0.25, 0], "to": [0.9, 0.25, 0], "radius": 0.05, "name": "lower"}]},
        "skeleton": {
            "bones": [
                {"name": "root", "head": [0, -0.4, 0], "tail": [0, 0.4, 0], "parts": ["body"]},
                {"name": "upper", "parent": "root", "head": [0.2, 0.25, 0], "tail": [0.55, 0.25, 0], "parts": ["upper"]},
                {"name": "lower", "parent": "upper", "head": [0.55, 0.25, 0], "tail": [0.9, 0.25, 0], "parts": ["lower"]}],
            "poses": poses
        }
    }]})
}

fn report(doc: &Value) -> Value {
    let s = core::parse_scene(&doc.to_string()).unwrap();
    serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap()
}

#[test]
fn reach_is_solved_and_a_hand_in_the_chest_is_warned() {
    // "wave": the hand up and out (fine). "hug": the hand into the chest.
    let doc = scene(json!({
        "wave": {"lower": {"reach": [0.5, 0.75, 0.0], "pole": [0.6, 0.2, -1.0]}},
        "hug": {"lower": {"reach": [-0.05, 0.25, 0.0], "pole": [0.4, 0.25, 1.0]}}
    }));
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let built = core::build_objects(&s, &mats).unwrap();
    let rig = built[0].rig.as_ref().unwrap();
    // The hand's tip lands on the target.
    let m = rig.skin_matrices(Some("wave"));
    let tip = m[2].transform_point3(glam::Vec3::new(0.9, 0.25, 0.0));
    assert!(tip.distance(glam::Vec3::new(0.5, 0.75, 0.0)) < 1e-3, "{tip}");
    // The solved pose is plain turns.
    let wave = &rig.poses["wave"];
    assert!(wave["lower"].reach.is_none() && wave.contains_key("upper"));

    let r = report(&doc);
    let warnings: Vec<String> = r["objects"][0]["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect();
    assert!(warnings.iter().any(|w| w.contains("pose \"hug\"") && w.contains("through")), "{warnings:?}");
    assert!(!warnings.iter().any(|w| w.contains("pose \"wave\"") && w.contains("through")), "{warnings:?}");
}

#[test]
fn bad_reaches_are_errors() {
    let doc = scene(json!({"x": {"lower": {"reach": [0, 0, 0], "chain": 5}}}));
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let e = core::build_objects(&s, &mats).err().unwrap().to_string();
    assert!(e.contains("chain 5"), "{e}");
    let doc = scene(json!({"x": {"lower": {"pole": [0, 0, 1]}}}));
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let e = core::build_objects(&s, &mats).err().unwrap().to_string();
    assert!(e.contains("go with reach"), "{e}");
}
