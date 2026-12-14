//! Round 8 (greenhouse, orrery, night market): thin bent drawings made from
//! their outline, a group's material passed down, quieter and clearer
//! warnings, and quicker simplifying.

use std::collections::HashMap;

use codeto3d_core as core;
use core::BuiltObject;
use glam::Vec3;
use serde_json::{json, Value};

fn scene(doc: &Value) -> core::ir::Scene {
    core::parse_scene(&doc.to_string()).unwrap()
}

fn build(doc: &Value) -> Vec<BuiltObject> {
    let s = scene(doc);
    let mats = core::Materials::from_scene(&s).unwrap();
    core::build_objects(&s, &mats).unwrap()
}

fn inspect(doc: &Value) -> Value {
    serde_json::from_str(&core::inspect_json(&scene(doc)).unwrap()).unwrap()
}

fn warnings(r: &Value, path: &str) -> String {
    let o = r["objects"].as_array().unwrap().iter().find(|o| o["path"] == path).unwrap_or_else(|| panic!("no {path}"));
    o["warnings"].to_string()
}

/// Edges used by other than two triangles (0 for a closed surface).
fn open_edges(o: &BuiltObject) -> usize {
    // Welded by place: the export may split a vertex by side or material.
    let key = |i: u32| Vec3::from(o.mesh.positions[i as usize]).to_array().map(f32::to_bits);
    let mut count: HashMap<([u32; 3], [u32; 3]), i32> = HashMap::new();
    for t in o.mesh.indices.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (key(t[k]), key(t[(k + 1) % 3]));
            *count.entry(if a < b { (a, b) } else { (b, a) }).or_default() += 1;
        }
    }
    count.values().filter(|&&n| n != 2).count()
}

/// A leaf: a stroke 60 cm long, 4 cm wide, pushed out 4 mm and bent.
fn leaf(depth: f32) -> Value {
    json!({"op": "bend", "degreesPerUnit": 120, "child":
        {"op": "drawing", "depth": depth, "lines": [[[-0.3, 0.0, 0.04], [0.0, 0.02, 0.04], [0.3, 0.0, 0.01]]]}})
}

#[test]
fn a_thin_bent_drawing_is_made_from_its_outline() {
    // On cells of 5 mm a 4 mm leaf would come out torn on the grid (and took
    // minutes): made from its outline it is closed, light and on the shape.
    let doc = json!({"version": 2, "objects": [{"name": "leaf", "voxelSize": 0.005, "shape": leaf(0.004)}]});
    let t = std::time::Instant::now();
    let o = build(&doc).remove(0);
    let took = t.elapsed().as_secs_f32();
    let tris = o.mesh.indices.len() / 3;
    assert!(tris > 50 && tris < 6000, "{tris} triangles");
    assert_eq!(open_edges(&o), 0, "the leaf is not closed");
    let shape = o.shape.clone();
    for p in o.mesh.positions.iter().step_by(7) {
        let d = shape.dist(Vec3::from(*p));
        assert!(d.abs() <= 0.005 * 0.5, "a corner {d} off the leaf at {p:?}");
    }
    assert!(took < 20.0, "{took} s");
}

#[test]
fn a_thin_drawing_left_to_the_grid_is_warned_about_before_meshing() {
    // Twisted, it is not made from its outline: said at once.
    let doc = json!({"version": 2, "objects": [{"name": "ribbon", "voxelSize": 0.005, "shape":
        {"op": "twist", "degreesPerUnit": 90, "child": {"op": "drawing", "depth": 0.004, "lines": [[[-0.3, 0.0, 0.04], [0.3, 0.0, 0.04]]]}}}]});
    let w = warnings(&inspect(&doc), "ribbon");
    assert!(w.contains("only 0.004 thick") && w.contains("under 1.5 cells"), "{w}");
    // Plain (only bent), nothing to say.
    let doc = json!({"version": 2, "objects": [{"name": "leaf", "voxelSize": 0.005, "shape": leaf(0.004)}]});
    let w = warnings(&inspect(&doc), "leaf");
    assert!(!w.contains("under 1.5 cells"), "{w}");
}

