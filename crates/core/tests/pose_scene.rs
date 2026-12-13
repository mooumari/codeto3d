//! A scene seen in its pose: pistons aimed between two bones, ropes and check
//! in the pose, and softer bends along chains.

use codeto3d_core::{self as core, RenderOptions};
use glam::{Mat4, Vec3};
use serde_json::{json, Value};

const A: [f32; 3] = [0.0, 1.6, 0.2];
const B: [f32; 3] = [0.0, 0.5, 0.2];

/// A leg: thigh (2 m to 1 m high) and shin (1 m down to the foot), each a
/// capsule bound to its bone. Pose "kneel" turns the shin 90 degrees back.
fn leg(children: Value, pose: Option<&str>) -> Value {
    let mut settings = json!({ "voxelSize": 0.02 });
    if let Some(p) = pose {
        settings["pose"] = json!(p);
    }
    json!({
        "version": 2,
        "settings": settings,
        "objects": [{
            "name": "leg",
            "shape": { "op": "union", "children": [
                { "op": "capsule", "from": [0, 2, 0], "to": [0, 1, 0], "radius": 0.12, "name": "thigh" },
                { "op": "capsule", "from": [0, 1, 0], "to": [0, 0.15, 0], "radius": 0.1, "name": "shin" }
            ]},
            "skeleton": {
                "bones": [
                    { "name": "thigh", "head": [0, 2, 0], "tail": [0, 1, 0], "parts": ["thigh"] },
                    { "name": "shin", "parent": "thigh", "head": [0, 1, 0], "tail": [0, 0, 0], "parts": ["shin"] }
                ],
                "poses": { "kneel": { "shin": { "rotate": [90, 0, 0] } } }
            },
            "children": children
        }]
    })
}

/// The two halves of a piston from the thigh (A) to the shin (B), each modeled
/// at rest pointing at the other end.
fn piston() -> Value {
    json!([
        { "name": "cyl", "attach": "thigh", "aim": { "pivot": A, "bone": "shin", "at": B },
          "shape": { "op": "capsule", "from": A, "to": [0, 1.0, 0.2], "radius": 0.04 } },
        { "name": "rod", "attach": "shin", "aim": { "pivot": B, "bone": "thigh", "at": A },
          "shape": { "op": "capsule", "from": B, "to": [0, 1.4, 0.2], "radius": 0.02 } }
    ])
}

fn parse(v: &Value) -> core::Scene {
    core::parse_scene(&v.to_string()).unwrap()
}

fn glb_json(glb: &[u8]) -> Value {
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&glb[20..20 + len]).unwrap()
}

fn node_world(doc: &Value, idx: usize) -> Mat4 {
    let nodes = doc["nodes"].as_array().unwrap();
    let f = |n: &Value, k: &str, d: Vec<f32>| -> Vec<f32> { n.get(k).map_or(d, |a| a.as_array().unwrap().iter().map(|x| x.as_f64().unwrap() as f32).collect()) };
    let n = &nodes[idx];
    let (t, r, s) = (f(n, "translation", vec![0.0; 3]), f(n, "rotation", vec![0.0, 0.0, 0.0, 1.0]), f(n, "scale", vec![1.0; 3]));
    let m = Mat4::from_scale_rotation_translation(Vec3::new(s[0], s[1], s[2]), glam::Quat::from_xyzw(r[0], r[1], r[2], r[3]), Vec3::new(t[0], t[1], t[2]));
    match nodes.iter().position(|p| p.get("children").is_some_and(|c| c.as_array().unwrap().iter().any(|c| c.as_u64() == Some(idx as u64)))) {
        Some(p) => node_world(doc, p) * m,
        None => m,
    }
}

/// Where the kneel pose takes a point of the shin: 90 degrees around X at the knee.
fn kneeled(p: [f32; 3]) -> Vec3 {
    let knee = Vec3::new(0.0, 1.0, 0.0);
    knee + glam::Quat::from_rotation_x(90f32.to_radians()) * (Vec3::from(p) - knee)
}

