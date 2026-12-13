//! Settle: things fall and tip over until they rest steadily.

use codeto3d_core as core;
use serde_json::{json, Value};

fn scene(v: Value) -> Result<core::Scene, String> {
    core::parse_scene(&v.to_string()).map_err(|e| e.to_string())
}

fn ask(s: &core::Scene, q: Value) -> Value {
    serde_json::from_str(&core::query_json(s, &q.to_string()).unwrap()).unwrap()
}

fn doc(objects: Vec<Value>) -> Value {
    json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": objects})
}

fn bx(name: &str, size: [f32; 3], at: [f32; 3], rot: [f32; 3]) -> Value {
    json!({"name": name, "transform": {"translate": at, "rotate": rot}, "shape": {"op": "box", "size": size}, "place": [{"settle": {}}]})
}

/// Height of the top of `name` straight above (x, z).
fn top(s: &core::Scene, name: &str, x: f32, z: f32) -> f32 {
    let r = ask(s, json!({"ray": {"from": [x, 5, z], "dir": [0, -1, 0], "only": [name]}}));
    5.0 - r[0]["distance"].as_f64().expect("hits") as f32
}

fn world_pos(s: &core::Scene, name: &str) -> [f32; 3] {
    s.objects.iter().find(|o| o.name == name).unwrap().transform.translate
}

fn report(s: &core::Scene) -> Value {
    serde_json::from_str(&core::check_json(s, None, None).unwrap()).unwrap()
}

#[test]
fn a_cube_on_its_corner_falls_flat() {
    // A 20 cm cube turned onto a corner, in the air.
    let s = scene(doc(vec![bx("cube", [0.2, 0.2, 0.2], [0.0, 1.0, 0.0], [35.0, 0.0, 45.0])])).unwrap();
    let p = world_pos(&s, "cube");
    // Flat on a face: its middle 10 cm up, its top 20 cm up.
    assert!((p[1] - 0.1).abs() < 0.006, "at {p:?}: {:?}", s.placed);
    assert!((top(&s, "cube", p[0], p[2]) - 0.2).abs() < 0.006, "{:?}", s.placed);
    assert!(s.placed[0].contains("tipped"), "{:?}", s.placed);
}

#[test]
fn a_tall_box_tilted_a_little_stands_back_up() {
    let s = scene(doc(vec![bx("post", [0.1, 0.5, 0.1], [0.0, 1.0, 0.0], [0.0, 0.0, 10.0])])).unwrap();
    let p = world_pos(&s, "post");
    assert!((p[1] - 0.25).abs() < 0.006, "at {p:?}: {:?}", s.placed);
}

#[test]
fn a_plank_leans_on_the_wall() {
    // A 1 m plank tilted 25 degrees toward a wall, its foot 30 cm out.
    let wall = json!({"name": "wall", "transform": {"translate": [-0.05, 1.0, 0.0]}, "shape": {"op": "box", "size": [0.1, 2.0, 1.0]}});
    let plank = bx("plank", [0.04, 1.0, 0.2], [0.3, 0.6, 0.0], [0.0, 0.0, 25.0]);
    let s = scene(doc(vec![wall, plank])).unwrap();
    // Touching the wall and the ground, not lying flat.
    for other in ["wall"] {
        let r = ask(&s, json!({"between": ["plank", other]}));
        assert_eq!(r[0]["relation"], "touching", "{}: {:?}", r[0]["says"], s.placed);
    }
    let p = world_pos(&s, "plank");
    assert!(p[1] > 0.3, "leaning, not flat: {p:?} {:?}", s.placed);
    let r = report(&s);
    assert_eq!(r["overlaps"].as_array().unwrap().len(), 0, "{}", r["summary"]);
    assert_eq!(r["floating"].as_array().unwrap().len(), 0, "{}", r["summary"]);
}

#[test]
fn a_ball_and_an_upright_cylinder_just_fall() {
    let ball = json!({"name": "ball", "transform": {"translate": [0, 1, 0]}, "shape": {"op": "sphere", "radius": 0.1}, "place": [{"settle": {}}]});
    let can = json!({"name": "can", "transform": {"translate": [1, 1, 0]}, "shape": {"op": "cylinder", "radius": 0.05, "height": 0.2}, "place": [{"settle": {}}]});
    let s = scene(doc(vec![ball, can])).unwrap();
    assert!((world_pos(&s, "ball")[1] - 0.1).abs() < 0.003);
    assert!((world_pos(&s, "can")[1] - 0.1).abs() < 0.003);
    let can = s.objects.iter().find(|o| o.name == "can").unwrap();
    assert!(can.transform.rotate.iter().all(|a| a.abs() < 0.5), "{:?}", can.transform.rotate);
}

#[test]
fn a_pile_of_tilted_boxes_rests_without_overlaps_the_same_every_time() {
    let make = || {
        let mut objs = vec![json!({"name": "floor", "transform": {"translate": [0, -0.05, 0]}, "shape": {"op": "box", "size": [3, 0.1, 3]}})];
        for i in 0..6 {
            let f = i as f32;
            objs.push(bx(&format!("b{i}"), [0.3, 0.12, 0.2], [0.05 * (f % 3.0) - 0.05, 0.4 + 0.3 * f, 0.04 * f - 0.1], [10.0 * f, 25.0 * f, 15.0 - 7.0 * f]));
        }
        scene(doc(objs)).unwrap()
    };
    let s = make();
    let r = report(&s);
    assert_eq!(r["overlaps"].as_array().unwrap().len(), 0, "{}", r["summary"]);
    assert_eq!(r["floating"].as_array().unwrap().len(), 0, "{}", r["summary"]);
    let again = make();
    let pose = |s: &core::Scene| s.objects.iter().map(|o| (o.transform.translate, o.transform.rotate)).collect::<Vec<_>>();
    assert_eq!(pose(&s), pose(&again));
}

