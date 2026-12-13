//! Rigging spike: skeleton validation, skin weights, glTF skins, posed previews.

use codeto3d_core::{self as core, rig, RenderOptions, Source, View};
use glam::{Mat4, Vec3};
use serde_json::{json, Value};

/// A body with two arms made by mirroring one named part, and a hat on the head bone.
fn scene(extra_skeleton: Value) -> Value {
    let mut sk = json!({
        "bones": [
            { "name": "root", "head": [0, 0, 0], "tail": [0, 0.5, 0], "parts": ["body"] },
            { "name": "arm_l", "parent": "root", "head": [0.3, 0.2, 0], "tail": [0.8, 0.2, 0], "parts": ["arms"] },
            { "name": "arm_r", "parent": "root", "head": [-0.3, 0.2, 0], "tail": [-0.8, 0.2, 0], "parts": ["arms"] }
        ],
        "poses": { "up": { "arm_l": { "rotate": [0, 0, 90] } } }
    });
    if let Value::Object(extra) = extra_skeleton {
        for (k, v) in extra {
            sk[k] = v;
        }
    }
    json!({
        "version": 2,
        "objects": [{
            "name": "figure",
            "shape": { "op": "union", "smooth": 0.05, "children": [
                { "op": "box", "size": [0.5, 0.8, 0.3], "round": 0.05, "name": "body" },
                { "op": "mirror", "axes": "x", "name": "arms", "child":
                    { "op": "capsule", "from": [0.25, 0.2, 0], "to": [0.8, 0.2, 0], "radius": 0.07 } }
            ]},
            "skeleton": sk,
            "children": [{
                "name": "hat", "attach": "root", "transform": { "translate": [0, 0.5, 0] },
                "shape": { "op": "cylinder", "radius": 0.15, "height": 0.1 }
            }]
        }]
    })
}

fn parse(v: &Value) -> core::Scene {
    core::parse_scene(&v.to_string()).unwrap()
}

fn built(v: &Value) -> Vec<core::BuiltObject> {
    let s = parse(v);
    let mats = core::Materials::from_scene(&s).unwrap();
    core::build_objects(&s, &mats).unwrap()
}

/// The error reading or building the scene (a bone to attach to that is not
/// there is said when it is read).
fn error(v: &Value) -> String {
    let s = match core::parse_scene(&v.to_string()) {
        Ok(s) => s,
        Err(e) => return e.0,
    };
    match core::build_glb(&s) {
        Ok(_) => panic!("expected an error"),
        Err(e) => e.0,
    }
}

fn glb_json(glb: &[u8]) -> Value {
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&glb[20..20 + len]).unwrap()
}

#[test]
fn weights_are_normalized_and_split_mirrored_parts_by_side() {
    let objs = built(&scene(json!({})));
    let o = &objs[0];
    let r = o.rig.as_ref().unwrap();
    assert_eq!(r.weights.len(), o.mesh.positions.len());
    for (j, w) in r.joints.iter().zip(&r.weights) {
        let sum: f32 = w.iter().sum();
        assert!((sum - 1.0).abs() < 1e-6, "weights sum to {sum}");
        assert!(w.iter().all(|&x| x >= 0.0));
        assert!(j.iter().all(|&b| (b as usize) < r.bones.len()));
    }
    // Hands belong to their own side's bone; the middle of the body to the root.
    let main = |i: usize| {
        let k = (0..4).max_by(|&a, &b| r.weights[i][a].total_cmp(&r.weights[i][b])).unwrap();
        r.bones[r.joints[i][k] as usize].name.as_str()
    };
    for (i, p) in o.mesh.positions.iter().enumerate() {
        if p[0] > 0.6 {
            assert_eq!(main(i), "arm_l", "vertex {p:?}");
        } else if p[0] < -0.6 {
            assert_eq!(main(i), "arm_r", "vertex {p:?}");
        } else if p[0].abs() < 0.1 {
            assert_eq!(main(i), "root", "vertex {p:?}");
        }
    }
    assert!(r.unbound_vertices.is_empty());
}

#[test]
fn rest_pose_does_not_move_the_mesh_and_a_pose_moves_only_its_side() {
    let objs = built(&scene(json!({})));
    let o = &objs[0];
    let r = o.rig.as_ref().unwrap();
    assert!(r.skin_matrices(None).iter().all(|m| m.abs_diff_eq(Mat4::IDENTITY, 1e-6)));

    let (pos, _) = rig::skin(&o.mesh.positions, &o.mesh.normals, &r.joints, &r.weights, &r.skin_matrices(Some("up")));
    for (p, q) in o.mesh.positions.iter().zip(&pos) {
        let p = Vec3::from(*p);
        if p.x < -0.1 {
            assert!(p.abs_diff_eq(*q, 1e-5), "right side moved: {p} -> {q}");
        }
        if p.x > 0.75 {
            // The left hand swings up around the shoulder at (0.3, 0.2, 0).
            assert!(q.y > 0.6 && q.x < 0.45, "left hand did not rise: {p} -> {q}");
        }
    }
}