fn check(s: &core::Scene, pose: Option<&str>) -> Value {
    serde_json::from_str(&core::check_json_posed(s, None, None, pose).unwrap()).unwrap()
}

#[test]
fn a_piston_between_two_bones_stays_joined_when_the_knee_bends() {
    let s = parse(&leg(piston(), None));
    let doc = glb_json(&core::build_glb_posed(&s, Some("kneel")).unwrap());
    let nodes = doc["nodes"].as_array().unwrap();
    let at = |n: &str| node_world(&doc, nodes.iter().position(|x| x["name"] == n).unwrap());
    let (cyl, rod) = (at("cyl"), at("rod"));
    let (a, b) = (Vec3::from(A), kneeled(B));
    // The cylinder stays on the thigh (its pivot does not move) and points at
    // where the shin took the rod's end; the rod's end rides on the shin and
    // points back at the cylinder's pivot.
    assert!(cyl.transform_point3(Vec3::from(A)).abs_diff_eq(a, 1e-4));
    assert!(rod.transform_point3(Vec3::from(B)).abs_diff_eq(b, 1e-4), "{}", rod.transform_point3(Vec3::from(B)));
    let dir = |m: Mat4, from: [f32; 3], to: [f32; 3]| m.transform_vector3(Vec3::from(to) - Vec3::from(from)).normalize();
    assert!(dir(cyl, A, B).abs_diff_eq((b - a).normalize(), 1e-4), "{} vs {}", dir(cyl, A, B), (b - a).normalize());
    assert!(dir(rod, B, A).abs_diff_eq((a - b).normalize(), 1e-4));
    // At rest nothing turns.
    let rest = glb_json(&core::build_glb_posed(&s, None).unwrap());
    let rn = rest["nodes"].as_array().unwrap();
    let cyl0 = node_world(&rest, rn.iter().position(|x| x["name"] == "cyl").unwrap());
    assert!(cyl0.abs_diff_eq(Mat4::IDENTITY, 1e-5));
}

#[test]
fn aim_mistakes_are_named() {
    let mut v = leg(piston(), None);
    v["objects"][0]["children"][0]["aim"]["bone"] = json!("tail");
    let e = core::build_glb(&parse(&v)).unwrap_err().0;
    assert!(e.contains("aim: the parent has no bone \"tail\""), "{e}");
    let mut v = leg(piston(), None);
    v["objects"][0]["children"][0].as_object_mut().unwrap().remove("attach");
    let e = core::build_glb(&parse(&v)).unwrap_err().0;
    assert!(e.contains("aim goes with attach"), "{e}");
    let e = core::parse_scene(&leg(json!([]), Some("sit")).to_string()).unwrap_err().0;
    assert!(e.contains("settings") && e.contains("\"sit\"") && e.contains("kneel"), "{e}");
}

#[test]
fn check_sees_the_scene_in_its_pose() {
    // A crate where the bent shin goes, clear of the standing leg.
    let crate_ = json!({ "name": "crate", "transform": { "translate": [0, 0.95, -0.55] }, "shape": { "op": "box", "size": [0.3, 0.2, 0.3] } });
    let overlaps = |r: &Value| r["overlaps"].as_array().unwrap().iter().any(|o| o.to_string().contains("crate") && o.to_string().contains("leg"));
    let mut v = leg(json!([]), None);
    v["objects"].as_array_mut().unwrap().push(crate_.clone());
    let s = parse(&v);
    assert!(!overlaps(&check(&s, None)), "at rest the crate is clear of the leg");
    let r = check(&s, Some("kneel"));
    assert!(overlaps(&r), "check --pose kneel: {}", r["overlaps"]);
    assert_eq!(r["pose"], "kneel");
    // The scene's own pose is the default; "rest" looks at the rest pose.
    let mut v = leg(json!([]), Some("kneel"));
    v["objects"].as_array_mut().unwrap().push(crate_);
    let s = parse(&v);
    assert!(overlaps(&check(&s, None)));
    assert!(!overlaps(&check(&s, Some("rest"))));
}

