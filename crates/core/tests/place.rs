//! Placement: objects put where they touch other things, checked with the spatial
//! questions (the placed scene must touch, not overlap, where asked).

use codeto3d_core as core;
use serde_json::{json, Value};

fn scene(v: Value) -> Result<core::Scene, String> {
    core::parse_scene(&v.to_string()).map_err(|e| e.to_string())
}

fn ask(s: &core::Scene, q: Value) -> Value {
    serde_json::from_str(&core::query_json(s, &q.to_string()).unwrap()).unwrap()
}

/// Where an object ended up (its translate).
fn at(s: &core::Scene, path: &str) -> [f32; 3] {
    fn walk<'a>(objs: &'a [core::ir::Object], path: &str) -> Option<&'a core::ir::Object> {
        let (head, rest) = path.split_once('/').map_or((path, None), |(h, r)| (h, Some(r)));
        let o = objs.iter().find(|o| o.name == head)?;
        match rest {
            None => Some(o),
            Some(r) => walk(&o.children, r),
        }
    }
    walk(&s.objects, path).unwrap().transform.translate
}

fn bx(name: &str, size: [f32; 3], at: [f32; 3]) -> Value {
    json!({"name": name, "transform": {"translate": at}, "shape": {"op": "box", "size": size}})
}

fn with_place(mut o: Value, place: Value) -> Value {
    o["place"] = place;
    o
}

fn table() -> Value {
    json!({"name": "table", "shape": {"op": "union", "children": [
        {"op": "transform", "translate": [0, 0.78, 0], "child": {"op": "box", "size": [1.2, 0.04, 0.8]}, "name": "top"},
        {"op": "transform", "translate": [0.55, 0.38, 0.35], "child": {"op": "box", "size": [0.05, 0.76, 0.05]}, "name": "leg"},
        {"op": "transform", "translate": [-0.55, 0.38, 0.35], "child": {"op": "box", "size": [0.05, 0.76, 0.05]}, "name": "leg"},
        {"op": "transform", "translate": [0.55, 0.38, -0.35], "child": {"op": "box", "size": [0.05, 0.76, 0.05]}, "name": "leg"},
        {"op": "transform", "translate": [-0.55, 0.38, -0.35], "child": {"op": "box", "size": [0.05, 0.76, 0.05]}, "name": "leg"}]}})
}

fn doc(objects: Vec<Value>) -> Value {
    json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": objects})
}

fn touching(s: &core::Scene, a: &str, b: &str) -> Value {
    let r = ask(s, json!({"between": [a, b]}));
    assert_eq!(r[0]["relation"], "touching", "{}", r[0]["says"]);
    r
}

#[test]
fn on_top_from_above_and_from_inside() {
    // A 20 cm crate held 30 cm over the table top (top at 0.80), another sunk 5 cm into it.
    let s = scene(doc(vec![
        table(),
        with_place(bx("high", [0.2, 0.2, 0.2], [0.2, 1.2, 0.0]), json!([{"onTop": {"target": "table"}}])),
        with_place(bx("sunk", [0.2, 0.2, 0.2], [-0.2, 0.85, 0.0]), json!([{"onTop": {"target": "table"}}])),
    ]))
    .unwrap();
    for (name, x) in [("high", 0.2), ("sunk", -0.2)] {
        let p = at(&s, name);
        // Bottom on the top: the center 10 cm above 0.80, within the placing tolerance.
        assert!((p[1] - 0.9).abs() < 0.004, "{name} at {p:?}");
        assert_eq!((p[0], p[2]), (x, 0.0), "only height changes");
        touching(&s, name, "table");
    }
    assert_eq!(s.placed.len(), 2);
    assert!(s.placed[0].contains("on top of table"), "{:?}", s.placed);
}

#[test]
fn on_top_with_a_gap_and_on_a_named_part() {
    // A shelf with two boards (at 0.3 and 1.0 high); the jar goes on the low board.
    let shelf = json!({"name": "shelf", "shape": {"op": "union", "children": [
        {"op": "transform", "translate": [0, 0.3, 0], "child": {"op": "box", "size": [1, 0.02, 0.3]}, "name": "low"},
        {"op": "transform", "translate": [0, 1.0, 0], "child": {"op": "box", "size": [1, 0.02, 0.3]}, "name": "high"}]}});
    let s = scene(doc(vec![
        shelf,
        with_place(bx("jar", [0.1, 0.2, 0.1], [0.0, 0.5, 0.0]), json!([{"onTop": {"target": "shelf#low", "gap": 0.002}}])),
        with_place(bx("vase", [0.1, 0.2, 0.1], [0.3, 0.5, 0.0]), json!([{"onTop": {"target": "shelf"}}])),
    ]))
    .unwrap();
    // Low board's top at 0.31, plus 2 mm, plus half the jar.
    assert!((at(&s, "jar")[1] - (0.31 + 0.002 + 0.1)).abs() < 0.003, "{:?}", at(&s, "jar"));
    let g = ask(&s, json!({"between": ["jar", "shelf#low"], "tolerance": 0.0005}));
    let gap = g[0]["gap"]["gap"].as_f64().unwrap();
    assert!((gap - 0.002).abs() < 0.0025, "{}", g[0]["says"]);
    // The whole shelf: on its top board.
    assert!((at(&s, "vase")[1] - (1.01 + 0.1)).abs() < 0.004, "{:?}", at(&s, "vase"));
}