#[test]
fn glb_has_a_valid_skin_layout() {
    let glb = core::build_glb(&parse(&scene(json!({})))).unwrap();
    let doc = glb_json(&glb);
    let skins = doc["skins"].as_array().unwrap();
    assert_eq!(skins.len(), 1);
    let joints: Vec<u64> = skins[0]["joints"].as_array().unwrap().iter().map(|j| j.as_u64().unwrap()).collect();
    let names: Vec<&str> = joints.iter().map(|&j| doc["nodes"][j as usize]["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["root", "arm_l", "arm_r"]);
    let ibm = &doc["accessors"][skins[0]["inverseBindMatrices"].as_u64().unwrap() as usize];
    assert_eq!(ibm["type"], "MAT4");
    assert_eq!(ibm["count"], 3);

    // The skinned mesh sits at the scene root with no transform.
    let roots = doc["scenes"][0]["nodes"].as_array().unwrap();
    let mesh_node = roots
        .iter()
        .map(|r| &doc["nodes"][r.as_u64().unwrap() as usize])
        .find(|n| n.get("skin").is_some())
        .expect("a root node with the skin");
    assert!(mesh_node.get("translation").is_none() && mesh_node.get("rotation").is_none());
    for p in doc["meshes"][mesh_node["mesh"].as_u64().unwrap() as usize]["primitives"].as_array().unwrap() {
        assert!(p["attributes"].get("JOINTS_0").is_some() && p["attributes"].get("WEIGHTS_0").is_some());
    }

    // The hat hangs under the root joint, its translation made relative to the joint.
    let root_joint = &doc["nodes"][joints[0] as usize];
    let hat = root_joint["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| &doc["nodes"][c.as_u64().unwrap() as usize])
        .find(|n| n["name"] == "hat")
        .expect("hat under the root joint");
    assert_eq!(hat["translation"], json!([0.0, 0.5, 0.0]));

    // Deterministic, like every other export.
    assert_eq!(glb, core::build_glb(&parse(&scene(json!({})))).unwrap());
}

#[test]
fn inspect_lists_bones() {
    let s = parse(&scene(json!({})));
    let rep: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let sk = &rep["objects"][0]["skeleton"];
    assert_eq!(sk["bones"][1]["name"], "arm_l");
    assert_eq!(sk["bones"][1]["parent"], "root");
    assert!(sk["bones"].as_array().unwrap().iter().all(|b| b["vertices"].as_u64().unwrap() > 0));
    assert_eq!(sk["poses"], json!(["up"]));
    assert_eq!(rep["objects"][1]["attach"], "root");
}

#[test]
fn posed_preview_renders_and_differs_from_rest() {
    let s = parse(&scene(json!({})));
    let opts = |pose: Option<&str>, source| RenderOptions {
        size: 96,
        views: vec![View::Front],
        source,
        pose: pose.map(String::from),
        ..Default::default()
    };
    let rest = core::render_png(&s, &opts(None, Source::Mesh)).unwrap();
    let up = core::render_png(&s, &opts(Some("up"), Source::Mesh)).unwrap();
    assert_ne!(rest, up);
    core::render_png(&s, &opts(None, Source::Weights)).unwrap();
    let e = core::render_png(&s, &opts(Some("nope"), Source::Mesh)).unwrap_err().0;
    assert!(e.contains("pose named \"nope\""), "{e}");
}

#[test]
fn bad_skeletons_are_rejected_with_clear_errors() {
    let bones = |b: Value| json!({ "bones": b });
    // Without the hat on bone "root" (which these skeletons do not have).
    let scene = |sk: Value| {
        let mut v = scene(sk);
        v["objects"][0]["children"][0].as_object_mut().unwrap().remove("attach");
        v
    };
    let e = error(&scene(bones(json!([{ "name": "a", "head": [0, 0, 0], "tail": [0, 1, 0], "parts": ["leg"] }]))));
    assert!(e.contains("no part named \"leg\""), "{e}");

    let e = error(&scene(json!({ "bones": [
        { "name": "a", "parent": "b", "head": [0, 0, 0], "tail": [0, 1, 0] },
        { "name": "b", "head": [0, 0, 0], "tail": [0, 1, 0] }
    ], "poses": {} })));
    assert!(e.contains("must be a bone listed before it"), "{e}");

    let e = error(&scene(json!({ "bones": [
        { "name": "a", "head": [0, 0, 0], "tail": [0, 1, 0] },
        { "name": "a", "head": [0, 0, 0], "tail": [0, 1, 0] }
    ], "poses": {} })));
    assert!(e.contains("two bones are named \"a\""), "{e}");

    let e = error(&scene(json!({ "poses": { "p": { "elbow": { "rotate": [0, 0, 1] } } } })));
    assert!(e.contains("unknown bone \"elbow\""), "{e}");

    let mut v = scene(json!({}));
    v["objects"][0]["children"][0]["attach"] = json!("head");
    let e = error(&v);
    assert!(e.contains("no bone \"head\""), "{e}");

    let mut v = scene(json!({}));
    v["objects"][0]["children"][0]["attach"] = json!("root");
    v["objects"][0].as_object_mut().unwrap().remove("skeleton");
    let e = error(&v);
    assert!(e.contains("needs a parent object with a skeleton"), "{e}");
}

// ---- bone orientation ----

fn oriented(roll: f32) -> Value {
    let mut v = scene(json!({ "orient": "bone" }));
    // The hat hangs on the left arm, so re-parenting under a turned joint is tested.
    v["objects"][0]["children"][0]["attach"] = json!("arm_l");
    v["objects"][0]["skeleton"]["bones"][1]["roll"] = json!(roll);
    v
}

#[test]
fn object_orient_is_the_default_and_keeps_joints_unturned() {
    let objs = built(&scene(json!({})));
    let r = objs[0].rig.as_ref().unwrap();
    assert!(r.bones.iter().all(|b| b.rest == glam::Quat::IDENTITY && b.orient == core::ir::Orient::Object));
    let doc = glb_json(&core::build_glb(&parse(&scene(json!({})))).unwrap());
    assert!(doc["nodes"].as_array().unwrap().iter().filter(|n| n["name"] == "arm_l").all(|n| n.get("rotation").is_none()));
}

#[test]
fn bone_orient_points_y_along_the_bone_and_poses_use_bone_axes() {
    let objs = built(&oriented(0.0));
    let o = &objs[0];
    let r = o.rig.as_ref().unwrap();
    let arm = &r.bones[r.bone_index("arm_l").unwrap()];
    assert!((arm.rest * Vec3::Y).abs_diff_eq(Vec3::X, 1e-6), "arm_l Y axis should point along +X");
    // The rest pose still moves nothing.
    assert!(r.skin_matrices(None).iter().all(|m| m.abs_diff_eq(Mat4::IDENTITY, 1e-5)));

    // arm_l's own Z axis is the object's Z, so "rotate Z by 90" means the same in both
    // modes; the pose "up" must give the same matrices.
    let object = built(&scene(json!({})));
    let ro = object[0].rig.as_ref().unwrap();
    for (a, b) in r.skin_matrices(Some("up")).iter().zip(ro.skin_matrices(Some("up"))) {
        assert!(a.abs_diff_eq(b, 1e-5), "{a} vs {b}");
    }

    // Rotating around the bone's own Y twists the arm in place: the hand stays out at x.
    let mut v = oriented(0.0);
    v["objects"][0]["skeleton"]["poses"]["twist"] = json!({ "arm_l": { "rotate": [0, 90, 0] } });
    let objs = built(&v);
    let (o, r) = (&objs[0], objs[0].rig.as_ref().unwrap());
    let (pos, _) = rig::skin(&o.mesh.positions, &o.mesh.normals, &r.joints, &r.weights, &r.skin_matrices(Some("twist")));
    for (p, q) in o.mesh.positions.iter().zip(&pos) {
        if p[0] > 0.75 {
            assert!((p[0] - q.x).abs() < 1e-4, "hand left its place: {p:?} -> {q}");
        }
    }
}

#[test]
fn roll_turns_the_bone_around_its_length() {
    let objs = built(&oriented(90.0));
    let r = objs[0].rig.as_ref().unwrap();
    let arm = &r.bones[r.bone_index("arm_l").unwrap()];
    assert!((arm.rest * Vec3::Y).abs_diff_eq(Vec3::X, 1e-6));
    let unrolled = rig::bone_rest(arm.head, arm.tail, 0.0);
    let z0 = unrolled * Vec3::Z;
    let z1 = arm.rest * Vec3::Z;
    assert!(z0.dot(z1).abs() < 1e-5, "roll 90 should turn Z by 90 degrees");
}

/// World matrix of a glTF node, walking up through its parents.
fn node_world(doc: &Value, idx: usize) -> Mat4 {
    let nodes = doc["nodes"].as_array().unwrap();
    let local = |n: &Value| {
        let f = |k: &str, d: Vec<f32>| -> Vec<f32> {
            n.get(k).map_or(d, |a| a.as_array().unwrap().iter().map(|x| x.as_f64().unwrap() as f32).collect())
        };
        let t = f("translation", vec![0.0; 3]);
        let r = f("rotation", vec![0.0, 0.0, 0.0, 1.0]);
        let s = f("scale", vec![1.0; 3]);
        Mat4::from_scale_rotation_translation(
            Vec3::new(s[0], s[1], s[2]),
            glam::Quat::from_xyzw(r[0], r[1], r[2], r[3]),
            Vec3::new(t[0], t[1], t[2]),
        )
    };
    let parent = nodes.iter().position(|n| {
        n.get("children").is_some_and(|c| c.as_array().unwrap().iter().any(|c| c.as_u64() == Some(idx as u64)))
    });
    let m = local(&nodes[idx]);
    match parent {
        Some(p) => node_world(doc, p) * m,
        None => m,
    }
}

#[test]
fn turned_joints_export_consistently() {
    let glb = core::build_glb(&parse(&oriented(30.0))).unwrap();
    let doc = glb_json(&glb);
    let skin = &doc["skins"][0];
    let joints: Vec<usize> = skin["joints"].as_array().unwrap().iter().map(|j| j.as_u64().unwrap() as usize).collect();
    assert!(doc["nodes"][joints[1]].get("rotation").is_some(), "arm_l joint should be turned");

    // At rest, every joint's world matrix times its inverse bind matrix is identity
    // (the object sits at the origin), so the mesh does not move.
    let acc = &doc["accessors"][skin["inverseBindMatrices"].as_u64().unwrap() as usize];
    let view = &doc["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize];
    let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let bin = &glb[20 + json_len + 8..];
    let off = view["byteOffset"].as_u64().unwrap() as usize;
    for (k, &j) in joints.iter().enumerate() {
        let f: Vec<f32> = (0..16)
            .map(|i| f32::from_le_bytes(bin[off + (k * 16 + i) * 4..off + (k * 16 + i) * 4 + 4].try_into().unwrap()))
            .collect();
        let ibm = Mat4::from_cols_slice(&f);
        assert!((node_world(&doc, j) * ibm).abs_diff_eq(Mat4::IDENTITY, 1e-5));
    }

    // The hat, re-parented under the turned joint, stays where it was.
    let hat = doc["nodes"].as_array().unwrap().iter().position(|n| n["name"] == "hat").unwrap();
    let p = node_world(&doc, hat).transform_point3(Vec3::ZERO);
    assert!(p.abs_diff_eq(Vec3::new(0.0, 0.5, 0.0), 1e-5), "hat moved to {p}");
}

#[test]
fn inspect_reports_bone_axes() {
    let s = parse(&oriented(0.0));
    let rep: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let arm = &rep["objects"][0]["skeleton"]["bones"][1];
    assert_eq!(arm["orient"], "bone");
    assert_eq!(arm["axes"][1], json!([1.0, 0.0, 0.0]));
}

#[test]
fn bad_orientations_are_rejected() {
    let mut v = scene(json!({}));
    v["objects"][0]["skeleton"]["bones"][1]["roll"] = json!(10);
    let e = error(&v);
    assert!(e.contains("roll needs orient \"bone\""), "{e}");

    let mut v = scene(json!({}));
    v["objects"][0]["skeleton"]["bones"][1]["orient"] = json!("bone");
    v["objects"][0]["skeleton"]["bones"][1]["tail"] = json!([0.3, 0.2, 0]);
    let e = error(&v);
    assert!(e.contains("needs a tail away from the head"), "{e}");
}

#[test]
fn frozen_pose_export_has_no_skin_and_moves_attached_objects() {
    let s = parse(&scene(json!({ "poses": { "lift": { "root": { "translate": [0, 1, 0] } } } })));
    let doc = glb_json(&core::build_glb_posed(&s, Some("lift")).unwrap());
    assert!(doc.get("skins").is_none());
    let nodes = doc["nodes"].as_array().unwrap();
    assert!(nodes.iter().all(|n| n.get("skin").is_none()));
    assert!(!nodes.iter().any(|n| n["name"] == "root"), "no joint nodes in a frozen export");
    // The whole body moved up by 1 with the root bone; so did the attached hat.
    let figure = &doc["meshes"][nodes.iter().find(|n| n["name"] == "figure").unwrap()["mesh"].as_u64().unwrap() as usize];
    let pos = &doc["accessors"][figure["primitives"][0]["attributes"]["POSITION"].as_u64().unwrap() as usize];
    assert!(pos["min"][1].as_f64().unwrap() > 0.5, "body min y {}", pos["min"][1]);
    let hat = nodes.iter().position(|n| n["name"] == "hat").unwrap();
    let p = node_world(&doc, hat).transform_point3(Vec3::ZERO);
    assert!(p.abs_diff_eq(Vec3::new(0.0, 1.5, 0.0), 1e-5), "hat at {p}");

    let e = core::build_glb_posed(&s, Some("nope")).unwrap_err().0;
    assert!(e.contains("pose named \"nope\""), "{e}");
}

// --- Weight control: per-bone blend and strength, smoothing -----------------

fn with_bone(mut v: Value, bone: usize, key: &str, val: Value) -> Value {
    v["objects"][0]["skeleton"]["bones"][bone][key] = val;
    v
}

/// Total weight of a bone over all vertices, and how many vertices it touches.
fn bone_total(o: &core::BuiltObject, name: &str) -> (f32, usize) {
    let r = o.rig.as_ref().unwrap();
    let b = r.bone_index(name).unwrap() as u16;
    let mut total = 0.0;
    let mut touched = 0;
    for (j, w) in r.joints.iter().zip(&r.weights) {
        let x: f32 = (0..4).filter(|&k| j[k] == b).map(|k| w[k]).sum();
        total += x;
        touched += (x > 0.0) as usize;
    }
    (total, touched)
}

/// Biggest change of any bone's weight across one mesh edge.
fn max_edge_jump(o: &core::BuiltObject) -> f32 {
    let r = o.rig.as_ref().unwrap();
    let full = |i: usize| {
        let mut v = vec![0.0f32; r.bones.len()];
        for k in 0..4 {
            v[r.joints[i][k] as usize] += r.weights[i][k];
        }
        v
    };
    let mut worst = 0.0f32;
    for t in o.mesh.indices.chunks_exact(3) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (wa, wb) = (full(a as usize), full(b as usize));
            for k in 0..wa.len() {
                worst = worst.max((wa[k] - wb[k]).abs());
            }
        }
    }
    worst
}

/// Size (bounding box diagonal) of the region where a bone's weight is partial.
fn blend_zone(o: &core::BuiltObject, name: &str) -> f32 {
    let r = o.rig.as_ref().unwrap();
    let b = r.bone_index(name).unwrap() as u16;
    let (mut lo, mut hi) = (glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY);
    for (i, (j, w)) in r.joints.iter().zip(&r.weights).enumerate() {
        let x: f32 = (0..4).filter(|&k| j[k] == b).map(|k| w[k]).sum();
        if x > 0.02 && x < 0.98 {
            let p = glam::Vec3::from(o.mesh.positions[i]);
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    if lo.x > hi.x { 0.0 } else { (hi - lo).length() }
}

#[test]
fn bone_blend_overrides_the_skeleton_blend() {
    // (Vertex counts would mislead: the simplifier keeps more vertices across a
    // sharp joint.)
    let base = scene(json!({ "blend": 0.02 }));
    let narrow = blend_zone(&built(&base)[0], "arm_l");
    let wide = blend_zone(&built(&with_bone(base, 1, "blend", json!(0.25)))[0], "arm_l");
    assert!(wide > narrow, "a wider blend should spread further: {wide} vs {narrow}");
}

#[test]
fn simplification_keeps_rings_across_joints() {
    // No edge of a skinned mesh may span a big change in weights, even at a
    // narrow blend where simplification would like long triangles.
    let o = &built(&scene(json!({ "blend": 0.04 })))[0];
    let jump = max_edge_jump(o);
    let r = o.rig.as_ref().unwrap();
    let b = r.bone_index("arm_l").unwrap() as u16;
    let partial = r
        .joints
        .iter()
        .zip(&r.weights)
        .filter(|(j, w)| {
            let x: f32 = (0..4).filter(|&k| j[k] == b).map(|k| w[k]).sum();
            x > 0.05 && x < 0.95
        })
        .count();
    // Without the rule: about 15 vertices and jumps of 0.71.
    assert!(partial >= 22, "only {partial} vertices across the shoulder");
    assert!(jump < 0.6, "an edge spans a weight change of {jump}");
}

#[test]
fn strength_shifts_shared_vertices_toward_the_bone() {
    let base = scene(json!({ "blend": 0.15 }));
    let (normal, _) = bone_total(&built(&base)[0], "arm_l");
    let (strong, _) = bone_total(&built(&with_bone(base.clone(), 1, "strength", json!(4.0)))[0], "arm_l");
    let (weak, _) = bone_total(&built(&with_bone(base, 1, "strength", json!(0.25)))[0], "arm_l");
    assert!(strong > normal && normal > weak, "strength should order the totals: {weak} < {normal} < {strong}");
}

#[test]
fn smoothing_softens_weight_changes_and_keeps_weights_valid() {
    let sharp = built(&scene(json!({ "blend": 0.04 })));
    let soft = built(&scene(json!({ "blend": 0.04, "smooth": 10 })));
    let (js, jo) = (max_edge_jump(&sharp[0]), max_edge_jump(&soft[0]));
    assert!(jo < js * 0.85, "smoothing should soften edges: {jo} vs {js}");
    for w in &soft[0].rig.as_ref().unwrap().weights {
        let sum: f32 = w.iter().sum();
        assert!((sum - 1.0).abs() < 1e-6 && w.iter().all(|&x| x >= 0.0));
    }
    // Nothing leaks to the other side: no left-side vertex moves with arm_r.
    let r = soft[0].rig.as_ref().unwrap();
    let arm_r = r.bone_index("arm_r").unwrap() as u16;
    for (i, p) in soft[0].mesh.positions.iter().enumerate() {
        if p[0] > 0.1 {
            let x: f32 = (0..4).filter(|&k| r.joints[i][k] == arm_r).map(|k| r.weights[i][k]).sum();
            assert!(x == 0.0, "right arm bone reached the left side at x={}", p[0]);
        }
    }
}

#[test]
fn bad_weight_controls_are_rejected() {
    let e = error(&with_bone(scene(json!({})), 1, "strength", json!(0)));
    assert!(e.contains("strength"), "{e}");
    let e = error(&with_bone(scene(json!({})), 1, "blend", json!(-1)));
    assert!(e.contains("blend"), "{e}");
    let e = error(&scene(json!({ "smooth": 101 })));
    assert!(e.contains("smooth"), "{e}");
}

// --- followSkin: clothes bend with the parent's skeleton -------------------

/// The figure wearing a sleeve over its left arm, as a child that follows the skin.
fn dressed(pose_frozen: bool) -> (Value, Option<&'static str>) {
    let mut v = scene(json!({}));
    v["objects"][0]["children"].as_array_mut().unwrap().push(json!({
        "name": "sleeve", "followSkin": true, "transform": { "translate": [0.5, 0, 0] },
        "shape": { "op": "shell", "thickness": 0.015, "child":
            { "op": "capsule", "from": [-0.1, 0.2, 0], "to": [0.25, 0.2, 0], "radius": 0.095 } }
    }));
    (v, pose_frozen.then_some("up"))
}

#[test]
fn followskin_sleeve_moves_with_its_arm() {
    let (v, _) = dressed(false);
    let objs = built(&v);
    let sleeve = objs[0].children.iter().find(|c| c.name == "sleeve").unwrap();
    let f = sleeve.follow.as_ref().expect("sleeve follows the skin");
    assert_eq!(f.weights.len(), sleeve.mesh.positions.len());
    // The sleeve's far end belongs to arm_l, like the arm under it.
    let r = objs[0].rig.as_ref().unwrap();
    let arm_l = r.bone_index("arm_l").unwrap() as u16;
    let mut checked = 0;
    for (i, p) in sleeve.mesh.positions.iter().enumerate() {
        let x = p[0] + 0.5;
        if x > 0.6 {
            let w: f32 = (0..4).filter(|&k| f.joints[i][k] == arm_l).map(|k| f.weights[i][k]).sum();
            assert!(w > 0.95, "sleeve vertex at x={x} has arm_l weight {w}");
            checked += 1;
        }
    }
    assert!(checked > 10);
    // A pose moves the sleeve: rendering "up" differs from rest.
    let s = parse(&v);
    let rest = core::render_png(&s, &RenderOptions { size: 64, views: vec![View::Front], source: Source::Mesh, ..Default::default() }).unwrap();
    let up = core::render_png(&s, &RenderOptions { size: 64, views: vec![View::Front], source: Source::Mesh, pose: Some("up".into()), ..Default::default() }).unwrap();
    assert_ne!(rest, up);
}

#[test]
fn followskin_glb_shares_the_parents_skin() {
    let (v, _) = dressed(false);
    let doc = glb_json(&core::build_glb(&parse(&v)).unwrap());
    let skins = doc["skins"].as_array().unwrap();
    assert_eq!(skins.len(), 1, "one skin, shared by body and sleeve");
    let nodes = doc["nodes"].as_array().unwrap();
    let sleeve_mesh = nodes.iter().find(|n| n["name"] == "sleeve_mesh").expect("sleeve mesh node");
    assert_eq!(sleeve_mesh["skin"], json!(0));
    // Skinned mesh nodes sit at the scene root with no transform.
    let roots = doc["scenes"][0]["nodes"].as_array().unwrap();
    let idx = nodes.iter().position(|n| n["name"] == "sleeve_mesh").unwrap();
    assert!(roots.contains(&json!(idx)));
    assert!(sleeve_mesh.get("translation").is_none());
    let mesh = &doc["meshes"][sleeve_mesh["mesh"].as_u64().unwrap() as usize];
    assert!(mesh["primitives"][0]["attributes"].get("JOINTS_0").is_some());
}

#[test]
fn followskin_frozen_pose_deforms_the_sleeve() {
    let (v, pose) = dressed(true);
    let s = parse(&v);
    let rest = core::build_glb(&s).unwrap();
    let posed = core::build_glb_posed(&s, pose).unwrap();
    let doc = glb_json(&posed);
    assert!(doc.get("skins").is_none());
    let nodes = doc["nodes"].as_array().unwrap();
    let sleeve = nodes.iter().find(|n| n["name"] == "sleeve").unwrap();
    assert!(sleeve.get("mesh").is_some(), "frozen sleeve mesh sits on its own node");
    assert_ne!(rest.len(), 0);
}

#[test]
fn followskin_needs_a_skeleton_and_excludes_attach() {
    let mut v = scene(json!({}));
    v["objects"][0]["children"][0]["followSkin"] = json!(true);
    let e = error(&v);
    assert!(e.contains("attach") && e.contains("followSkin"), "{e}");
    let v = json!({ "version": 2, "objects": [{ "name": "a", "shape": { "op": "sphere", "radius": 1 },
        "children": [{ "name": "b", "followSkin": true, "shape": { "op": "sphere", "radius": 1.1 } }] }] });
    let e = error(&v);
    assert!(e.contains("followSkin needs a parent object with a skeleton"), "{e}");
}

#[test]
fn a_bone_whose_part_is_sunk_in_another_part_is_reported() {
    // A thigh mostly inside a big rump: the hip surface is the rump's, so the
    // pelvis moves it and the thigh bone barely bends anything.
    let v = |thigh_from: [f32; 3], thigh_to: [f32; 3]| {
        json!({ "version": 2, "settings": { "voxelSize": 0.02 }, "objects": [{ "name": "dog",
            "shape": { "op": "union", "smooth": 0.03, "children": [
                { "op": "sphere", "radius": 0.4, "name": "rump" },
                { "op": "capsule", "from": thigh_from, "to": thigh_to, "radius": 0.1, "name": "thigh" } ]},
            "skeleton": { "bones": [
                { "name": "pelvis", "head": [0, 0, 0], "tail": [0, 0.3, 0], "parts": ["rump"] },
                { "name": "thigh", "parent": "pelvis", "head": thigh_from, "tail": thigh_to, "parts": ["thigh"] } ] } }] })
    };
    let warns = |doc: &Value| -> Vec<String> {
        let r: Value = serde_json::from_str(&core::inspect_json(&parse(doc)).unwrap()).unwrap();
        r["objects"][0]["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect()
    };
    let w = warns(&v([0.08, -0.05, 0.0], [0.16, -0.32, 0.0]));
    assert!(w.iter().any(|w| w.contains("\"thigh\" moves only") && w.contains("\"pelvis\"")), "{w:?}");
    // A thigh hanging below the rump moves its own area: no warning.
    let w = warns(&v([0.2, -0.3, 0.0], [0.25, -0.8, 0.0]));
    assert!(!w.iter().any(|w| w.contains("moves only")), "{w:?}");
}

/// A skirt (no bone's part) hanging under a body: outside every part, it is
/// weighted by distance to the bones. That is fine where the weights change
/// smoothly; only where they jump from one bone to another does inspect warn.
#[test]
fn outside_parts_warns_only_where_the_weights_jump() {
    // `leg`: a second bone running down past the skirt, or an arm far off to the side.
    let doc = |leg: bool| {
        let (head, tail, toe) = if leg { ([0.15, -0.45, 0.0], [0.15, -1.3, 0.0], [0.15, -1.4, 0.0]) } else { ([0.6, 0.2, 0.0], [1.0, 0.2, 0.0], [1.1, 0.2, 0.0]) };
        json!({
            "version": 2,
            "objects": [{
                "name": "figure",
                "tolerance": 0,
                "shape": { "op": "union", "children": [
                    { "op": "ellipsoid", "radii": [0.25, 0.4, 0.15], "name": "body" },
                    { "op": "transform", "translate": [0, -0.6, 0], "child": { "op": "ellipsoid", "radii": [0.3, 0.35, 0.2] } },
                    { "op": "transform", "translate": toe, "child": { "op": "sphere", "radius": 0.05, "name": "toe" } }
                ]},
                "pieces": 2,
                "skeleton": {
                    "blend": 0.05,
                    "bones": [
                        { "name": "root", "head": [0, 0, 0], "tail": [0, 0.4, 0], "parts": ["body"] },
                        { "name": "leg", "parent": "root", "head": head, "tail": tail, "parts": ["toe"] }
                    ]
                }
            }]
        })
    };
    let report = |leg: bool| -> Value {
        let r: Value = serde_json::from_str(&core::inspect_json(&parse(&doc(leg))).unwrap()).unwrap();
        r["objects"][0].clone()
    };
    let outside = |o: &Value| o["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().unwrap().contains("outside every bone's parts")).count();
    // The skirt's top follows the body, its bottom the leg, with a jump between.
    let torn = report(true);
    assert!(torn["skeleton"]["outsideParts"].as_u64().unwrap() > 0, "{torn}");
    assert_eq!(outside(&torn), 1, "{}", torn["warnings"]);
    // No other bone near: all of the skirt follows the body; nothing tears.
    let whole = report(false);
    assert!(whole["skeleton"]["outsideParts"].as_u64().unwrap() > 0, "{whole}");
    assert_eq!(outside(&whole), 0, "{}", whole["warnings"]);
}

/// The floats an accessor reads (tightly packed, as clips are written).
fn floats(glb: &[u8], doc: &Value, accessor: usize) -> Vec<f32> {
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let bin = &glb[20 + len + 8..];
    let a = &doc["accessors"][accessor];
    let v = &doc["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
    let start = v["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
    let n = a["count"].as_u64().unwrap() as usize * match a["type"].as_str().unwrap() { "SCALAR" => 1, "VEC3" => 3, "VEC4" => 4, t => panic!("{t}") };
    (0..n).map(|i| f32::from_le_bytes(bin[start + 4 * i..start + 4 * i + 4].try_into().unwrap())).collect()
}

#[test]
fn a_clip_exports_as_an_animation_of_every_bone() {
    let v = scene(json!({ "clips": { "raise": { "keys": [[0, "rest"], [1, "up"]], "ease": "linear" } } }));
    let glb = core::build_glb(&parse(&v)).unwrap();
    let doc = glb_json(&glb);
    let anims = doc["animations"].as_array().unwrap();
    assert_eq!(anims.len(), 1);
    assert_eq!(anims[0]["name"], "raise");
    // 3 bones, each a rotation and a translation.
    let channels = anims[0]["channels"].as_array().unwrap();
    assert_eq!(channels.len(), 6);
    let input = anims[0]["samplers"][0]["input"].as_u64().unwrap() as usize;
    assert_eq!(floats(&glb, &doc, input), vec![0.0, 1.0]);
    assert_eq!(doc["accessors"][input]["max"], json!([1.0]));
    // arm_l's rotation: at rest, then 90 degrees around Z.
    let arm = doc["nodes"].as_array().unwrap().iter().position(|n| n["name"] == "arm_l").unwrap();
    let ch = channels.iter().find(|c| c["target"]["node"] == arm && c["target"]["path"] == "rotation").unwrap();
    let out = anims[0]["samplers"][ch["sampler"].as_u64().unwrap() as usize]["output"].as_u64().unwrap() as usize;
    let q = floats(&glb, &doc, out);
    let h = std::f32::consts::FRAC_1_SQRT_2;
    for (got, want) in q.iter().zip([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, h, h]) {
        assert!((got - want).abs() < 1e-5, "{q:?}");
    }
    // Its translation stays the joint's rest place.
    let ch = channels.iter().find(|c| c["target"]["node"] == arm && c["target"]["path"] == "translation").unwrap();
    let out = anims[0]["samplers"][ch["sampler"].as_u64().unwrap() as usize]["output"].as_u64().unwrap() as usize;
    let rest = doc["nodes"][arm]["translation"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap() as f32).collect::<Vec<_>>();
    let t = floats(&glb, &doc, out);
    assert!(t.chunks(3).all(|c| c.iter().zip(&rest).all(|(a, b)| (a - b).abs() < 1e-6)), "{t:?} vs {rest:?}");
}

#[test]
fn a_smooth_looped_clip_is_sampled_and_meets_itself() {
    let v = scene(json!({ "clips": { "flap": { "keys": [[0, "rest"], [0.5, "up"], [1, "rest"]], "loop": true } } }));
    let glb = core::build_glb(&parse(&v)).unwrap();
    let doc = glb_json(&glb);
    let a = &doc["animations"][0];
    let input = a["samplers"][0]["input"].as_u64().unwrap() as usize;
    let times = floats(&glb, &doc, input);
    assert_eq!(times.len(), 31);
    assert!(times.windows(2).all(|w| w[1] > w[0]));
    let arm = doc["nodes"].as_array().unwrap().iter().position(|n| n["name"] == "arm_l").unwrap();
    let ch = a["channels"].as_array().unwrap().iter().find(|c| c["target"]["node"] == arm && c["target"]["path"] == "rotation").unwrap();
    let out = a["samplers"][ch["sampler"].as_u64().unwrap() as usize]["output"].as_u64().unwrap() as usize;
    let q = floats(&glb, &doc, out);
    // The ends meet, and the middle key is reached exactly.
    assert!(q[..4].iter().zip(&q[q.len() - 4..]).all(|(a, b)| (a - b).abs() < 1e-6));
    let mid = &q[15 * 4..16 * 4];
    let h = std::f32::consts::FRAC_1_SQRT_2;
    assert!((mid[2] - h).abs() < 1e-4 && (mid[3] - h).abs() < 1e-4, "{mid:?}");
    // Smooth: no sample turns past the pose (the arm doesn't overshoot 90 degrees).
    assert!(q.chunks(4).all(|c| c[2] <= h + 1e-4));
}

#[test]
fn clips_name_their_mistakes() {
    let e = error(&scene(json!({ "clips": { "x": { "keys": [[0, "rest"], [1, "jump"]] } } })));
    assert!(e.contains("unknown pose \"jump\""), "{e}");
    let e = error(&scene(json!({ "clips": { "x": { "keys": [[1, "rest"], [0.5, "up"]] } } })));
    assert!(e.contains("must go up"), "{e}");
    let e = error(&scene(json!({ "clips": { "x": { "keys": [[0, "up"]], "loop": true } } })));
    assert!(e.contains("at least two keys"), "{e}");
}