#[test]
fn placing_lands_on_the_posed_body_and_the_kept_scene_is_at_rest() {
    // A box dropped onto the bent shin (it lies level at 1 m high), with the
    // piston in the scene too.
    let mut v = leg(piston(), Some("kneel"));
    v["objects"].as_array_mut().unwrap().push(json!({
        "name": "box", "transform": { "translate": [0, 2.5, -0.7] }, "place": [{ "drop": {} }],
        "shape": { "op": "box", "size": [0.1, 0.1, 0.1] }
    }));
    let s = parse(&v);
    let y = s.objects[1].transform.translate[1];
    // On the shin's top (1.1), not on the ground.
    assert!((y - 1.15).abs() < 0.03, "box at {y}");
    // What comes back is at rest: the attached objects' transforms are their own.
    let cyl = &s.objects[0].children[0];
    assert_eq!(cyl.transform.translate, [0.0; 3]);
    assert_eq!(cyl.transform.rotate, [0.0; 3]);
    assert!(cyl.posing.is_none() && cyl.posed_from.is_none() && s.objects[0].posing.is_none());
}

/// A post standing in front of the leg, and a hose from the shin's front to it.
fn hosed(attach: bool, pose: Option<&str>) -> Value {
    let mut hose = json!({ "name": "hose", "rope": { "from": [0, 0.4, 0.1], "to": [0, 0.4, 1.0], "length": 2.0, "radius": 0.02 } });
    if attach {
        hose["attach"] = json!("shin");
    }
    let mut v = leg(json!([hose]), pose);
    v["objects"].as_array_mut().unwrap().push(json!({ "name": "post", "transform": { "translate": [0, 0.2, 1.05] }, "shape": { "op": "box", "size": [0.1, 0.4, 0.1] } }));
    v
}

fn notes(s: &core::Scene) -> Vec<String> {
    s.placed.clone()
}

#[test]
fn a_rope_on_a_posed_body_hangs_from_where_the_pose_took_its_end() {
    let s = parse(&hosed(false, Some("kneel")));
    let n = notes(&s);
    assert!(n.iter().any(|l| l.starts_with("leg/hose") && l.contains("`from` is on shin") && l.contains("pose \"kneel\"")), "{n:?}");
    // The other end stays on the post.
    assert!(!n.iter().any(|l| l.contains("`to` is on")), "{n:?}");
    let mats = core::Materials::from_scene(&s).unwrap();
    let built = core::build_objects(&s, &mats).unwrap();
    let hose = &built[0].children[0];
    let pts: Vec<Vec3> = hose.mesh.positions.iter().map(|&p| Vec3::from(p)).collect();
    let near = |q: Vec3| pts.iter().map(|p| p.distance(q)).fold(f32::INFINITY, f32::min);
    let end = kneeled([0.0, 0.4, 0.1]);
    assert!(near(end) < 0.05, "the hose starts at the bent shin {end}: {}", near(end));
    assert!(near(Vec3::new(0.0, 0.4, 1.0)) < 0.05, "and ends at the post");
    // The scene's check, in its pose, finds the hose clear of the leg.
    let r = check(&s, None);
    let bad = r["overlaps"].as_array().unwrap().iter().any(|o| o.to_string().contains("hose") && o.to_string().contains("\"leg\""));
    assert!(!bad, "{}", r["overlaps"]);
}

#[test]
fn a_stiff_rope_on_a_bone_warns_when_a_pose_pulls_its_end_away() {
    let s = parse(&hosed(true, None));
    let n = notes(&s);
    let w: Vec<&String> = n.iter().filter(|l| l.contains("WARNING: it moves stiffly with bone \"shin\"")).collect();
    // The end on the post comes away; the end on the shin rides along.
    assert!(w.iter().any(|l| l.contains("pose \"kneel\" its end `to`") && l.contains("scene(...).pose(\"kneel\")")), "{n:?}");
    assert!(!w.iter().any(|l| l.contains("`from`")), "{w:?}");
    // With the scene's pose there is nothing to warn about: it hangs in it.
    let s = parse(&hosed(true, Some("kneel")));
    assert!(!notes(&s).iter().any(|l| l.contains("WARNING: it moves stiffly")), "{:?}", notes(&s));
}