#[test]
fn against_a_wall_from_either_side() {
    // A wall whose face is at x = -2; one cabinet 1 m away, one 3 cm into it.
    let wall = bx("wall", [0.2, 2.0, 4.0], [-2.1, 1.0, 0.0]);
    let s = scene(doc(vec![
        wall,
        with_place(bx("far", [0.4, 0.8, 0.4], [-0.8, 0.4, -1.0]), json!([{"against": {"target": "wall", "dir": [-1, 0, 0]}}])),
        with_place(bx("into", [0.4, 0.8, 0.4], [-1.83, 0.4, 1.0]), json!([{"against": {"target": "wall", "dir": [-1, 0, 0], "gap": 0.01}}])),
    ]))
    .unwrap();
    assert!((at(&s, "far")[0] - (-1.8)).abs() < 0.004, "{:?}", at(&s, "far"));
    touching(&s, "far", "wall");
    // Backed out of the wall, then 1 cm off it.
    assert!((at(&s, "into")[0] - (-1.79)).abs() < 0.004, "{:?}", at(&s, "into"));
    assert_eq!(ask(&s, json!({"between": ["into", "wall"]}))[0]["relation"], "apart");
}

#[test]
fn apart_takes_the_short_way_or_the_given_one() {
    let wall = bx("wall", [0.2, 2.0, 4.0], [-2.1, 1.0, 0.0]);
    let s = scene(doc(vec![
        wall.clone(),
        // 3 cm into the wall: out the short way, +x.
        with_place(bx("plant", [0.3, 0.3, 0.3], [-1.88, 0.5, 0.0]), json!([{"apart": {"targets": ["wall"]}}])),
        // Out the long way, when told: up and over.
        with_place(bx("pipe", [0.3, 0.3, 0.3], [-1.88, 0.5, 1.0]), json!([{"apart": {"targets": ["wall"], "dir": [0, 1, 0]}}])),
        // Not touching: does not move.
        with_place(bx("clear", [0.3, 0.3, 0.3], [-1.0, 0.5, -1.0]), json!([{"apart": {"targets": ["wall"]}}])),
    ]))
    .unwrap();
    let p = at(&s, "plant");
    assert!((p[0] - (-1.85)).abs() < 0.004 && p[1] == 0.5, "{p:?}");
    assert_ne!(ask(&s, json!({"between": ["plant", "wall"]}))[0]["relation"], "overlapping");
    let q = at(&s, "pipe");
    assert!(q[0] == -1.88 && (q[1] - (2.0 + 0.15)).abs() < 0.006, "{q:?}");
    assert_eq!(at(&s, "clear"), [-1.0, 0.5, -1.0]);
    assert!(s.placed.iter().any(|l| l.contains("clear") && l.contains("did not move")), "{:?}", s.placed);
}

#[test]
fn drop_stacks_bottom_up_onto_things_and_the_ground() {
    // Written top first: the top crate must still wait for the one under it.
    let s = scene(doc(vec![
        with_place(bx("top", [0.3, 0.3, 0.3], [0.05, 3.0, 0.0]), json!([{"drop": {}}])),
        with_place(bx("bottom", [0.4, 0.4, 0.4], [0.0, 1.0, 0.0]), json!([{"drop": {}}])),
        with_place(bx("beside", [0.3, 0.3, 0.3], [2.0, 0.1, 0.0]), json!([{"drop": {}}])),
    ]))
    .unwrap();
    assert!((at(&s, "bottom")[1] - 0.2).abs() < 0.004, "{:?}", at(&s, "bottom"));
    assert!((at(&s, "top")[1] - (0.4 + 0.15)).abs() < 0.006, "{:?}", at(&s, "top"));
    touching(&s, "top", "bottom");
    // Started 5 cm into the ground: lifted out, then resting on it.
    assert!((at(&s, "beside")[1] - 0.15).abs() < 0.004, "{:?}", at(&s, "beside"));
    let r: Value = serde_json::from_str(&core::check_json(&s, None, None).unwrap()).unwrap();
    assert!(r["floating"].as_array().unwrap().is_empty(), "{}", r["summary"]);
    assert!(r["overlaps"].as_array().unwrap().is_empty(), "{}", r["summary"]);
}

