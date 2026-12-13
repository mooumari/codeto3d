//! Scatter: copies spread at random over a surface, resting on it, none
//! overlapping anything, the same every time.

use codeto3d_core as core;
use serde_json::{json, Value};

fn scene(v: Value) -> Result<core::Scene, String> {
    core::parse_scene(&v.to_string()).map_err(|e| e.to_string())
}

fn report(s: &core::Scene) -> Value {
    serde_json::from_str(&core::check_json(s, None, None).unwrap()).unwrap()
}

fn bx(name: &str, size: [f32; 3], at: [f32; 3]) -> Value {
    json!({"name": name, "transform": {"translate": at}, "shape": {"op": "box", "size": size}})
}

fn doc(objects: Vec<Value>) -> Value {
    json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": objects})
}

/// A 1.2 x 0.8 table top at 0.78 to 0.80 on four legs.
fn table() -> Value {
    json!({"name": "table", "shape": {"op": "union", "children": [
        {"op": "transform", "translate": [0, 0.79, 0], "child": {"op": "box", "size": [1.2, 0.02, 0.8]}, "name": "top"},
        {"op": "transform", "translate": [0.55, 0.39, 0.35], "child": {"op": "box", "size": [0.05, 0.78, 0.05]}, "name": "leg"},
        {"op": "transform", "translate": [-0.55, 0.39, 0.35], "child": {"op": "box", "size": [0.05, 0.78, 0.05]}, "name": "leg"},
        {"op": "transform", "translate": [0.55, 0.39, -0.35], "child": {"op": "box", "size": [0.05, 0.78, 0.05]}, "name": "leg"},
        {"op": "transform", "translate": [-0.55, 0.39, -0.35], "child": {"op": "box", "size": [0.05, 0.78, 0.05]}, "name": "leg"}]}})
}

fn pebble(scatter: Value) -> Value {
    json!({"name": "pebble", "transform": {"translate": [5, 5, 5]},
        "shape": {"op": "ellipsoid", "radii": [0.05, 0.025, 0.035]}, "scatter": scatter})
}

fn copies<'a>(s: &'a core::Scene, name: &str) -> Vec<&'a core::ir::Object> {
    s.objects.iter().filter(|o| o.name.starts_with(&format!("{name}_"))).collect()
}

#[test]
fn copies_rest_on_the_table_and_overlap_nothing() {
    let vase = json!({"name": "vase", "transform": {"translate": [0, 0.95, 0]}, "shape": {"op": "cylinder", "radius": 0.08, "height": 0.3}});
    let s = scene(doc(vec![table(), vase, pebble(json!({"count": 25, "on": "table", "gap": 0.01}))])).unwrap();
    let c = copies(&s, "pebble");
    assert_eq!(c.len(), 25);
    assert!(s.objects.iter().all(|o| o.name != "pebble"), "the pattern itself is gone");
    for o in &c {
        let t = o.transform.translate;
        // Resting on the top (0.80) with its half height 2.5 cm, within the table.
        assert!((t[1] - 0.825).abs() < 0.003, "{} at {t:?}", o.name);
        assert!(t[0].abs() <= 0.6 && t[2].abs() <= 0.4, "{} at {t:?}", o.name);
        assert!(o.scatter.is_none());
    }
    let r = report(&s);
    assert_eq!(r["overlaps"].as_array().unwrap().len(), 0, "{}", r["summary"]);
    assert_eq!(r["floating"].as_array().unwrap().len(), 0, "{}", r["summary"]);
    // At least 1 cm between pebbles and from the vase (minus the placing tolerance).
    for q in ["vase", "pebble_1"] {
        for o in &c {
            if o.name == q {
                continue;
            }
            let a: Value = serde_json::from_str(&core::query_json(&s, &json!({"between": [q, o.name]}).to_string()).unwrap()).unwrap();
            if let Some(g) = a[0]["gap"]["lower"].as_f64() {
                assert!(g >= 0.0095, "{q} and {}: {}", o.name, a[0]["says"]);
            }
        }
    }
    assert!(s.placed.iter().any(|p| p.contains("scattered 25 copies on table")), "{:?}", s.placed);
}

#[test]
fn the_same_seed_gives_the_same_copies_and_another_seed_others() {
    let make = |seed: u32| scene(doc(vec![table(), pebble(json!({"count": 8, "on": "table", "seed": seed}))])).unwrap();
    let pos = |s: &core::Scene| copies(s, "pebble").iter().map(|o| (o.transform.translate, o.transform.rotate)).collect::<Vec<_>>();
    assert_eq!(pos(&make(3)), pos(&make(3)));
    assert_ne!(pos(&make(3)), pos(&make(4)));
    // Turned: not all the same way.
    let s = make(3);
    let turns: Vec<f32> = copies(&s, "pebble").iter().map(|o| o.transform.rotate[1]).collect();
    assert!(turns.iter().any(|&y| (y - turns[0]).abs() > 1.0), "{turns:?}");
}