#[test]
fn render_shows_the_scenes_pose_unless_told_rest() {
    let s = parse(&leg(json!([]), Some("kneel")));
    let opts = |pose: Option<&str>| RenderOptions { size: 64, pose: pose.map(String::from), labels: false, bloom: false, ..RenderOptions::default() };
    let own = core::render_png(&s, &opts(None)).unwrap();
    let kneel = core::render_png(&s, &opts(Some("kneel"))).unwrap();
    let rest = core::render_png(&s, &opts(Some("rest"))).unwrap();
    assert_eq!(own, kneel);
    assert_ne!(own, rest);
}

/// A tentacle along +X: 7 bones, each with its own capsule part, end to end.
fn tentacle(extra: Value) -> Value {
    let n = 7;
    let len = 0.2;
    let mut parts = Vec::new();
    let mut bones = Vec::new();
    for i in 0..n {
        let (x0, x1) = (i as f32 * len, (i + 1) as f32 * len);
        let r = 0.08 - 0.008 * i as f32;
        parts.push(json!({ "op": "capsule", "from": [x0, 0, 0], "to": [x1, 0, 0], "radius": r, "name": format!("s{i}") }));
        let mut b = json!({ "name": format!("b{i}"), "head": [x0, 0, 0], "tail": [x1, 0, 0], "parts": [format!("s{i}")] });
        if i > 0 {
            b["parent"] = json!(format!("b{}", i - 1));
        }
        bones.push(b);
    }
    let mut sk = json!({ "bones": bones, "blend": 0.01 });
    for (k, v) in extra.as_object().unwrap() {
        sk[k] = v.clone();
    }
    json!({ "version": 2, "settings": { "voxelSize": 0.008 }, "objects": [{
        "name": "arm", "shape": { "op": "union", "smooth": 0.02, "children": parts }, "skeleton": sk
    }]})
}