#[test]
fn children_move_along_and_parents_can_be_turned_and_scaled() {
    // A lamp (base + shade as a child) inside a group turned 90 degrees and scaled 2x.
    let lamp = json!({"name": "lamp", "transform": {"translate": [0.1, 0.6, 0.0]},
        "shape": {"op": "cylinder", "radius": 0.05, "height": 0.1},
        "children": [{"name": "shade", "transform": {"translate": [0, 0.15, 0]}, "shape": {"op": "sphere", "radius": 0.06}}],
        "place": [{"onTop": {"target": "table"}}]});
    let room = json!({"name": "room", "transform": {"rotate": [0, 90, 0], "scale": [2, 2, 2]}, "children": [lamp]});
    let s = scene(doc(vec![table(), room])).unwrap();
    // In the room's space the lamp's bottom (-0.05) must land at world 0.80:
    // world y = 2 * (y + -0.05), so y = 0.45.
    let p = at(&s, "room/lamp");
    assert!((p[1] - 0.45).abs() < 0.003, "{p:?}");
    assert_eq!((p[0], p[2]), (0.1, 0.0));
    touching(&s, "room/lamp", "table");
    // The shade came along: still 15 cm (local) over the base.
    assert_eq!(at(&s, "room/lamp/shade"), [0.0, 0.15, 0.0]);
}

#[test]
fn placed_against_something_placed() {
    // The cup waits for the tray, which waits for the table... written backwards.
    let s = scene(doc(vec![
        with_place(bx("cup", [0.06, 0.1, 0.06], [0.0, 2.0, 0.0]), json!([{"onTop": {"target": "tray"}}])),
        with_place(bx("tray", [0.4, 0.02, 0.3], [0.0, 1.5, 0.0]), json!([{"onTop": {"target": "table"}}])),
        table(),
    ]))
    .unwrap();
    assert!((at(&s, "tray")[1] - 0.81).abs() < 0.004, "{:?}", at(&s, "tray"));
    assert!((at(&s, "cup")[1] - (0.82 + 0.05)).abs() < 0.006, "{:?}", at(&s, "cup"));
    assert!(s.placed[0].starts_with("tray"), "{:?}", s.placed);
}

#[test]
fn steps_run_in_order() {
    // Onto the table, then slid along it until it meets the vase.
    let s = scene(doc(vec![
        table(),
        bx("vase", [0.1, 0.3, 0.1], [0.4, 0.95, 0.0]),
        with_place(bx("book", [0.2, 0.04, 0.15], [-0.3, 1.5, 0.0]), json!([
            {"onTop": {"target": "table"}},
            {"against": {"target": "vase", "dir": [1, 0, 0]}}])),
    ]))
    .unwrap();
    let p = at(&s, "book");
    assert!((p[1] - 0.82).abs() < 0.004 && (p[0] - 0.25).abs() < 0.004, "{p:?}");
    touching(&s, "book", "vase");
    touching(&s, "book", "table");
}

#[test]
fn mistakes_say_what_is_wrong() {
    let err = |objects: Vec<Value>| scene(doc(objects)).unwrap_err();
    let e = err(vec![table(), with_place(bx("a", [0.1; 3], [0.0, 2.0, 0.0]), json!([{"onTop": {"target": "tabel"}}]))]);
    assert!(e.contains("no object \"tabel\"") && e.contains("table"), "{e}");
    let e = err(vec![table(), with_place(bx("a", [0.1; 3], [5.0, 2.0, 0.0]), json!([{"onTop": {"target": "table"}}]))]);
    assert!(e.contains("nothing of table is under a"), "{e}");
    let e = err(vec![table(), with_place(bx("a", [0.1; 3], [0.0, 2.0, 0.0]), json!([{"against": {"target": "table", "dir": [0, 1, 0]}}]))]);
    assert!(e.contains("never touches table"), "{e}");
    let e = err(vec![table(), with_place(bx("a", [0.1; 3], [0.0, 2.0, 0.0]), json!([{"against": {"target": "table", "dir": [0, 0, 0]}}]))]);
    assert!(e.contains("dir must not be zero"), "{e}");
    let e = err(vec![
        with_place(bx("a", [0.1; 3], [0.0, 2.0, 0.0]), json!([{"onTop": {"target": "b"}}])),
        with_place(bx("b", [0.1; 3], [0.0, 1.0, 0.0]), json!([{"onTop": {"target": "a"}}])),
    ]);
    assert!(e.contains("in a circle") && e.contains("a") && e.contains("b"), "{e}");
    let e = err(vec![with_place(json!({"name": "g", "children": [bx("c", [0.1; 3], [0.0; 3])]}), json!([{"onTop": {"target": "c"}}]))]);
    assert!(e.contains("inside it"), "{e}");
    let e = err(vec![table(), with_place(bx("a", [0.1; 3], [0.0, 2.0, 0.0]), json!([{"onTop": {"target": "table#seat"}}]))]);
    assert!(e.contains("no part \"seat\"") && e.contains("top"), "{e}");
    let e = err(vec![with_place(bx("a", [0.1; 3], [0.0; 3]), json!([{"sideways": {}}]))]);
    assert!(e.contains("sideways"), "{e}");
}