#[test]
fn on_the_ground_in_an_area_around_other_things() {
    let rock = bx("rock", [0.6, 0.4, 0.6], [0.0, 0.2, 0.0]);
    let s = scene(doc(vec![rock, pebble(json!({"count": 40, "area": [-1, -1, 1, 1], "gap": 0.02, "turn": false}))])).unwrap();
    let c = copies(&s, "pebble");
    assert_eq!(c.len(), 40);
    for o in &c {
        let t = o.transform.translate;
        assert!((t[1] - 0.025).abs() < 0.003 && t[0].abs() <= 1.0 && t[2].abs() <= 1.0, "{} at {t:?}", o.name);
        assert_eq!(o.transform.rotate, [0.0, 0.0, 0.0]);
        // Not under the rock, and 2 cm clear of it.
        assert!(t[0].abs() > 0.3 + 0.02 || t[2].abs() > 0.3 + 0.02, "{} at {t:?}", o.name);
    }
    assert_eq!(report(&s)["overlaps"].as_array().unwrap().len(), 0);
}

#[test]
fn too_many_is_an_error_unless_fill() {
    // 20 cm crates on a 1.2 x 0.8 table: at most 24 fit.
    let crate_ = |sc: Value| json!({"name": "crate", "shape": {"op": "box", "size": [0.2, 0.2, 0.2]}, "scatter": sc});
    let e = scene(doc(vec![table(), crate_(json!({"count": 40, "on": "table", "turn": false}))])).unwrap_err();
    assert!(e.contains("room for only") && e.contains("of 40"), "{e}");
    let s = scene(doc(vec![table(), crate_(json!({"count": 40, "on": "table", "turn": false, "fill": true}))])).unwrap();
    let n = copies(&s, "crate").len();
    assert!((6..=24).contains(&n), "{n}");
    assert_eq!(report(&s)["overlaps"].as_array().unwrap().len(), 0);
    assert!(s.placed[0].contains("room for only"), "{:?}", s.placed);
}

#[test]
fn inside_a_turned_parent_and_on_a_part() {
    // A shop group turned 90 degrees and moved; pebbles on its table's top part.
    let shop = json!({"name": "shop", "transform": {"translate": [3, 0, 1], "rotate": [0, 90, 0]},
        "children": [table(), pebble(json!({"count": 6, "on": "table#top"}))]});
    let s = scene(doc(vec![shop])).unwrap();
    let shop = &s.objects[0];
    let c: Vec<_> = shop.children.iter().filter(|o| o.name.starts_with("pebble_")).collect();
    assert_eq!(c.len(), 6);
    let r = report(&s);
    assert_eq!(r["overlaps"].as_array().unwrap().len(), 0, "{}", r["summary"]);
    assert_eq!(r["floating"].as_array().unwrap().len(), 0, "{}", r["summary"]);
    for o in c {
        // Local to the shop: on the table top, within it.
        let t = o.transform.translate;
        assert!((t[1] - 0.825).abs() < 0.003 && t[0].abs() <= 0.6 && t[2].abs() <= 0.4, "{} at {t:?}", o.name);
    }
}

#[test]
fn a_negative_gap_sinks_the_copies_in() {
    let s = scene(doc(vec![table(), pebble(json!({"count": 5, "on": "table", "gap": -0.01}))])).unwrap();
    let c = copies(&s, "pebble");
    assert_eq!(c.len(), 5);
    for o in &c {
        // Half height 2.5 cm above the top (0.80), sunk 1 cm.
        let t = o.transform.translate;
        assert!((t[1] - 0.815).abs() < 0.003, "{} at {t:?}", o.name);
    }
}

#[test]
fn mistakes_say_what_is_wrong() {
    let err = |objs: Vec<Value>| scene(doc(objs)).unwrap_err();
    assert!(err(vec![pebble(json!({"count": 3}))]).contains("`on`"));
    assert!(err(vec![table(), pebble(json!({"count": 3, "on": "nothing"}))]).contains("on:"));
    assert!(err(vec![table(), pebble(json!({"count": 0, "on": "table"}))]).contains("count"));
    let mut p = pebble(json!({"count": 3, "on": "table"}));
    p["place"] = json!([{"drop": {}}]);
    assert!(err(vec![table(), p]).contains("cannot have place steps"));
    let mut b = bx("box", [0.1, 0.1, 0.1], [0.0, 2.0, 0.0]);
    b["place"] = json!([{"onTop": {"target": "pebble"}}]);
    assert!(err(vec![table(), pebble(json!({"count": 3, "on": "table"})), b]).contains("scatter pattern"));
    assert!(err(vec![table(), bx("pebble_2", [0.1, 0.1, 0.1], [3.0, 0.05, 0.0]), pebble(json!({"count": 3, "on": "table"}))]).contains("already taken"));
}