/// Length along the tentacle over which bone `b3` hands over to its neighbors.
fn hand_over(v: &Value) -> f32 {
    let s = parse(v);
    let mats = core::Materials::from_scene(&s).unwrap();
    let o = &core::build_objects(&s, &mats).unwrap()[0];
    let r = o.rig.as_ref().unwrap();
    let b = r.bone_index("b3").unwrap() as u16;
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for (i, (j, w)) in r.joints.iter().zip(&r.weights).enumerate() {
        let x: f32 = (0..4).filter(|&k| j[k] == b).map(|k| w[k]).sum();
        if x > 0.05 && x < 0.95 {
            let p = o.mesh.positions[i][0];
            // Only the joint between b3 and b4 (at x = 0.8).
            if p > 0.7 {
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
    }
    hi - lo
}

#[test]
fn chain_blend_softens_the_joints_of_a_long_chain() {
    let sharp = hand_over(&tentacle(json!({})));
    let soft = hand_over(&tentacle(json!({ "chainBlend": 0.5 })));
    // Each joint hands over along about half a bone (0.1 on each side) instead of
    // a centimeter or two.
    assert!(sharp < 0.06, "sharp {sharp}");
    assert!(soft > 0.12, "soft {soft}");
    let e = core::build_glb(&parse(&tentacle(json!({ "chainBlend": 2 })))).unwrap_err().0;
    assert!(e.contains("chainBlend must be a share from 0 to 1"), "{e}");
}

#[test]
fn a_rope_end_in_the_air_moves_with_the_bone_it_names() {
    // From the post to a spot in the air behind the shin (20 cm off it).
    let doc = |to_bone: Option<&str>| {
        let mut v = hosed(false, Some("kneel"));
        let hose = &mut v["objects"][0]["children"][0]["rope"];
        hose["from"] = json!([0, 0.4, 1.0]);
        hose["to"] = json!([0, 0.4, -0.3]);
        hose["length"] = json!(2.4);
        if let Some(b) = to_bone {
            hose["toBone"] = json!(b);
        }
        v
    };
    let n = notes(&parse(&doc(None)));
    assert!(!n.iter().any(|l| l.contains("follows it")), "away from the body it stays: {n:?}");
    let n = notes(&parse(&doc(Some("shin"))));
    let to = kneeled([0.0, 0.4, -0.3]);
    let said = format!("its end `to` moves with shin and follows it in pose \"kneel\", to [{:.3}, {:.3}, {:.3}]", to.x, to.y, to.z);
    assert!(n.iter().any(|l| l.contains(&said)), "{said} in {n:?}");
    let e = core::parse_scene(&doc(Some("tail")).to_string()).unwrap_err().0;
    assert!(e.contains("rope: the parent has no bone \"tail\""), "{e}");
}

/// Two legs side by side with one "feet" part (both feet in one union) listed
/// on both leg bones. Pose "lift" swings the left leg forward.
fn two_legs() -> Value {
    json!({
        "version": 2,
        "settings": { "voxelSize": 0.02 },
        "objects": [{
            "name": "legs",
            "shape": { "op": "union", "children": [
                { "op": "capsule", "from": [0.3, 1, 0], "to": [0.3, 0.1, 0], "radius": 0.08, "name": "leg_l" },
                { "op": "capsule", "from": [-0.3, 1, 0], "to": [-0.3, 0.1, 0], "radius": 0.08, "name": "leg_r" },
                { "op": "union", "name": "feet", "children": [
                    { "op": "transform", "translate": [0.3, 0.05, 0.08], "child": { "op": "box", "size": [0.14, 0.1, 0.3] } },
                    { "op": "transform", "translate": [-0.3, 0.05, 0.08], "child": { "op": "box", "size": [0.14, 0.1, 0.3] } }
                ]}
            ]},
            "skeleton": {
                "bones": [
                    { "name": "leg_l", "head": [0.3, 1, 0], "tail": [0.3, 0, 0], "parts": ["leg_l", "feet"] },
                    { "name": "leg_r", "head": [-0.3, 1, 0], "tail": [-0.3, 0, 0], "parts": ["leg_r", "feet"] }
                ],
                "poses": { "lift": { "leg_l": { "rotate": [-90, 0, 0] } } }
            }
        }]
    })
}

#[test]
fn a_part_on_several_bones_is_split_between_them_by_distance() {
    // Skin weights: each foot follows only its own leg.
    let s = parse(&two_legs());
    let mats = core::Materials::from_scene(&s).unwrap();
    let o = &core::build_objects(&s, &mats).unwrap()[0];
    let r = o.rig.as_ref().unwrap();
    let left = r.bone_index("leg_l").unwrap() as u16;
    let mut feet = 0;
    for (i, (j, w)) in r.joints.iter().zip(&r.weights).enumerate() {
        let p = o.mesh.positions[i];
        if p[1] < 0.09 {
            feet += 1;
            let on_left: f32 = (0..4).filter(|&k| j[k] == left).map(|k| w[k]).sum();
            let want = if p[0] > 0.0 { 1.0 } else { 0.0 };
            assert!((on_left - want).abs() < 0.02, "foot point {p:?} is {on_left} on the left leg");
        }
    }
    assert!(feet > 20);
    // In the pose, as rigid pieces: the left foot leaves its rest spot (a box
    // there touches it only at rest), and the right foot stays.
    let mut v = two_legs();
    for (name, x) in [("at_left", 0.3), ("at_right", -0.3)] {
        v["objects"].as_array_mut().unwrap().push(json!({
            "name": name, "transform": { "translate": [x, 0.05, 0.18] }, "shape": { "op": "box", "size": [0.1, 0.06, 0.1] }
        }));
    }
    let s = parse(&v);
    let hits = |r: &Value, name: &str| r["overlaps"].as_array().unwrap().iter().any(|o| o.to_string().contains(name));
    let rest = check(&s, None);
    assert!(hits(&rest, "at_left") && hits(&rest, "at_right"), "{}", rest["overlaps"]);
    let lift = check(&s, Some("lift"));
    assert!(!hits(&lift, "at_left"), "the left foot stayed behind: {}", lift["overlaps"]);
    assert!(hits(&lift, "at_right"), "{}", lift["overlaps"]);
}

/// The hose as its own object at the top of the scene (like reins from a
/// horse's head to the saddle), not inside the leg.
fn loose_hose(pose: Option<&str>) -> Value {
    let mut v = leg(json!([]), pose);
    let objs = v["objects"].as_array_mut().unwrap();
    objs.push(json!({ "name": "post", "transform": { "translate": [0, 0.2, 1.05] }, "shape": { "op": "box", "size": [0.1, 0.4, 0.1] } }));
    objs.push(json!({ "name": "hose", "rope": { "from": [0, 0.4, 0.1], "to": [0, 0.4, 1.0], "length": 2.0, "radius": 0.02 } }));
    v
}

#[test]
fn a_loose_rope_with_an_end_on_a_posed_body_hangs_in_the_pose() {
    let s = parse(&loose_hose(Some("kneel")));
    let n = notes(&s);
    assert!(n.iter().any(|l| l.starts_with("hose") && l.contains("`from` is on leg's shin") && l.contains("pose \"kneel\"")), "{n:?}");
    assert!(!n.iter().any(|l| l.contains("`to` is on")), "{n:?}");
    let mats = core::Materials::from_scene(&s).unwrap();
    let built = core::build_objects(&s, &mats).unwrap();
    let hose = built.iter().find(|o| o.name == "hose").unwrap();
    let pts: Vec<Vec3> = hose.mesh.positions.iter().map(|&p| Vec3::from(p)).collect();
    let near = |q: Vec3| pts.iter().map(|p| p.distance(q)).fold(f32::INFINITY, f32::min);
    let end = kneeled([0.0, 0.4, 0.1]);
    assert!(near(end) < 0.05, "the hose starts at the bent shin {end}: {}", near(end));
    // Without the scene's pose it hangs at rest, and says the pose would pull it.
    let n = notes(&parse(&loose_hose(None)));
    assert!(n.iter().any(|l| l.contains("WARNING: its end `from` is on leg's shin") && l.contains("scene(...).pose(\"kneel\")")), "{n:?}");
    assert!(!n.iter().any(|l| l.contains("`to` is on")), "{n:?}");
}

#[test]
fn parts_keep_their_names_in_a_posed_scene() {
    // A box put on top of the shin part, found by its name in the pose: it
    // lands on the bent shin (1 m high), not where the shin stands at rest.
    let mut v = leg(json!([]), Some("kneel"));
    v["objects"].as_array_mut().unwrap().push(json!({
        "name": "box", "transform": { "translate": [0, 2.5, -0.7] }, "place": [{ "onTop": { "target": "leg#shin" } }],
        "shape": { "op": "box", "size": [0.1, 0.1, 0.1] }
    }));
    let s = parse(&v);
    let y = s.objects[1].transform.translate[1];
    assert!((y - 1.15).abs() < 0.03, "box at {y}");
}

/// A band attached to the shin, wrapped at rest, rides on the bone in the pose.
#[test]
fn a_strap_on_a_bone_wraps_at_rest_in_a_posed_scene() {
    let band = json!({ "name": "band", "attach": "shin", "strap": { "around": "leg#shin", "at": [0, 0.5, 0], "width": 0.03, "thickness": 0.01 } });
    let rest = parse(&leg(json!([band.clone()]), None));
    let posed = parse(&leg(json!([band]), Some("kneel")));
    let note = |s: &core::Scene| s.placed.iter().find(|l| l.starts_with("leg/band")).cloned().unwrap();
    assert_eq!(note(&rest), note(&posed));
    assert_eq!(posed.objects[0].children[0].shape.as_ref().map(|n| serde_json::to_string(n).unwrap()), rest.objects[0].children[0].shape.as_ref().map(|n| serde_json::to_string(n).unwrap()));
}
