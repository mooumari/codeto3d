//! Warnings that say where and what, once: found noisy or unclear in round 4.

use codeto3d_core as core;
use serde_json::{json, Value};

fn scene(doc: &Value) -> core::ir::Scene {
    core::parse_scene(&doc.to_string()).unwrap()
}

fn inspect(doc: &Value) -> Value {
    serde_json::from_str(&core::inspect_json(&scene(doc)).unwrap()).unwrap()
}

fn warnings(r: &Value, path: &str) -> String {
    let o = r["objects"].as_array().unwrap().iter().find(|o| o["path"] == path).unwrap_or_else(|| panic!("no {path}"));
    o["warnings"].to_string()
}

#[test]
fn the_same_warning_on_several_objects_is_said_once() {
    // Edges rounded by under one cell, on three objects (cut by a big box, so
    // the grid makes them: a rounded box alone is made from its shape).
    let plate = |x: f32, round: f32| json!({"op": "transform", "translate": [x, 0.5, 0], "child": {"op": "intersect", "children": [
        {"op": "box", "size": [0.4, 0.3, 0.2], "round": round}, {"op": "box", "size": [50, 50, 50]}]}});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [
        {"name": "a", "shape": plate(0.0, 0.012)},
        {"name": "b", "shape": plate(1.0, 0.015)},
        {"name": "c", "shape": plate(2.0, 0.012)},
        {"name": "d", "shape": plate(3.0, 0.0)}
    ]});
    let r = inspect(&doc);
    // Each keeps its own.
    assert!(warnings(&r, "a").contains("rounded edge"), "{}", warnings(&r, "a"));
    let rep = r["repeated"].as_array().unwrap_or_else(|| panic!("no repeated: {r}"));
    let g = rep.iter().find(|g| g["says"].as_str().unwrap().contains("rounded edge")).unwrap();
    assert_eq!(g["objects"], json!(["a", "b", "c"]));
    let says = g["says"].as_str().unwrap();
    // The dearest first, each with its extra triangles (all alike here).
    assert!(says.starts_with("on 3 objects (a ~"), "{says}");
    // Each item points back at the warning it stands for.
    for it in g["items"].as_array().unwrap() {
        let (o, w) = (it[0].as_u64().unwrap() as usize, it[1].as_u64().unwrap() as usize);
        assert!(r["objects"][o]["warnings"][w].as_str().unwrap().contains("rounded edge"));
    }
    assert_eq!(core::inspect::warning_kind("a", "a: 3 rounded edges of about 0.01 (first: 0.012)"), core::inspect::warning_kind("b", "b: 1 rounded edge of about 0.015 (first: 0.015)"));
    assert_ne!(core::inspect::warning_kind("a", r#"material "tin": pattern 2.0 mm"#), core::inspect::warning_kind("b", r#"material "gold": pattern 2.0 mm"#));
}

#[test]
fn a_point_on_purpose_is_not_too_thin() {
    // A tube tapering to a point (as tube() writes it: capsules end to end), and a
    // tapered capsule whose thick end shows.
    let claw = json!({"op": "union", "children": [
        {"op": "capsule", "from": [0, 0.5, 0], "to": [0.1, 0.55, 0], "radius": 0.03, "radiusEnd": 0.02},
        {"op": "capsule", "from": [0.1, 0.55, 0], "to": [0.18, 0.52, 0], "radius": 0.02, "radiusEnd": 0.008},
        {"op": "capsule", "from": [0.18, 0.52, 0], "to": [0.22, 0.47, 0], "radius": 0.008, "radiusEnd": 0.001}
    ]});
    let horn = json!({"op": "capsule", "from": [1, 0.5, 0], "to": [1.2, 0.7, 0], "radius": 0.04, "radiusEnd": 0.0});
    let whisker = json!({"op": "capsule", "from": [2, 0.5, 0], "to": [2.2, 0.5, 0], "radius": 0.004, "radiusEnd": 0.002});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [
        {"name": "claw", "shape": claw, "voxelSize": 0.02},
        {"name": "horn", "shape": horn, "voxelSize": 0.02},
        {"name": "whisker", "shape": whisker, "voxelSize": 0.02}
    ]});
    let r = inspect(&doc);
    assert!(!warnings(&r, "claw").contains("capsule"), "{}", warnings(&r, "claw"));
    assert!(!warnings(&r, "horn").contains("capsule"), "{}", warnings(&r, "horn"));
    // Thin all along: still said.
    assert!(warnings(&r, "whisker").contains("capsule"), "{}", warnings(&r, "whisker"));
}