#[test]
fn placing_is_deterministic_and_done_once() {
    let d = doc(vec![
        table(),
        with_place(bx("a", [0.2, 0.2, 0.2], [0.1, 2.0, 0.1]), json!([{"drop": {}}])),
        with_place(bx("b", [0.2, 0.2, 0.2], [0.15, 3.0, 0.1]), json!([{"drop": {}}])),
    ]);
    let s1 = scene(d.clone()).unwrap();
    let s2 = scene(d).unwrap();
    assert_eq!(at(&s1, "a"), at(&s2, "a"));
    assert_eq!(at(&s1, "b"), at(&s2, "b"));
    // The placed scene has no steps left: reading it again changes nothing.
    let again = core::parse_scene(&serde_json::to_string(&s1).unwrap()).unwrap();
    assert_eq!(at(&again, "b"), at(&s1, "b"));
    assert!(again.placed.is_empty());
}

#[test]
fn a_chair_and_a_table_dropped_together_end_up_one_under_the_other() {
    // Both start a metre up; the chair's seat (0.45 high) is under the table top.
    let table = json!({"name": "table", "transform": {"translate": [0, 1.0, 0]}, "shape": {"op": "union", "children": [
        {"op": "transform", "translate": [0, 0.73, 0], "child": {"op": "box", "size": [1.2, 0.04, 0.8]}, "name": "top"},
        {"op": "transform", "translate": [0.55, 0.355, 0.35], "child": {"op": "box", "size": [0.05, 0.71, 0.05]}},
        {"op": "transform", "translate": [-0.55, 0.355, 0.35], "child": {"op": "box", "size": [0.05, 0.71, 0.05]}},
        {"op": "transform", "translate": [0.55, 0.355, -0.35], "child": {"op": "box", "size": [0.05, 0.71, 0.05]}},
        {"op": "transform", "translate": [-0.55, 0.355, -0.35], "child": {"op": "box", "size": [0.05, 0.71, 0.05]}}]},
        "place": [{"drop": {}}]});
    let chair = json!({"name": "chair", "transform": {"translate": [0, 1.0, 0]}, "shape": {"op": "union", "children": [
        {"op": "transform", "translate": [0, 0.45, 0], "child": {"op": "box", "size": [0.4, 0.04, 0.4]}, "name": "seat"},
        {"op": "transform", "translate": [0, 0.215, 0], "child": {"op": "box", "size": [0.04, 0.43, 0.04]}}]},
        "place": [{"drop": {}}]});
    let s = scene(doc(vec![table, chair])).unwrap();
    assert!(at(&s, "table")[1].abs() < 0.004, "{:?}", at(&s, "table"));
    assert!(at(&s, "chair")[1].abs() < 0.004, "{:?}", at(&s, "chair"));
    let r: Value = serde_json::from_str(&core::check_json(&s, None, None).unwrap()).unwrap();
    assert!(r["floating"].as_array().unwrap().is_empty(), "{}", r["summary"]);
    assert!(r["overlaps"].as_array().unwrap().is_empty(), "{}", r["summary"]);
    assert!(s.placed.iter().all(|l| l.contains("now at")), "{:?}", s.placed);
}

