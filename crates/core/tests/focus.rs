//! Placing for one object (`--object`): only the steps that move it run, and
//! ropes, scatters and steps it does not depend on are left out. What is asked
//! for must come out exactly as when the whole scene is placed.

use codeto3d_core as core;
use serde_json::{json, Value};

fn bx(name: &str, size: [f32; 3], at: [f32; 3]) -> Value {
    json!({"name": name, "transform": {"translate": at}, "shape": {"op": "box", "size": size}})
}

fn with_place(mut o: Value, steps: Value) -> Value {
    o["place"] = steps;
    o
}

/// A room: a table on the ground with a cup on it, a crate that settles, two
/// books dropped together, a lamp pushed against a wall, a cart (a group,
/// placed, with a box placed on its base), a rope between two posts and
/// pebbles scattered on the ground.
fn room(voxel: Option<f32>) -> Value {
    let mut settings = json!({});
    if let Some(v) = voxel {
        settings["voxelSize"] = json!(v);
    }
    json!({"version": 2, "settings": settings, "objects": [
        bx("ground", [4.0, 0.1, 4.0], [0.0, -0.05, 0.0]),
        bx("wall", [0.1, 1.0, 2.0], [1.6, 0.5, 0.0]),
        with_place(bx("table", [0.8, 0.6, 0.5], [0.0, 0.9, 0.0]), json!([{"onTop": {"target": "ground"}}])),
        with_place(bx("cup", [0.08, 0.1, 0.08], [0.1, 1.5, 0.05]), json!([{"onTop": {"target": "table"}}])),
        {"name": "crate", "transform": {"translate": [-1.0, 0.8, 0.6], "rotate": [10, 0, 25]}, "shape": {"op": "box", "size": [0.3, 0.3, 0.3]}, "place": [{"settle": {}}]},
        with_place(bx("book_a", [0.2, 0.04, 0.15], [-0.1, 1.8, -0.1]), json!([{"drop": {}}])),
        with_place(bx("book_b", [0.2, 0.04, 0.15], [-0.15, 2.0, -0.12]), json!([{"drop": {}}])),
        with_place(bx("lamp", [0.1, 0.3, 0.1], [1.0, 0.15, 0.5]), json!([{"against": {"target": "wall", "dir": [1, 0, 0]}}])),
        {"name": "cart", "transform": {"translate": [-1.0, 0.5, -1.0]}, "place": [{"onTop": {"target": "ground"}}], "children": [
            bx("base", [0.5, 0.1, 0.4], [0.0, 0.0, 0.0]),
            with_place(bx("box", [0.15, 0.15, 0.15], [0.05, 0.4, 0.0]), json!([{"onTop": {"target": "cart/base"}}]))
        ]},
        bx("post_a", [0.05, 1.2, 0.05], [-1.5, 0.6, 1.5]),
        bx("post_b", [0.05, 1.2, 0.05], [0.5, 0.6, 1.5]),
        {"name": "line", "rope": {"from": [-1.5, 1.2, 1.5], "to": [0.5, 1.2, 1.5], "length": 2.3, "radius": 0.01}},
        {"name": "pebble", "transform": {"translate": [5, 5, 5]}, "shape": {"op": "ellipsoid", "radii": [0.05, 0.025, 0.035]},
            "scatter": {"count": 12, "on": "ground", "gap": 0.01}}
    ]})
}

fn object<'a>(objs: &'a [core::ir::Object], path: &str) -> Option<&'a core::ir::Object> {
    let (first, rest) = match path.split_once('/') {
        Some((a, b)) => (a, Some(b)),
        None => (path, None),
    };
    let o = objs.iter().find(|o| o.name == first)?;
    match rest {
        None => Some(o),
        Some(r) => object(&o.children, r),
    }
}

fn png(s: &core::Scene, focus: &str) -> Vec<u8> {
    core::render_png(s, &core::RenderOptions { size: 96, focus: Some(focus.into()), ..Default::default() }).unwrap()
}

#[test]
fn an_asked_object_comes_out_as_in_the_whole_scene() {
    // Nothing kept between runs: each placing is worked out.
    std::env::set_var("CODETO3D_NO_CACHE", "1");
    let doc = room(Some(0.01)).to_string();
    let full = core::parse_scene(&doc).unwrap();
    for name in ["table", "cup", "crate", "book_a", "book_b", "lamp", "cart", "box", "cart/box", "wall", "ground"] {
        let only = core::parse_scene_for(&doc, Some(name), true).unwrap();
        let (a, b) = (object(&full.objects, if name == "box" { "cart/box" } else { name }).unwrap(), object(&only.objects, if name == "box" { "cart/box" } else { name }).unwrap());
        assert_eq!(serde_json::to_string(a).unwrap(), serde_json::to_string(b).unwrap(), "{name}");
        // The rope and the scatter were left out (they do not touch it).
        assert!(object(&only.objects, "line").unwrap().shape.is_none(), "{name}: the rope was made");
        assert!(object(&only.objects, "pebble").is_some(), "{name}: the pebbles were scattered");
        assert_eq!(core::inspect_json_of(&full, Some(name)).unwrap(), core::inspect_json_of(&only, Some(name)).unwrap(), "{name}");
        assert_eq!(png(&full, name), png(&only, name), "{name}");
    }
    // A cup on the table needs only the table's step and its own; the crate
    // and the books (drops and settles land on anything) were not placed.
    let only = core::parse_scene_for(&doc, Some("cup"), true).unwrap();
    assert!(!object(&only.objects, "crate").unwrap().place.is_empty(), "the crate was placed for the cup");
    assert!(object(&only.objects, "table").unwrap().place.is_empty());
}

#[test]
fn what_could_change_places_the_whole_scene() {
    std::env::set_var("CODETO3D_NO_CACHE", "1");
    // The rope itself, the scattered copies (named only after scattering),
    // and a scene whose voxel size comes from everything placed.
    let doc = room(Some(0.01)).to_string();
    let full = core::parse_scene(&doc).unwrap();
    let rope = core::parse_scene_for(&doc, Some("line"), true).unwrap();
    assert!(object(&rope.objects, "line").unwrap().shape.is_some());
    assert_eq!(serde_json::to_string(&full.objects).unwrap(), serde_json::to_string(&rope.objects).unwrap());
    let copy = core::parse_scene_for(&doc, Some("pebble_3"), true).unwrap();
    assert!(object(&copy.objects, "pebble_3").is_some());
    let doc = room(None).to_string();
    let only = core::parse_scene_for(&doc, Some("cup"), true).unwrap();
    assert!(object(&only.objects, "line").unwrap().shape.is_some(), "no voxel size: the whole scene is placed");
}