#[test]
fn a_drawing_is_many_pieces_on_purpose() {
    // Two strokes that do not touch, like letters.
    let art = json!({"op": "drawing", "depth": 0.05, "lines": [[[-0.4, 0, 0.06], [-0.1, 0.2, 0.06]], [[0.2, 0, 0.06], [0.4, 0.2, 0.06]]]});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "carving", "transform": {"translate": [0, 1, 0]}, "shape": art},
        {"name": "ball_pair", "transform": {"translate": [3, 1, 0]}, "shape": {"op": "union", "children": [
            {"op": "sphere", "radius": 0.1},
            {"op": "transform", "translate": [0.5, 0, 0], "child": {"op": "sphere", "radius": 0.1}}
        ]}}
    ]});
    let r = inspect(&doc);
    let carving = r["objects"].as_array().unwrap().iter().find(|o| o["path"] == "carving").unwrap();
    assert_eq!(carving["pieces"], 2);
    assert!(!warnings(&r, "carving").contains("separate pieces"), "{}", warnings(&r, "carving"));
    assert!(warnings(&r, "ball_pair").contains("separate pieces"));
}

#[test]
fn a_group_inspected_through_one_part_gets_no_size_check() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "bike", "children": [
            {"name": "frame", "transform": {"translate": [0, 0.5, 0]}, "shape": {"op": "box", "size": [0.33, 0.2, 0.05]}},
            {"name": "wheel", "transform": {"translate": [0.6, 0.35, 0]}, "shape": {"op": "box", "size": [0.7, 0.7, 0.05]}}
        ]}
    ]});
    let s = scene(&doc);
    let r: Value = serde_json::from_str(&core::inspect_json_of(&s, Some("frame")).unwrap()).unwrap();
    assert!(!r.to_string().contains("a bike is usually"), "{r}");
    // Whole, the bike is judged (1.1 m: under its usual length).
    let r = inspect(&doc);
    assert!(warnings(&r, "bike").contains("a bike is usually"), "{}", warnings(&r, "bike"));
}

#[test]
fn parts_that_only_touch_along_a_line_are_told_apart() {
    // Two unnamed boxes edge to edge.
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "steps", "transform": {"translate": [0, 1, 0]}, "shape": {"op": "union", "children": [
            {"op": "box", "size": [0.4, 0.2, 0.3]},
            {"op": "transform", "translate": [0.4, 0.2, 0], "child": {"op": "box", "size": [0.4, 0.2, 0.3]}}
        ]}}
    ]});
    let w = warnings(&inspect(&doc), "steps");
    assert!(w.contains("only touch along a line"), "{w}");
    // Each box by its size and where it is (in the world).
    assert!(w.contains("a box (40 cm x 20 cm x 30 cm, middle at [0, 1, 0]) and a box (40 cm x 20 cm x 30 cm, middle at [0.4, 1.2, 0])"), "{w}");
}

#[test]
fn an_empty_intersect_is_named() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [
        {"name": "plan", "shape": {"op": "union", "children": [
            {"op": "box", "size": [1, 0.1, 1]},
            {"name": "floor", "op": "intersect", "children": [
                {"op": "box", "size": [1, 0.1, 1]},
                {"op": "transform", "translate": [0, 2, 0], "child": {"op": "box", "size": [1, 0.1, 1]}}
            ]}
        ]}},
        // Boxes that share space, but shapes that do not meet: also empty.
        {"name": "hollow", "transform": {"translate": [3, 0.6, 0]}, "shape": {"op": "union", "children": [
            {"op": "transform", "translate": [1, 0, 0], "child": {"op": "sphere", "radius": 0.2}},
            {"op": "intersect", "children": [
                {"op": "shell", "thickness": 0.02, "child": {"op": "sphere", "radius": 0.5}},
                {"op": "sphere", "radius": 0.2}
            ]}
        ]}},
        // A real intersect: nothing said.
        {"name": "lens", "transform": {"translate": [6, 0.5, 0]}, "shape": {"op": "intersect", "children": [
            {"op": "transform", "translate": [-0.1, 0, 0], "child": {"op": "sphere", "radius": 0.3}},
            {"op": "transform", "translate": [0.1, 0, 0], "child": {"op": "sphere", "radius": 0.3}}
        ]}}
    ]});
    let r = inspect(&doc);
    let w = warnings(&r, "plan");
    assert!(w.contains("floor:intersect: intersect makes nothing"), "{w}");
    assert!(w.contains("do not overlap anywhere"), "{w}");
    let w = warnings(&r, "hollow");
    assert!(w.contains("intersect makes nothing"), "{w}");
    assert!(!warnings(&r, "lens").contains("makes nothing"));
}