#[test]
fn a_pile_dropped_together_settles_without_overlaps() {
    // 20 boxes in a column of loose offsets, in any order in the file.
    let mut objs = Vec::new();
    for i in 0..20 {
        let f = i as f32;
        let x = ((f * 0.37).sin()) * 0.08;
        let z = ((f * 0.61).cos()) * 0.08;
        objs.push(with_place(bx(&format!("b{i}"), [0.2, 0.1, 0.2], [x, 0.5 + ((i * 7) % 20) as f32 * 0.3, z]), json!([{"drop": {}}])));
    }
    let s = scene(doc(objs)).unwrap();
    let r: Value = serde_json::from_str(&core::check_json(&s, None, None).unwrap()).unwrap();
    assert!(r["floating"].as_array().unwrap().is_empty(), "{}", r["summary"]);
    assert!(r["overlaps"].as_array().unwrap().is_empty(), "{}", r["summary"]);
    // A single column: the top is near 20 boxes high.
    let top = (0..20).map(|i| at(&s, &format!("b{i}"))[1]).fold(0.0f32, f32::max);
    assert!((top - 1.95).abs() < 0.02, "{top}");
}

#[test]
fn a_sideways_touch_does_not_stop_a_fall() {
    // A wall from x = -0.05 to 0.05; a box (x from 0.05 to 0.25) touching its side.
    // Dropped, it slides down along the wall to the floor; slid toward the wall
    // (sideways to its touch), it never meets it.
    let wall = bx("wall", [0.1, 2.0, 1.0], [0.0, 1.0, 0.0]);
    let s = scene(doc(vec![
        bx("floor", [4.0, 0.1, 4.0], [0.0, -0.05, 0.0]),
        wall.clone(),
        with_place(bx("crate", [0.2, 0.2, 0.2], [0.15, 1.5, 0.0]), json!([{"drop": {}}])),
        with_place(bx("tilted", [0.2, 0.2, 0.2], [0.15, 1.2, 0.3]), json!([{"onTop": {"target": "floor"}}])),
    ]))
    .unwrap();
    for name in ["crate", "tilted"] {
        let p = at(&s, name);
        assert!((p[1] - 0.1).abs() < 0.004, "{name} at {p:?}: {:?}", s.placed);
        touching(&s, name, "floor");
    }
    let r = ask(&s, json!({"slide": {"move": "crate", "onto": "wall", "dir": [0, 0, 1]}}));
    assert!(r[0]["says"].as_str().unwrap().contains("never"), "{}", r[0]);
}

#[test]
fn a_thin_ledge_on_the_wall_still_catches_a_fall() {
    // The same wall with a ledge 3 mm wide sticking out at 0.8 m high: the crate,
    // touching the wall, catches on it.
    let s = scene(doc(vec![
        bx("floor", [4.0, 0.1, 4.0], [0.0, -0.05, 0.0]),
        bx("wall", [0.1, 2.0, 1.0], [0.0, 1.0, 0.0]),
        bx("ledge", [0.003, 0.02, 1.0], [0.0515, 0.79, 0.0]),
        with_place(bx("crate", [0.2, 0.2, 0.2], [0.15, 1.5, 0.0]), json!([{"drop": {}}])),
    ]))
    .unwrap();
    let p = at(&s, "crate");
    assert!((p[1] - 0.9).abs() < 0.004, "crate at {p:?}: {:?}", s.placed);
    touching(&s, "crate", "ledge");
}

#[test]
fn apart_from_two_things_finds_the_one_way_out() {
    // Two posts 30 cm apart with a 26 cm crate between them, sunk 2 cm into each
    // side and 5 cm into the floor: the only short way out of all three is up.
    let s = scene(doc(vec![
        bx("floor", [2.0, 0.1, 2.0], [0.0, -0.05, 0.0]),
        bx("left", [0.1, 1.0, 1.0], [-0.2, 0.5, 0.0]),
        bx("right", [0.1, 1.0, 1.0], [0.2, 0.5, 0.0]),
        with_place(bx("crate", [0.34, 0.2, 0.2], [0.0, 0.05, 0.0]), json!([{"apart": {"targets": ["left", "right", "floor"]}}])),
    ]))
    .unwrap();
    let p = at(&s, "crate");
    // Straight up over the posts (tops at 1 m) is 1.05 m; up and sideways over one
    // post is shorter: from x 0 to 0.42 (its side past the post) and y up as much.
    let moved = (p[0].powi(2) + (p[1] - 0.05).powi(2)).sqrt();
    assert!(moved < 0.6 && p[1] > 0.05, "crate at {p:?}: {:?}", s.placed);
    for o in ["left", "right", "floor"] {
        let r = ask(&s, json!({"between": ["crate", o]}));
        assert_ne!(r[0]["relation"], "overlapping", "{}", r[0]["says"]);
    }
}

