//! Helper checks: real-world sizes and left/right symmetry, reported by inspect.

use codeto3d_core as core;
use serde_json::{json, Value};

fn inspect(doc: &Value) -> Value {
    let s = core::parse_scene(&doc.to_string()).unwrap();
    serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap()
}

fn warnings(r: &Value, path: &str) -> String {
    let o = r["objects"].as_array().unwrap().iter().find(|o| o["path"] == path).unwrap_or_else(|| panic!("no {path}"));
    o["warnings"].to_string()
}

#[test]
fn strange_sizes_are_named() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [
        // Typed in centimeters: 90 "meters" tall.
        {"name": "chair", "shape": {"op": "box", "size": [45, 90, 45]}, "voxelSize": 1.0},
        {"name": "dining_chair_2", "transform": {"translate": [200, 0, 0]}, "shape": {"op": "box", "size": [0.45, 0.9, 0.45]}},
        // A group: measured with its children.
        {"name": "table", "transform": {"translate": [300, 0, 0]}, "children": [
            {"name": "top", "transform": {"translate": [0, 0.75, 0]}, "shape": {"op": "box", "size": [1.4, 0.04, 0.8]}},
            {"name": "table_leg", "transform": {"translate": [0.6, 0.37, 0.3]}, "shape": {"op": "box", "size": [0.05, 0.74, 0.05]}}
        ]},
        {"name": "cup", "transform": {"translate": [400, 0, 0]}, "shape": {"op": "cylinder", "radius": 0.4, "height": 0.9}}
    ]});
    let r = inspect(&doc);
    let w = warnings(&r, "chair");
    assert!(w.contains("a chair is usually") && w.contains("centimeters"), "{w}");
    assert!(!warnings(&r, "dining_chair_2").contains("size:"));
    assert!(!warnings(&r, "table").contains("size:"), "{}", warnings(&r, "table"));
    // "table_leg" is a leg, not a table.
    assert!(!warnings(&r, "table/table_leg").contains("size:"));
    assert!(warnings(&r, "cup").contains("a cup is usually"));
}

#[test]
fn a_part_on_one_side_out_of_place_is_named() {
    let ear = |x: f32, y: f32, name: &str| json!({"op": "transform", "translate": [x, y, 0], "name": name, "child": {"op": "sphere", "radius": 0.04}});
    let head = |dy: f32| json!({"op": "union", "smooth": 0.01, "children": [{"op": "sphere", "radius": 0.12}, ear(0.12, 0.08 + dy, "ear_l"), ear(-0.12, 0.08, "ear_r")]});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.004}, "objects": [
        {"name": "even", "shape": head(0.0)},
        {"name": "slip", "transform": {"translate": [1, 0, 0]}, "shape": head(0.006)}
    ]});
    let r = inspect(&doc);
    assert!(!warnings(&r, "even").contains("symmetry"), "{}", warnings(&r, "even"));
    let w = warnings(&r, "slip");
    assert!(w.contains("ear_l is 6 mm higher than ear_r"), "{w}");
}

#[test]
fn a_one_sided_bit_is_reported_not_warned() {
    // A box with a small bump on its left only: maybe a slip, maybe a button.
    let bumpy = json!({"op": "union", "children": [{"op": "box", "size": [0.4, 0.4, 0.4]},
        {"op": "transform", "translate": [0.12, 0.2, 0.1], "child": {"op": "sphere", "radius": 0.02}}]});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.004}, "objects": [{"name": "block", "shape": bumpy}]});
    let r = inspect(&doc);
    let sym = &r["objects"][0]["symmetry"];
    assert!(sym["same"].as_f64().unwrap() > 0.98, "{sym}");
    assert!(sym["sticksOutAt"].as_str().unwrap().contains("around [0.1"), "{sym}");
    assert!(!warnings(&r, "block").contains("symmetry"));
}

#[test]
fn sibling_objects_named_left_and_right_are_compared() {
    let eye = |name: &str, x: f32, y: f32| json!({"name": name, "transform": {"translate": [x, y, 0.1]}, "shape": {"op": "sphere", "radius": 0.02}});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.004}, "objects": [
        {"name": "head", "transform": {"translate": [0.5, 1, 0]}, "shape": {"op": "sphere", "radius": 0.12}, "children": [eye("eye_l", 0.05, 0.03), eye("eye_r", -0.05, 0.034)]},
        {"name": "arm_l", "transform": {"translate": [0.3, 0, 0]}, "shape": {"op": "box", "size": [0.1, 0.5, 0.1]}},
        {"name": "arm_r", "transform": {"translate": [-0.3, 0, 0]}, "shape": {"op": "box", "size": [0.1, 0.5, 0.1]}}
    ]});
    let r = inspect(&doc);
    let w = warnings(&r, "head/eye_l");
    assert!(w.contains("eye_l is 4 mm lower than eye_r"), "{w}");
    assert!(!warnings(&r, "arm_l").contains("symmetry"), "{}", warnings(&r, "arm_l"));
}

#[test]
fn a_thin_plate_warns_but_one_sunk_into_a_board_does_not() {
    // Text cut to depth uses a thin slab, and its letters sit half sunk into a
    // board: only a low bump shows, so a thin box by its written size is not
    // always a thin plate. (The lone plate cut by a big box: a box alone,
    // rounded or not, is made exactly from its shape, never ragged, and needs
    // no warning.)
    let r = inspect(&json!({ "version": 2, "objects": [
        { "name": "lone", "voxelSize": 0.01, "shape": { "op": "intersect", "children": [{ "op": "box", "size": [0.5, 0.5, 0.01], "round": 0.001 }, { "op": "box", "size": [50, 50, 50] }] } },
        { "name": "plain", "voxelSize": 0.01, "shape": { "op": "box", "size": [0.5, 0.5, 0.01] } },
        { "name": "sunk", "voxelSize": 0.01, "shape": { "op": "union", "children": [
            { "op": "box", "size": [0.5, 0.5, 0.1] },
            { "op": "transform", "translate": [0, 0, 0.05], "child": { "op": "box", "size": [0.3, 0.3, 0.01] } }
        ]}}
    ]}));
    // (Said by its written size, or as found on the grid.)
    let lone = warnings(&r, "lone");
    assert!(lone.contains("box side") || lone.contains("walls thinner"), "{lone}");
    assert!(!warnings(&r, "sunk").contains("box side"), "{}", warnings(&r, "sunk"));
    assert!(!warnings(&r, "plain").contains("box side"), "{}", warnings(&r, "plain"));
}

#[test]
fn small_sealed_bubbles_go_without_a_warning_big_ones_warn() {
    // A pocket closed inside the solid cannot be seen. A small one (a few cells)
    // is removed quietly; a big one is still a mistake worth naming.
    let hollow = |r: f64| json!({ "op": "subtract",
        "base": { "op": "box", "size": [0.6, 0.6, 0.6] },
        "cuts": [{ "op": "sphere", "radius": r }]
    });
    let r = inspect(&json!({ "version": 2, "objects": [
        { "name": "small", "voxelSize": 0.01, "shape": hollow(0.012) },
        { "name": "big", "voxelSize": 0.01, "shape": hollow(0.1) }
    ]}));
    assert!(!warnings(&r, "small").contains("hollow"), "{}", warnings(&r, "small"));
    assert!(warnings(&r, "big").contains("hollow"), "{}", warnings(&r, "big"));
}