#[test]
fn two_colored_patterns_one_after_another() {
    // Colors written inside objects are listed by path; the second pattern must see
    // the first one's copies (this crashed).
    let mut apple = json!({"name": "apple", "shape": {"op": "sphere", "radius": 0.04}, "material": {"color": "#c33"},
        "scatter": {"count": 4, "on": "table"}});
    apple["transform"] = json!({"translate": [0, 2, 0]});
    let mut p = pebble(json!({"count": 4, "on": "table"}));
    p["material"] = json!({"color": "#777"});
    let s = scene(doc(vec![table(), apple, p])).unwrap();
    assert_eq!(copies(&s, "apple").len(), 4);
    assert_eq!(copies(&s, "pebble").len(), 4);
    assert_eq!(report(&s)["overlaps"].as_array().unwrap().len(), 0);
}

#[test]
fn the_gap_is_kept_from_things_on_the_surface_and_a_floor_at_the_ground_is_fine() {
    // A vase as a child of the table: pebbles keep 5 cm from it.
    let mut t = table();
    t["children"] = json!([{"name": "vase", "transform": {"translate": [0, 0.95, 0]}, "shape": {"op": "cylinder", "radius": 0.08, "height": 0.3}}]);
    let s = scene(doc(vec![t, pebble(json!({"count": 10, "on": "table", "gap": 0.05}))])).unwrap();
    for o in copies(&s, "pebble") {
        let a: Value = serde_json::from_str(&core::query_json(&s, &json!({"between": ["table/vase", o.name]}).to_string()).unwrap()).unwrap();
        assert!(a[0]["gap"]["lower"].as_f64().unwrap() >= 0.0495, "{}", a[0]["says"]);
    }
    // A floor whose top is the ground: copies on the ground rest on it, with a gap.
    let s = scene(doc(vec![bx("floor", [3.0, 0.1, 3.0], [0.0, -0.05, 0.0]), pebble(json!({"count": 10, "area": [-1, -1, 1, 1], "gap": 0.02}))])).unwrap();
    assert_eq!(copies(&s, "pebble").len(), 10);
}

#[test]
fn copies_do_not_hang_off_edges() {
    // Books 30 cm long on a 25 cm deep shelf board: each must have most of its
    // footprint over the board.
    let shelf = bx("shelf", [1.0, 0.02, 0.25], [0.0, 1.0, 0.0]);
    let book = json!({"name": "book", "shape": {"op": "box", "size": [0.04, 0.2, 0.3]}, "scatter": {"count": 6, "on": "shelf", "fill": true}});
    let s = scene(doc(vec![shelf, book])).unwrap();
    let c = copies(&s, "book");
    assert!(!c.is_empty());
    for o in c {
        let t = o.transform.translate;
        assert!(t[0].abs() <= 0.5 && t[2].abs() <= 0.125, "{} at {t:?}", o.name);
    }
    // Something much bigger than the table does not balance on it.
    let big = json!({"name": "big", "shape": {"op": "box", "size": [2, 0.1, 2]}, "scatter": {"count": 1, "on": "table"}});
    assert!(scene(doc(vec![table(), big])).unwrap_err().contains("room for only 0"));
}

#[test]
fn naming_a_copy_too_early_explains_the_order() {
    let mut b = bx("box", [0.1, 0.1, 0.1], [0.0, 2.0, 0.0]);
    b["place"] = json!([{"onTop": {"target": "pebble_1"}}]);
    let e = scene(doc(vec![table(), pebble(json!({"count": 3, "on": "table"})), b])).unwrap_err();
    assert!(e.contains("would be a copy of the scatter pattern pebble"), "{e}");
}

#[test]
fn copies_sunk_by_a_negative_gap_are_overlaps_on_purpose() {
    let s = scene(doc(vec![table(), pebble(json!({"count": 12, "on": "table", "gap": -0.01}))])).unwrap();
    let r = report(&s);
    assert_eq!(r["overlaps"].as_array().unwrap().len(), 0, "{}", r["summary"]);
    assert!(r["setInto"].as_array().unwrap().len() >= 12, "{}", r["summary"]);
}
