//! What an edit costs (round 8): automatic detail kept local to a small thin
//! spot, look-alikes made with a move inside the shape, materials that keep
//! copies apart, and picture sizes that keep a pattern's pixels.
//! (Ropes kept by what they felt: `rope.rs`.)

use codeto3d_core as core;
use serde_json::{json, Value};

fn report(doc: &Value) -> Value {
    let s = core::parse_scene(&doc.to_string()).unwrap();
    serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap()
}

fn object<'a>(r: &'a Value, path: &str) -> &'a Value {
    r["objects"].as_array().unwrap().iter().find(|o| o["path"] == path).unwrap_or_else(|| panic!("no {path}"))
}

/// A big rounded slab with one small thin wall (a pocket cut 3.5 cm from its side):
/// finer cells all over would be millions; it keeps its cells and inspect says
/// where the thin spot is. A small bowl with thin walls still gets finer cells.
#[test]
fn a_small_thin_spot_does_not_make_a_big_object_fine() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.07}, "objects": [
        {"name": "slab", "shape": {"op": "subtract",
            "base": {"op": "box", "size": [8.0, 1.0, 8.0], "round": 0.2},
            "cuts": [{"op": "transform", "translate": [3.765, 0.5, 0], "child": {"op": "box", "size": [0.4, 1.0, 0.4]}}]}},
        {"name": "cup", "transform": {"translate": [0, 2, 0]}, "shape": {"op": "subtract",
            "base": {"op": "sphere", "radius": 0.3},
            "cuts": [{"op": "sphere", "radius": 0.27}, {"op": "transform", "translate": [0, 0.3, 0], "child": {"op": "box", "size": [1.0, 0.4, 1.0]}}]}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let t = std::time::Instant::now();
    let b = core::build_objects(&s, &mats).unwrap();
    let secs = t.elapsed().as_secs_f32();
    let slab = b.iter().find(|o| o.name == "slab").unwrap();
    let cup = b.iter().find(|o| o.name == "cup").unwrap();
    assert!((slab.voxel_size - 0.07).abs() < 1e-4, "the slab keeps its cells: {}", slab.voxel_size);
    let said = slab.thin.join("\n");
    assert!(said.contains("thin spot") && said.contains("cells of 0.07"), "{said}");
    assert!(cup.voxel_size < 0.03, "the cup's walls still get finer cells: {}", cup.voxel_size);
    assert!(secs < 60.0, "{secs} s");
}

/// Siblings that are one shape placed with a move inside each shape: each is
/// meshed on its own, and inspect says to place them with position(). With
/// position() they share one mesh and nothing is said.
#[test]
fn inspect_says_when_moved_shapes_could_share_a_mesh() {
    let gun = json!({"op": "union", "children": [
        {"op": "box", "size": [0.6, 0.2, 0.3]},
        {"op": "transform", "translate": [0.2, 0.2, 0], "rotate": [0, 0, 90], "child": {"op": "cylinder", "radius": 0.06, "height": 0.7}}
    ]});
    let moved: Vec<Value> = (0..3)
        .map(|k| json!({"name": format!("gun_{k}"), "shape": {"op": "transform", "translate": [0, 0, k as f32 * 1.5], "child": gun}}))
        .collect();
    let r = report(&json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": moved}));
    let w = object(&r, "gun_0")["warnings"].to_string();
    assert!(w.contains("3 objects (gun_0, gun_1, gun_2)") && w.contains(".position(x, y, z)"), "{w}");
    assert!(!object(&r, "gun_1")["warnings"].to_string().contains("same shape"), "said once");

    let placed: Vec<Value> = (0..3)
        .map(|k| json!({"name": format!("gun_{k}"), "transform": {"translate": [0, 0, k as f32 * 1.5]}, "shape": gun}))
        .collect();
    let r = report(&json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": placed}));
    assert!(!r.to_string().contains("only moved or turned"), "{}", object(&r, "gun_0")["warnings"]);
    assert_eq!(object(&r, "gun_1")["sameMeshAs"], "gun_0");
}

/// Copies whose materials follow the world and look different where they
/// stand (soot up to a height, each pot higher): inspect names the material
/// and the very part of it (wear, which layer and by what mask).
#[test]
fn inspect_names_the_layer_that_keeps_copies_apart() {
    let objects: Vec<Value> = (0..3)
        .map(|k| json!({"name": format!("pot_{k}"), "transform": {"translate": [k as f32, k as f32 * 0.1, 0]}, "shape": {"op": "sphere", "radius": 0.1}, "material": "iron"}))
        .collect();
    let r = report(&json!({"version": 2, "settings": {"voxelSize": 0.02, "textures": true},
        "materials": {"iron": {"color": "#333333", "wear": {"width": 0.01, "amount": 0.3},
            "layers": [{"name": "rust", "color": "#5a3420", "mask": {"kind": "noise", "scale": 0.1}},
                {"name": "soot", "color": "#101010", "mask": {"kind": "height", "from": 0.15, "to": 0.05}}]}},
        "objects": objects}));
    let w = object(&r, "pot_0")["warnings"].to_string();
    assert!(w.contains("3 copies") && w.contains("material \\\"iron\\\"") && w.contains("its wear") && w.contains("layer \\\"rust\\\" (masked by noise laid in world space)"), "{w}");
}

/// A material pattern keeps about three pixels across, even finer than the
/// object's own cells: 3 cm grain on an 8 m hull made with 7 cm cells got
/// 256 pixels (3.6 cm each); now up to the 1024 cap.
#[test]
fn an_automatic_picture_size_keeps_the_pattern() {
    let r = report(&json!({"version": 2, "settings": {"voxelSize": 0.07, "textures": true},
        "materials": {"planks": {"color": "#8a6a4a", "pattern": {"kind": "wood", "scale": 0.03}}},
        "objects": [{"name": "hull", "material": "planks", "shape": {"op": "box", "size": [1.5, 1.2, 8.0]}}]}));
    let o = object(&r, "hull");
    assert!(o["textureSize"].as_u64().unwrap() >= 1024, "{}", o["textureSize"]);
}