#[test]
fn a_floating_part_near_something_is_told_the_shortest_way() {
    // A knob 6 mm in front of a wall, 50 cm above the floor.
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "wall", "transform": {"translate": [0, 0.5, 0]}, "shape": {"op": "box", "size": [1, 1, 0.1]}},
        {"name": "knob", "transform": {"translate": [0, 0.55, 0.086]}, "shape": {"op": "sphere", "radius": 0.03}}
    ]});
    let r: Value = serde_json::from_str(&core::check_json(&scene(&doc), None, None).unwrap()).unwrap();
    let f = &r["floating"][0];
    let says = f["says"].as_str().unwrap();
    assert!(says.contains("move it toward -Z (back) 6"), "{says}");
    assert!(says.contains("to touch wall"), "{says}");
    assert!((f["nearest"]["gap"].as_f64().unwrap() - 0.006).abs() < 0.002, "{f}");
}

#[test]
fn a_rope_says_what_it_ended_inside() {
    // A tight rope straight through a wall: it cannot get round.
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "wall", "transform": {"translate": [0, 0.5, 0]}, "shape": {"op": "box", "size": [0.1, 1, 2]}},
        {"name": "line", "rope": {"from": [-0.5, 0.5, 0], "to": [0.5, 0.5, 0], "length": 1.0, "radius": 0.005}}
    ]});
    let r = inspect(&doc);
    let placed = r["placed"].to_string();
    assert!(placed.contains("ended inside wall;"), "{placed}");
}

#[test]
fn what_made_the_cells_smaller_is_named() {
    // Two thin plates (1.5 cm, about a cell) stacked 5 mm apart.
    let plate = |name: &str, y: f32| json!({"name": name, "op": "transform", "translate": [0, y, 0], "child": {"op": "box", "size": [0.4, 0.015, 0.3], "round": 0.004}});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.014}, "objects": [
        {"name": "shin", "transform": {"translate": [0, 1, 0]}, "shape": {"op": "union", "children": [
            plate("plate_a", 0.0), plate("plate_b", 0.02),
            {"name": "web", "op": "transform", "translate": [0, 0.02, -0.17], "child": {"op": "box", "size": [0.4, 0.09, 0.04], "round": 0.004}}
        ]}}
    ]});
    let r = inspect(&doc);
    let o = &r["objects"][0];
    let auto = o["autoDetail"].as_str().unwrap();
    assert!(auto.contains("a wall 1.5 cm thick in part \"plate_"), "{auto}");
    // (Measured on the finer grid: about 5 mm.)
    assert!(auto.contains("a gap of 4.") || auto.contains("a gap of 5"), "{auto}");
    let w = warnings(&r, "shin");
    assert!(w.contains("or gaps between two parts") && w.contains("a gap of"), "{w}");
}

#[test]
fn a_colored_part_without_a_material_is_not_called_white() {
    // Body: colored, no material. Lid: a material. Knob: neither (really plain).
    let lid = json!({"op": "material", "material": "steel", "child": {"op": "transform", "translate": [0, 0.45, 0], "child": {"op": "box", "size": [0.5, 0.1, 0.5]}}});
    let body = json!({"op": "color", "color": "#a9bfd4", "child": {"op": "transform", "translate": [0, 0.2, 0], "child": {"op": "box", "size": [0.5, 0.4, 0.5]}}});
    let knob = json!({"op": "transform", "translate": [0, 0.55, 0], "child": {"op": "box", "size": [0.1, 0.1, 0.1]}});
    let doc = |parts: Vec<Value>| json!({"version": 2, "settings": {"voxelSize": 0.02}, "materials": {"steel": {"color": "#888888", "metallic": 1}},
        "objects": [{"name": "tin", "shape": {"op": "union", "children": parts}}]});
    let r = inspect(&doc(vec![lid.clone(), body.clone()]));
    assert!(!warnings(&r, "tin").contains("no material"), "{}", warnings(&r, "tin"));
    let r = inspect(&doc(vec![lid, body, knob]));
    assert!(warnings(&r, "tin").contains("no material"), "{}", warnings(&r, "tin"));
}

#[test]
fn thinness_counts_scales_axis_by_axis() {
    // A capsule 2.2 cm wide, squashed to 0.3 on x then stretched back on x and
    // squashed on y: 6.6 mm thick (3.3 voxels), not 0.09 of its width.
    let strap = json!({"op": "transform", "scale": [3.333333, 0.3, 1], "child":
        {"op": "transform", "scale": [0.3, 1, 1], "child":
            {"op": "capsule", "from": [0, 0, -0.2], "to": [0, 0, 0.2], "radius": 0.011}}});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.002}, "objects": [{"name": "strap", "shape": strap}]});
    let w = warnings(&inspect(&doc), "strap");
    assert!(!w.contains("voxels across"), "{w}");
}