#[test]
fn questions_about_a_group_and_its_own_child_or_an_empty_object_are_errors() {
    let s = scene(doc(vec![
        json!({"name": "shelf", "children": [bx("board", [1.0, 0.02, 0.3], [0.0, 0.5, 0.0]), bx("side", [0.02, 1.0, 0.3], [0.5, 0.5, 0.0])]}),
        json!({"name": "marker"}),
        bx("box", [0.2, 0.2, 0.2], [2.0, 0.1, 0.0]),
    ]))
    .unwrap();
    let err = |q: Value| core::query_json(&s, &q.to_string()).unwrap_err().to_string();
    assert!(err(json!({"between": ["shelf", "board"]})).contains("includes"));
    assert!(err(json!({"between": ["shelf/*", "shelf/side"]})).contains("includes"));
    assert!(err(json!({"slide": {"move": "board", "onto": "shelf"}})).contains("includes"));
    assert!(err(json!({"between": ["marker", "box"]})).contains("no shape"));
    // A group and something outside it is fine; a tiny tolerance is raised and said so.
    let r = ask(&s, json!({"between": ["shelf", "box"], "tolerance": 0.0}));
    assert!(r[0]["says"].as_str().unwrap().contains("tolerance raised"), "{}", r[0]["says"]);
}

#[test]
fn apart_out_of_a_corner_takes_the_diagonal() {
    // Two walls meeting in a corner; a crate 8 cm into each. Straight out of one
    // runs along the other (42 cm); the diagonal frees it in about 11.3 cm.
    let s = scene(doc(vec![
        bx("cx", [0.1, 1.0, 1.0], [0.0, 0.5, 0.0]),
        bx("cz", [1.0, 1.0, 0.1], [0.0, 0.5, 0.0]),
        with_place(bx("crate", [0.2, 0.2, 0.2], [0.13, 0.1, 0.13]), json!([{"apart": {"targets": ["cx", "cz"]}}])),
    ]))
    .unwrap();
    let p = at(&s, "crate");
    assert!((p[0] - 0.15).abs() < 0.003 && (p[2] - 0.15).abs() < 0.003 && p[1] == 0.1, "crate at {p:?}: {:?}", s.placed);
}

#[test]
fn a_negative_gap_sinks_in() {
    let s = scene(doc(vec![
        bx("a", [1.0, 0.1, 1.0], [0.0, 0.05, 0.0]),
        with_place(bx("b", [0.1, 0.1, 0.1], [0.0, 1.0, 0.0]), json!([{"onTop": {"target": "a", "gap": -0.02}}])),
    ]))
    .unwrap();
    // Resting would put its center at 0.15; 2 cm sunk in, 0.13.
    let p = at(&s, "b");
    assert!((p[1] - 0.13).abs() < 0.003, "b at {p:?}");
}

#[test]
fn more_mistakes_are_errors() {
    let err = |v: Value| scene(v).unwrap_err();
    // Placed on its own group.
    let e = err(doc(vec![json!({"name": "g", "children": [bx("a", [0.2, 0.2, 0.2], [0.0, 0.1, 0.0]),
        with_place(bx("b", [0.1, 0.1, 0.1], [0.0, 1.0, 0.0]), json!([{"onTop": {"target": "g"}}]))]})]));
    assert!(e.contains("part of g"), "{e}");
    // A negative gap where it cannot sink in (apart keeps things apart).
    let e = err(doc(vec![bx("a", [1.0, 0.1, 1.0], [0.0, 0.05, 0.0]), with_place(bx("b", [0.1, 0.1, 0.1], [0.0, 1.0, 0.0]), json!([{"apart": {"targets": ["a"], "gap": -0.05}}]))]));
    assert!(e.contains("gap must be 0 or more"), "{e}");
    // Unknown words in a question, and two questions in one.
    let s = scene(doc(vec![bx("a", [1.0, 0.1, 1.0], [0.0, 0.05, 0.0]), bx("b", [0.1, 0.1, 0.1], [0.0, 1.0, 0.0])])).unwrap();
    let qerr = |q: Value| core::query_json(&s, &q.to_string()).unwrap_err().to_string();
    assert!(qerr(json!({"between": ["a", "b"], "bogus": 1})).contains("unknown key \"bogus\""));
    assert!(qerr(json!({"ray": {"from": [0, 2, 0], "dir": [0, -1, 0]}, "only": ["a"]})).contains("unknown key \"only\""));
    assert!(qerr(json!({"between": ["a", "b"], "slide": {"move": "b", "onto": "a"}})).contains("one thing"));
}