#[test]
fn a_groups_material_passes_to_its_children() {
    let doc = json!({"version": 2, "materials": {"iron": {"color": "#333333"}, "brass": {"color": "#c9a046"}}, "objects": [
        {"name": "frame", "material": "iron", "children": [
            {"name": "bar", "shape": {"op": "box", "size": [1, 0.1, 0.1]}},
            {"name": "knob", "material": "brass", "shape": {"op": "sphere", "radius": 0.1}},
            {"name": "inner", "children": [{"name": "rod", "shape": {"op": "cylinder", "radius": 0.02, "height": 1}}]}
        ]}
    ]});
    let s = scene(&doc);
    let frame = &s.objects[0];
    let m = |o: &core::ir::Object| format!("{:?}", o.material);
    assert!(m(&frame.children[0]).contains("iron"), "{}", m(&frame.children[0]));
    assert!(m(&frame.children[1]).contains("brass"), "{}", m(&frame.children[1]));
    assert!(m(&frame.children[2].children[0]).contains("iron"), "{}", m(&frame.children[2].children[0]));
}

#[test]
fn a_small_part_resting_on_a_large_one_is_not_told_apart() {
    // A tie lying on a sack touches it along a line: meant.
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "sack", "transform": {"translate": [0, 1, 0]}, "shape": {"op": "union", "children": [
            {"op": "box", "size": [0.6, 0.4, 0.4]},
            {"op": "transform", "translate": [0, 0.21, 0], "child": {"op": "cylinder", "radius": 0.01, "height": 0.2}, "rotate": [0, 0, 90]}
        ]}}
    ]});
    let w = warnings(&inspect(&doc), "sack");
    assert!(!w.contains("only touch along a line"), "{w}");
}

#[test]
fn bump_warnings_agree() {
    // Bumps 3.8 cells across: the fix suggested must not bring on the
    // warning that shallow bumps are flattened (and the other way round).
    let bumpy = |freq: f32, amp: f32, tol: Option<f32>| {
        let mut o = json!({"name": "ball", "voxelSize": 0.0012, "shape": {"op": "displace", "amplitude": amp, "frequency": freq, "child": {"op": "sphere", "radius": 0.026}}});
        if let Some(t) = tol {
            o["tolerance"] = json!(t);
        }
        json!({"version": 2, "objects": [o]})
    };
    let w = warnings(&inspect(&bumpy(220.0, 0.0008, None)), "ball");
    assert!(w.contains("cells of"), "{w}");
    // It names a frequency and a tolerance; with both, neither warning.
    let num = |after: &str| -> f32 {
        let i = w.find(after).unwrap_or_else(|| panic!("no {after:?} in {w}")) + after.len();
        w[i..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect::<String>().parse().unwrap()
    };
    let (freq, tol) = (num("frequency of at most "), num(".tolerance("));
    let w2 = warnings(&inspect(&bumpy(freq, 0.0008, Some(tol))), "ball");
    assert!(!w2.contains("cells of 0.0012 across") && !w2.contains("flattened"), "{w2}");
}

#[test]
fn a_grouped_warning_names_the_dearest_first() {
    // Thin roundings on three plates, one much longer than the others (cut by
    // a big box, so the grid makes them: a rounded box alone is made from its
    // shape).
    let plate = |x: f32, len: f32| json!({"op": "transform", "translate": [x, 0.5, 0], "child": {"op": "intersect", "children": [
        {"op": "box", "size": [len, 0.3, 0.2], "round": 0.012}, {"op": "box", "size": [50, 50, 50]}]}});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [
        {"name": "a", "shape": plate(0.0, 0.4)},
        {"name": "b", "shape": plate(2.0, 3.0)},
        {"name": "c", "shape": plate(5.0, 0.4)}
    ]});
    let r = inspect(&doc);
    let rep = r["repeated"].as_array().unwrap_or_else(|| panic!("no repeated: {r}"));
    let says = rep.iter().find_map(|g| g["says"].as_str().filter(|s| s.contains("rounded edge"))).unwrap();
    assert!(says.starts_with("on 3 objects (b ~"), "{says}");
    assert!(says.contains("dearest first"), "{says}");
}