#[test]
fn settle_must_be_last() {
    let mut b = bx("b", [0.1, 0.1, 0.1], [0.0, 1.0, 0.0], [0.0; 3]);
    b["place"] = json!([{"settle": {}}, {"drop": {}}]);
    let e = scene(doc(vec![b])).unwrap_err();
    assert!(e.contains("settle must be the last step"), "{e}");
}

#[test]
fn a_big_cube_dropped_on_its_edge_falls_flat() {
    // A 1 m cube turned 45 degrees: it would land on an edge, balanced. It must not stay so.
    let s = scene(json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [bx("cube", [1.0, 1.0, 1.0], [0.0, 10.0, 0.0], [0.0, 0.0, 45.0])]})).unwrap();
    let p = world_pos(&s, "cube");
    assert!((p[1] - 0.5).abs() < 0.02, "at {p:?}: {:?}", s.placed);
}

#[test]
fn a_cone_on_its_tip_and_a_tilted_half_ball_settle() {
    // A cone point down falls over; a half ball, round side down and tilted, rocks
    // back until its flat side is up.
    let cone = json!({"name": "cone", "transform": {"translate": [0, 1, 0], "rotate": [180, 0, 0]}, "shape": {"op": "cone", "bottomRadius": 0.1, "topRadius": 0.0, "height": 0.3}, "place": [{"settle": {}}]});
    let half = json!({"name": "half", "transform": {"translate": [1, 1, 0], "rotate": [0, 0, 30]}, "shape": {"op": "subtract", "base": {"op": "sphere", "radius": 0.1}, "cuts": [{"op": "transform", "translate": [0, 0.1, 0], "child": {"op": "box", "size": [0.3, 0.2, 0.3]}}]}, "place": [{"settle": {}}]});
    let s = scene(doc(vec![cone, half])).unwrap();
    let r = report(&s);
    assert_eq!(r["overlaps"].as_array().unwrap().len(), 0, "{}", r["summary"]);
    // The cone lies on its side: its tip no longer straight under its middle.
    let cone = s.objects.iter().find(|o| o.name == "cone").unwrap();
    let up = core::euler_quat(cone.transform.rotate) * glam::Vec3::Y;
    assert!(up.y.abs() < 0.9, "cone still upright-ish: {up:?} {:?}", s.placed);
    // The half ball: flat side up (level within a few degrees).
    let half = s.objects.iter().find(|o| o.name == "half").unwrap();
    let up = core::euler_quat(half.transform.rotate) * glam::Vec3::Y;
    assert!(up.y > 0.99, "half ball tilted: {up:?} {:?}", s.placed);
}

#[test]
fn things_that_fall_later_hold_nothing_up() {
    // Two boxes overlapping in the air; both settle. The lower one must reach the
    // ground (not rest on the one above, which falls after it), then the upper lands on it.
    let a = bx("a", [0.3, 0.2, 0.3], [0.0, 1.0, 0.0], [0.0; 3]);
    let b = bx("b", [0.3, 0.2, 0.3], [0.05, 1.15, 0.0], [0.0; 3]);
    let s = scene(doc(vec![a, b])).unwrap();
    assert!((world_pos(&s, "a")[1] - 0.1).abs() < 0.005, "{:?}", s.placed);
    assert!((world_pos(&s, "b")[1] - 0.3).abs() < 0.005, "{:?}", s.placed);
}

#[test]
fn a_ball_rolls_off_a_ball_and_off_the_end_of_a_ramp() {
    // A ball dropped 1 cm off the top of another rolls off onto the floor; a ball
    // on a ramp rolls down and drops off its low end.
    let b1 = json!({"name": "b1", "transform": {"translate": [0, 0.1, 0]}, "shape": {"op": "sphere", "radius": 0.1}});
    let b2 = json!({"name": "b2", "transform": {"translate": [0.01, 0.35, 0]}, "shape": {"op": "sphere", "radius": 0.1}, "place": [{"settle": {}}]});
    let ramp = json!({"name": "ramp", "transform": {"translate": [3, 0.4, 0], "rotate": [0, 0, 15]}, "shape": {"op": "box", "size": [2, 0.1, 1]}});
    let b3 = json!({"name": "b3", "transform": {"translate": [3.5, 1, 0]}, "shape": {"op": "sphere", "radius": 0.1}, "place": [{"settle": {}}]});
    let s = scene(doc(vec![b1, b2, ramp, b3])).unwrap();
    let p = world_pos(&s, "b2");
    assert!((p[1] - 0.1).abs() < 0.005, "b2 on the floor: {p:?} {:?}", s.placed);
    let p = world_pos(&s, "b3");
    assert!((p[1] - 0.1).abs() < 0.005 && p[0] < 2.1, "b3 off the low end: {p:?} {:?}", s.placed);
    let r = report(&s);
    assert_eq!(r["overlaps"].as_array().unwrap().len(), 0, "{}", r["summary"]);
}