#[test]
fn drops_mixed_with_other_drops_go_by_height() {
    // `low` drops alone; `mid` goes against the wall, then drops; `top` drops alone
    // and must land on `mid`. Lower than `mid` falls before it, higher after it.
    let doc = serde_json::json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "wall", "transform": {"translate": [1.05, 1, 0]}, "shape": {"op": "box", "size": [0.1, 2, 2]}},
        {"name": "low", "transform": {"translate": [-1, 0.3, 0]}, "shape": {"op": "box", "size": [0.2, 0.2, 0.2]}, "place": [{"drop": {}}]},
        {"name": "mid", "transform": {"translate": [0.6, 0.5, 0]}, "shape": {"op": "box", "size": [0.4, 0.2, 0.4]},
         "place": [{"against": {"target": "wall", "dir": [1, 0, 0]}}, {"drop": {}}]},
        {"name": "top", "transform": {"translate": [0.8, 1.2, 0]}, "shape": {"op": "box", "size": [0.2, 0.2, 0.2]}, "place": [{"drop": {}}]}
    ]});
    let s = codeto3d_core::parse_scene(&doc.to_string()).unwrap();
    let y = |n: &str| s.objects.iter().find(|o| o.name == n).unwrap().transform.translate[1];
    assert!((y("low") - 0.1).abs() < 0.003, "{:?}", s.placed);
    assert!((y("mid") - 0.1).abs() < 0.003, "{:?}", s.placed);
    assert!((y("top") - 0.3).abs() < 0.003, "on mid: {:?}", s.placed);
}

/// Placing on a shelf that another object covers: inspect says the object is
/// buried, and in what; one placed in the open gets no such warning.
#[test]
fn an_object_placed_inside_another_is_called_buried() {
    let s = scene(doc(vec![
        bx("shelf", [2.0, 0.04, 0.4], [0.0, 1.0, 0.0]),
        // Stones over the left of the shelf, from its top up.
        bx("stones", [0.8, 0.3, 0.4], [-0.5, 1.17, 0.0]),
        with_place(bx("jug", [0.1, 0.1, 0.1], [-0.5, 1.5, 0.0]), json!([{"onTop": {"target": "shelf"}}])),
        with_place(bx("cup", [0.1, 0.1, 0.1], [0.6, 1.5, 0.0]), json!([{"onTop": {"target": "shelf"}}])),
    ]))
    .unwrap();
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let warnings = |name: &str| -> Vec<String> {
        let o = r["objects"].as_array().unwrap().iter().find(|o| o["path"] == name).unwrap();
        o["warnings"].as_array().map(|w| w.iter().map(|w| w.as_str().unwrap().to_string()).collect()).unwrap_or_default()
    };
    let jug = warnings("jug");
    assert!(jug.iter().any(|w| w.starts_with("buried") && w.contains("stones")), "{jug:?}");
    let cup = warnings("cup");
    assert!(!cup.iter().any(|w| w.starts_with("buried")), "{cup:?}");
    // The shelf it stands on does not count as burying it.
    assert!(!jug.iter().any(|w| w.starts_with("buried") && w.contains("shelf")), "{jug:?}");
}

#[test]
fn a_drop_is_not_blocked_by_what_goes_on_top_of_it_later() {
    // A table dropped from 5 cm up, with a tray set (onTop the table) where the
    // table's top starts: the tray moves along after, so it must not hold the
    // table up (it came up 73 cm through the tray and floated).
    let mut t = table();
    t["transform"] = json!({"translate": [0, 0.05, 0]});
    let s = scene(doc(vec![
        with_place(t, json!([{"drop": {}}])),
        with_place(bx("tray", [0.4, 0.04, 0.3], [0.0, 0.82, 0.0]), json!([{"onTop": {"target": "table"}}])),
    ]))
    .unwrap();
    assert!(at(&s, "table")[1].abs() < 0.004, "{:?} {:?}", at(&s, "table"), s.placed);
    assert!(s.placed[0].contains("table: dropped") && !s.placed[0].contains("inside"), "{:?}", s.placed);
    touching(&s, "tray", "table");
}

#[test]
fn a_drop_that_starts_in_something_rests_on_it_and_says_what() {
    // A table whose leg starts inside a stool comes up onto the stool, touching it.
    let mut t = table();
    t["transform"] = json!({"translate": [0, 0.05, 0]});
    let s = scene(doc(vec![
        bx("stool", [0.3, 0.4, 0.3], [0.55, 0.2, 0.35]),
        with_place(t, json!([{"drop": {}}])),
    ]))
    .unwrap();
    assert!(s.placed[0].contains("started inside stool") && s.placed[0].contains("came up"), "{:?}", s.placed);
    touching(&s, "table", "stool");
}

