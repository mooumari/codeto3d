//! Levels of detail: lower-detail meshes for far away, written as glTF MSFT_lod.

use codeto3d_core as core;
use serde_json::{json, Value};

fn glb_json(glb: &[u8]) -> Value {
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&glb[20..20 + len]).unwrap()
}

fn tris(doc: &Value, mesh: u64) -> u64 {
    doc["meshes"][mesh as usize]["primitives"].as_array().unwrap().iter().map(|p| doc["accessors"][p["indices"].as_u64().unwrap() as usize]["count"].as_u64().unwrap() / 3).sum()
}

#[test]
fn lods_are_smaller_meshes_listed_on_the_node() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "ball", "transform": {"translate": [0, 0.3, 0]}, "shape": {"op": "sphere", "radius": 0.3}, "lods": [0.5, 0.1]},
        // With children: the mesh moves to a child node that carries the levels.
        {"name": "lamp", "transform": {"translate": [2, 0, 0]}, "shape": {"op": "cylinder", "radius": 0.1, "height": 1}, "lods": [0.3],
         "children": [{"name": "shade", "transform": {"translate": [0, 0.6, 0]}, "shape": {"op": "sphere", "radius": 0.2}}]},
        {"name": "plain", "transform": {"translate": [-2, 0.2, 0]}, "shape": {"op": "sphere", "radius": 0.2}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let doc = glb_json(&core::build_glb(&s).unwrap());
    assert!(doc["extensionsUsed"].as_array().unwrap().iter().any(|e| e == "MSFT_lod"));
    assert!(!doc["extensionsRequired"].as_array().is_some_and(|r| r.iter().any(|e| e == "MSFT_lod")));
    let nodes = doc["nodes"].as_array().unwrap();
    let node = |n: &str| nodes.iter().find(|x| x["name"] == n).unwrap_or_else(|| panic!("no node {n}"));
    let ball = node("ball");
    let ids: Vec<u64> = ball["extensions"]["MSFT_lod"]["ids"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
    assert_eq!(ids.len(), 2);
    let full = tris(&doc, ball["mesh"].as_u64().unwrap());
    let l1 = tris(&doc, nodes[ids[0] as usize]["mesh"].as_u64().unwrap());
    let l2 = tris(&doc, nodes[ids[1] as usize]["mesh"].as_u64().unwrap());
    assert!(l1 < full && l2 < l1, "{full} {l1} {l2}");
    assert!((l1 as f32) < full as f32 * 0.6 && (l2 as f32) < full as f32 * 0.15, "{full} {l1} {l2}");
    // A level sits where the object does, and is not in the scene tree.
    assert_eq!(nodes[ids[0] as usize]["translation"], ball["translation"]);
    assert_eq!(nodes[ids[0] as usize]["name"], "ball_LOD1");
    let in_tree = |i: u64| nodes.iter().any(|n| n["children"].as_array().is_some_and(|c| c.iter().any(|x| x == i))) || doc["scenes"][0]["nodes"].as_array().unwrap().iter().any(|x| x == i);
    assert!(!in_tree(ids[0]) && !in_tree(ids[1]));
    assert_eq!(ball["extras"]["MSFT_screencoverage"].as_array().unwrap().len(), 3);
    // The lamp keeps its child; its mesh and levels sit on lamp_LOD0.
    let lamp = node("lamp");
    assert!(lamp.get("mesh").is_none());
    let holder = node("lamp_LOD0");
    assert_eq!(holder["extensions"]["MSFT_lod"]["ids"].as_array().unwrap().len(), 1);
    assert!(holder.get("translation").is_none());
    assert!(lamp["children"].as_array().unwrap().len() == 2);
    assert!(node("plain").get("extensions").is_none());
}

#[test]
fn scene_lods_apply_to_every_object_and_bad_shares_are_errors() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01, "lods": [0.25]}, "objects": [
        {"name": "a", "shape": {"op": "sphere", "radius": 0.2}},
        {"name": "b", "transform": {"translate": [1, 0, 0]}, "shape": {"op": "sphere", "radius": 0.2}, "lods": [0.5, 0.2]}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let built = core::build_objects(&s, &mats).unwrap();
    assert_eq!(built[0].lods.len(), 1);
    assert_eq!(built[1].lods.len(), 2);
    for bad in [json!([0.5, 0.6]), json!([1.0]), json!([0.0]), json!([])] {
        let d = json!({"version": 2, "objects": [{"name": "a", "shape": {"op": "sphere", "radius": 0.2}, "lods": bad}]});
        let e = core::parse_scene(&d.to_string()).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("a: lods"), "{bad}: {e}");
    }
}

#[test]
fn levels_keep_the_shape() {
    // A hollow vase with thin walls and a tiny cube: no level may cross itself or
    // lose much volume, and a level that cannot get simpler is left out.
    let vase = json!({"op": "shell", "thickness": 0.01, "child": {"op": "union", "smooth": 0.06, "children": [
        {"op": "sphere", "radius": 0.15},
        {"op": "transform", "translate": [0, 0.17, 0], "child": {"op": "cylinder", "radius": 0.05, "height": 0.2}}]}});
    let vase = json!({"op": "subtract", "base": vase, "cuts": [{"op": "transform", "translate": [0, 0.3, 0], "child": {"op": "cylinder", "radius": 0.04, "height": 0.1}}]});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.004}, "objects": [
        {"name": "vase", "shape": vase, "lods": [0.5, 0.2, 0.05]},
        {"name": "cube", "transform": {"translate": [1, 0, 0]}, "shape": {"op": "box", "size": [0.2, 0.2, 0.2]}, "lods": [0.5, 0.1]}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let built = core::build_objects(&s, &mats).unwrap();
    let volume = |m: &core::mesh::Mesh| -> f32 {
        m.indices.chunks_exact(3).map(|t| {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| glam::Vec3::from(m.positions[i as usize]));
            a.dot(b.cross(c)) / 6.0
        }).sum()
    };
    let vase = &built[0];
    assert!(!vase.lods.is_empty());
    let full = core::crossing::self_crossings(&vase.mesh, usize::MAX);
    let mut last = vase.mesh.triangle_count();
    for (l, level) in vase.lods.iter().zip(&vase.lod_levels) {
        assert!(core::crossing::self_crossings(l, usize::MAX) <= full, "level {level} crosses itself");
        assert!((volume(l) / volume(&vase.mesh) - 1.0).abs() < 0.1);
        assert!(l.triangle_count() as f32 <= last as f32 * 0.8);
        last = l.triangle_count();
    }
    // The cube is already as simple as it gets.
    assert!(built[1].lods.is_empty(), "{:?}", built[1].lods.iter().map(|m| m.triangle_count()).collect::<Vec<_>>());
    assert_eq!(built[1].lods_asked, 2);
}
