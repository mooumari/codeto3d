//! Straps made as swept bands, skinned meshes kept across weight-only
//! changes, early errors for bones that are not there, weight-jump warnings
//! that name their bones, and posed shapes that follow the skin.

use codeto3d_core as core;
use glam::Vec3;
use serde_json::{json, Value};

fn parse(doc: &Value) -> core::Scene {
    core::parse_scene(&doc.to_string()).unwrap()
}

fn build(s: &core::Scene) -> Vec<core::BuiltObject> {
    let mats = core::material::Materials::from_scene(s).unwrap();
    core::build_objects(s, &mats).unwrap()
}

fn report(s: &core::Scene) -> Value {
    serde_json::from_str(&core::inspect_json(s).unwrap()).unwrap()
}

/// A band round a barrel is a few hundred triangles straight from its path
/// (on the grid and simplified it was thousands, and seconds), hugs the
/// barrel, and its own rings raise no "only touch along a line" warning.
#[test]
fn a_strap_is_a_light_swept_band() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "barrel", "transform": {"translate": [0, 0.5, 0]}, "shape": {"op": "cylinder", "radius": 0.3, "height": 1.0}},
        {"name": "band", "strap": {"around": "barrel", "at": [0, 0.6, 0], "width": 0.1, "thickness": 0.012}}
    ]});
    let s = parse(&doc);
    let b = build(&s);
    let band = b.iter().find(|o| o.name == "band").unwrap();
    let n = band.mesh.triangle_count();
    assert!(n > 50 && n < 1000, "{n} triangles");
    let (lo, hi) = band.mesh.positions.iter().fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), &p| (lo.min(p.into()), hi.max(p.into())));
    // Out to the barrel's side plus its thickness, as wide as asked.
    assert!((hi.x - 0.312).abs() < 0.004 && (lo.z + 0.312).abs() < 0.004, "{lo} {hi}");
    assert!((lo.y - 0.55).abs() < 0.003 && (hi.y - 0.65).abs() < 0.003, "{lo} {hi}");
    // Every spot of it hugs the barrel: between its side and the thickness.
    for p in &band.mesh.positions {
        let r = (p[0] * p[0] + p[2] * p[2]).sqrt();
        assert!(r > 0.299 && r < 0.3125, "{p:?} at radius {r}");
    }
    let r = report(&s);
    let o = r["objects"].as_array().unwrap().iter().find(|o| o["path"] == "band").unwrap();
    let w = o["warnings"].to_string();
    assert!(!w.contains("only touch along a line"), "{w}");
    assert_eq!(o["pieces"].as_u64(), Some(1), "{o}");
}

/// A bone to move with is checked when the scene is read, not after the
/// parent is meshed.
#[test]
fn attach_without_a_skeleton_fails_at_once() {
    let doc = json!({"version": 2, "objects": [{
        "name": "body", "shape": {"op": "sphere", "radius": 0.5},
        "children": [{"name": "saddle", "attach": "chest", "shape": {"op": "box", "size": [0.2, 0.1, 0.2]}}]
    }]});
    let e = core::parse_scene(&doc.to_string()).err().unwrap().to_string();
    assert!(e.contains("body/saddle: attach \"chest\" needs a parent object with a skeleton"), "{e}");
    let doc = json!({"version": 2, "objects": [{
        "name": "body", "shape": {"op": "sphere", "radius": 0.5, "name": "torso"},
        "skeleton": {"bones": [{"name": "spine", "head": [0, 0, 0], "tail": [0, 0.5, 0], "parts": ["torso"]}]},
        "children": [{"name": "saddle", "attach": "chest", "shape": {"op": "box", "size": [0.2, 0.1, 0.2]}}]
    }]});
    let e = core::parse_scene(&doc.to_string()).err().unwrap().to_string();
    assert!(e.contains("body/saddle: attach: the parent has no bone \"chest\" (bones: [\"spine\"])"), "{e}");
}

/// Two capsules on two bones; `extra` goes into the skeleton.
fn arm(size: f32, extra: Value) -> Value {
    let mut sk = json!({"bones": [
        {"name": "upper", "head": [0, 0, 0], "tail": [0, size, 0], "parts": ["upper"]},
        {"name": "lower", "parent": "upper", "head": [0, size, 0], "tail": [0, 2.0 * size, 0], "parts": ["lower"]}
    ], "poses": {"bent": {"lower": {"rotate": [70, 0, 0]}}}});
    for (k, v) in extra.as_object().unwrap() {
        sk[k] = v.clone();
    }
    json!({"version": 2, "settings": {"voxelSize": 0.02 * size}, "objects": [{
        "name": "arm",
        "shape": {"op": "union", "smooth": 0.1 * size, "children": [
            {"op": "capsule", "from": [0, 0, 0], "to": [0, size, 0], "radius": 0.2 * size, "name": "upper"},
            {"op": "capsule", "from": [0, size, 0], "to": [0, 2.0 * size, 0], "radius": 0.17 * size, "name": "lower"}
        ]},
        "skeleton": sk
    }]})
}