#[test]
fn on_surface_sideways_says_which_way_it_looks() {
    // A wide plate put sideways (dir -x) onto a small block: most of it is over nothing.
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [{"name": "o", "shape": {"op": "union", "children": [
        {"op": "box", "size": [0.1, 0.1, 0.1]},
        {"op": "onSurface", "dir": [-1, 0, 0], "target": {"op": "box", "size": [0.1, 0.1, 0.1]},
         "child": {"op": "transform", "translate": [0.5, 0, 0], "child": {"op": "box", "size": [0.02, 0.4, 0.4]}}}
    ]}}]});
    let w = warnings(&inspect(&doc), "o");
    assert!(w.contains("seen along dir [-1, 0, 0]") && !w.contains("seen from above"), "{w}");
}

/// `box(...).material(leather).color(c)`: the leather has a color of its own,
/// inner colors win, so the outer color shows nowhere. Say so, and how to do
/// it; the color put inside the material does show. A color around a part
/// without its own color (a plain box beside it) is not warned about.
#[test]
fn an_outer_color_over_a_colored_material_is_said_to_change_nothing() {
    let doc = |shape: Value| json!({"version": 2, "settings": {"voxelSize": 0.02},
        "materials": {"leather": {"color": "#ffffff", "roughness": 0.6}},
        "objects": [{"name": "b", "shape": shape}]});
    let book = json!({"op": "material", "material": "leather", "child": {"op": "box", "size": [0.2, 0.3, 0.05]}});
    let outer = json!({"op": "color", "color": "#6b1a1a", "child": book});
    let w = warnings(&inspect(&doc(outer.clone())), "b");
    assert!(w.contains("changes nothing") && w.contains("leather") && w.contains(".material(m)"), "{w}");
    // Mixed: one part takes the outer color, so it does something.
    let mixed = json!({"op": "color", "color": "#6b1a1a", "child": {"op": "union", "children": [book, {"op": "box", "size": [0.1, 0.1, 0.1]}]}});
    assert!(!warnings(&inspect(&doc(mixed)), "b").contains("changes nothing"));
    // The way it says: the color inside the material shows.
    let inside = json!({"op": "material", "material": "leather", "child": {"op": "color", "color": "#6b1a1a", "child": {"op": "box", "size": [0.2, 0.3, 0.05]}}});
    let s = scene(&doc(inside));
    let mats = core::Materials::from_scene(&s).unwrap();
    let o = core::build_objects(&s, &mats).unwrap().remove(0);
    let c = o.field.probe().sample(glam::Vec3::new(0.0, 0.0, 0.02)).c;
    assert!((c.x - c.y) > 0.05, "reddish, not the leather's white: {c:?}");
}

#[test]
fn every_thin_flange_is_counted_even_when_it_broke_into_beads() {
    // Round 8: five ribs with a T flange 1.2 cm thick at cells of 2 cm. The
    // flanges mesh as strings of beads, which leave no wall for the mesh to
    // measure; the field still has them.
    let shape: Value = serde_json::from_str(r#"{"op":"slice","child":{"op":"union","children":[{"op":"subtract","base":{"op":"transform","child":{"op":"cylinder","radius":0.64,"height":2.4,"round":0},"rotate":[0,0,90]},"cuts":[{"op":"transform","child":{"op":"cylinder","radius":0.6,"height":2.8,"round":0},"rotate":[0,0,90]}]},{"op":"repeat","child":{"op":"union","children":[{"op":"subtract","base":{"op":"transform","child":{"op":"cylinder","radius":0.61,"height":0.04,"round":0},"rotate":[0,0,90]},"cuts":[{"op":"transform","child":{"op":"cylinder","radius":0.52,"height":0.2,"round":0},"rotate":[0,0,90]}]},{"op":"subtract","base":{"op":"transform","child":{"op":"cylinder","radius":0.532,"height":0.1,"round":0},"rotate":[0,0,90]},"cuts":[{"op":"transform","child":{"op":"cylinder","radius":0.52,"height":0.2,"round":0},"rotate":[0,0,90]}]}]},"spacing":[0.5,0,0],"count":[5,1,1]}]},"normal":[0,0,1],"offset":0.2}"#).unwrap();
    let doc = json!({"version": 2, "objects": [{"name": "hull", "shape": shape, "voxelSize": 0.02}]});
    let w = warnings(&inspect(&doc), "hull");
    assert!(w.contains("walls thinner than about 1.5 voxels in 5 area(s), about 1.2 cm thick"), "{w}");
    assert!(w.contains("around [-0.5") && w.contains("around [0.49") && w.contains("around [1.0"), "{w}");
}