#[test]
fn on_top_rests_by_the_part_named_in_by() {
    // A saddle whose bag hangs low over the back: by itself the bag lands first and
    // the seat stays up in the air. Saying which part rests puts the seat down.
    let bag = |x: f32| bx("bag", [0.1, 0.3, 0.1], [x, -0.25, 0.0]);
    let mut own = bx("saddle", [0.4, 0.1, 0.3], [0.0, 1.6, 0.0]);
    own["children"] = json!([bag(0.2)]);
    let mut kids = json!({"name": "saddle2", "transform": {"translate": [2.0, 1.6, 0.0]}});
    kids["children"] = json!([bx("seat", [0.4, 0.1, 0.3], [0.0, 0.0, 0.0]), bag(0.2)]);
    let mut plain = bx("saddle3", [0.4, 0.1, 0.3], [4.0, 1.6, 0.0]);
    plain["children"] = json!([bag(0.2)]);
    let s = scene(doc(vec![
        bx("back", [0.6, 0.2, 0.4], [0.0, 1.0, 0.0]),
        bx("back2", [0.6, 0.2, 0.4], [2.0, 1.0, 0.0]),
        bx("back3", [0.6, 0.2, 0.4], [4.0, 1.0, 0.0]),
        with_place(own, json!([{"onTop": {"target": "back", "by": "self"}}])),
        with_place(kids, json!([{"onTop": {"target": "back2", "by": "seat"}}])),
        with_place(plain, json!([{"onTop": {"target": "back3"}}])),
    ]))
    .unwrap();
    // The seat's bottom on the back's top (1.1): its middle at 1.15.
    assert!((at(&s, "saddle")[1] - 1.15).abs() < 0.01, "{:?}", at(&s, "saddle"));
    assert!((at(&s, "saddle2")[1] - 1.15).abs() < 0.01, "{:?}", at(&s, "saddle2"));
    // Without `by` the bag (0.4 below the seat's middle) rests first.
    assert!((at(&s, "saddle3")[1] - 1.5).abs() < 0.01, "{:?}", at(&s, "saddle3"));
    // A name that is not a part says what the parts are.
    let mut bad = bx("saddle", [0.4, 0.1, 0.3], [0.0, 1.6, 0.0]);
    bad["children"] = json!([bag(0.2)]);
    let e = scene(doc(vec![bx("back", [0.6, 0.2, 0.4], [0.0, 1.0, 0.0]), with_place(bad, json!([{"onTop": {"target": "back", "by": "stirrup"}}]))])).unwrap_err();
    assert!(e.contains("stirrup") && e.contains("bag"), "{e}");
}

#[test]
fn one_object_is_made_without_dropping_the_cloth() {
    // No voxel size set: it comes from the scene's size, which counts a cloth as
    // its flat sheet where it starts. So asking for one object (inspect
    // --object) places it without the cloth falling, and it comes out the same.
    // A random spot, so no earlier run kept the whole placed scene.
    let x = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos() / 100 % 100_000) as f64 * 1e-5;
    let doc = json!({"version": 2, "objects": [
        {"name": "table", "transform": {"translate": [x, 0.4, 0]}, "shape": {"op": "box", "size": [1, 0.8, 0.6]}},
        {"name": "cup", "transform": {"translate": [x + 0.3, 0.85, 0]}, "shape": {"op": "cylinder", "radius": 0.04, "height": 0.1}},
        {"name": "cloth", "cloth": {"size": [0.5, 0.5], "at": [x - 0.2, 0.9, 0], "spacing": 0.025}}
    ]});
    let text = doc.to_string();
    let one = core::parse_scene_for(&text, Some("cup"), true).unwrap();
    let cloth = one.objects.iter().find(|o| o.name == "cloth").unwrap();
    assert!(cloth.shape.is_none(), "the cloth was dropped");
    let all = core::parse_scene(&text).unwrap();
    assert!(all.objects.iter().find(|o| o.name == "cloth").unwrap().shape.is_some());
    let mats = core::material::Materials::from_scene(&all).unwrap();
    assert_eq!(core::scene_voxel_size(&one, &mats).unwrap(), core::scene_voxel_size(&all, &mats).unwrap());
    let a: Value = serde_json::from_str(&core::inspect_json_of(&one, Some("cup")).unwrap()).unwrap();
    let b: Value = serde_json::from_str(&core::inspect_json_of(&all, Some("cup")).unwrap()).unwrap();
    assert_eq!(a["triangles"], b["triangles"]);
    assert_eq!(a["sceneBounds"], b["sceneBounds"]);
}