/// Changing only the weights (smoothing, a little more blend, a pose) keeps
/// the mesh made before and works out the weights again; a blend so small
/// the kept mesh would bend coarsely makes it again.
#[test]
fn a_weights_only_change_keeps_the_mesh() {
    // A size of its own (one of 100,000), so no kept mesh from another test or
    // an earlier run is found: the last build below keeps the mesh made for the
    // hard joint under the same key, and a later run starting from it failed.
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let size = 1.0 + ((nanos ^ std::process::id().wrapping_mul(2_654_435_761)) % 100_000) as f32 * 1e-6;
    let first = build(&parse(&arm(size, json!({"blend": 0.3 * size}))));
    let again = build(&parse(&arm(size, json!({"blend": 0.31 * size, "smooth": 3}))));
    assert_eq!(first[0].mesh.positions, again[0].mesh.positions, "the mesh was made again");
    let (r1, r2) = (first[0].rig.as_ref().unwrap(), again[0].rig.as_ref().unwrap());
    assert_eq!(r2.smooth, 3);
    assert_ne!(r1.weights, r2.weights, "the weights were not worked out again");
    // A hard joint: the kept mesh's rings across the joint are too few.
    let hard = build(&parse(&arm(size, json!({"blend": 0.01 * size}))));
    assert_ne!(first[0].mesh.positions, hard[0].mesh.positions, "kept a mesh too coarse for the weights");
}

/// Vertices outside every part whose weights jump between neighbors are
/// warned about with the bones that pull there.
#[test]
fn a_weight_jump_names_its_bones() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [{
        "name": "wing",
        "shape": {"op": "union", "children": [
            {"op": "capsule", "from": [0, 0, 0], "to": [1, 0, 0.3], "radius": 0.03, "name": "f1"},
            {"op": "capsule", "from": [0, 0, 0], "to": [0.8, 0, -0.6], "radius": 0.03, "name": "f2"},
            {"op": "transform", "translate": [0.5, 0, -0.1], "child": {"op": "box", "size": [1.4, 0.02, 1.2]}}
        ]},
        "skeleton": {"bones": [
            {"name": "f1", "head": [0, 0, 0], "tail": [1, 0, 0.3], "parts": ["f1"], "blend": 0.3},
            {"name": "f2", "head": [0, 0, 0], "tail": [0.8, 0, -0.6], "parts": ["f2"], "blend": 0.3}
        ]}
    }]});
    let r = report(&parse(&doc));
    let w = r["objects"][0]["warnings"].to_string();
    assert!(w.contains("weights jump"), "{w}");
    assert!(w.contains(r#"the bones pulling there: \"f1\" and \"f2\" ("#), "{w}");
}

/// In a pose, the shape `check` and placing see follows the skinned mesh
/// near a joint (each bone's piece in slices moved by the skin's weights
/// there), and keeps the smooth join between the parts.
#[test]
fn a_posed_shape_follows_the_skin_at_a_joint() {
    let doc = arm(1.0, json!({"blend": 0.4}));
    let s = parse(&doc);
    let b = build(&s);
    let rig = b[0].rig.as_ref().unwrap();
    let m = &b[0].mesh;
    let (posed, _) = core::rig::skin(&m.positions, &m.normals, &rig.joints, &rig.weights, &rig.skin_matrices(Some("bent")));
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let mut ps = s.clone();
    assert!(core::pose::pose_scene(&mut ps, &mats, "bent").unwrap());
    let world = core::sdf::compile_world(&ps, &mats, None).unwrap();
    // How far the posed mesh's vertices are from the posed shape's surface,
    // near the joint (within half a bone of it).
    let joint = Vec3::new(0.0, 1.0, 0.0);
    let off: Vec<f32> = posed.iter().filter(|p| p.distance(joint) < 0.5).map(|&p| world.dist(p).abs()).collect();
    assert!(off.len() > 50, "{}", off.len());
    let mean = off.iter().sum::<f32>() / off.len() as f32;
    let worst = off.iter().copied().fold(0.0f32, f32::max);
    // (Moved stiffly, each part by its own bone: 3.3 cm on average, 15 cm
    // at worst; as the skin moves: 1.6 cm and 3.7 cm.)
    assert!(mean < 0.022 && worst < 0.06, "mean {mean}, worst {worst}");
}
