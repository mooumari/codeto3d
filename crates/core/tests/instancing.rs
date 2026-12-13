//! Look-alike objects (scattered copies) are meshed once and share one mesh in
//! the file.

use codeto3d_core as core;
use serde_json::{json, Value};

fn glb_json(glb: &[u8]) -> Value {
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&glb[20..20 + len]).unwrap()
}

#[test]
fn scattered_copies_share_one_mesh() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "pebble", "shape": {"op": "sphere", "radius": 0.05}, "scatter": {"count": 12, "area": [-0.6, -0.6, 0.6, 0.6], "gap": 0.01}},
        // Look-alikes in a group, turned and moved, share; a scaled one does not.
        {"name": "group", "transform": {"translate": [3, 0, 0], "rotate": [0, 30, 0]}, "children": [
            {"name": "a", "transform": {"translate": [0, 0.05, 0]}, "shape": {"op": "sphere", "radius": 0.05}},
            {"name": "b", "transform": {"translate": [0.3, 0.05, 0], "rotate": [10, 0, 0]}, "shape": {"op": "sphere", "radius": 0.05}},
            {"name": "big", "transform": {"translate": [0.6, 0.1, 0], "scale": [2, 2, 2]}, "shape": {"op": "sphere", "radius": 0.05}}
        ]}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let built = core::build_objects(&s, &mats).unwrap();
    let names: Vec<&str> = built.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names.len(), 13, "{names:?}");
    // Each copy keeps its own name, path and place.
    assert!(built.iter().any(|b| b.path == "pebble_12"), "{names:?}");
    let g = built.iter().find(|b| b.name == "group").unwrap();
    assert_eq!(g.children.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["group/a", "group/b", "group/big"]);
    let doc = glb_json(&core::build_glb(&s).unwrap());
    let nodes = doc["nodes"].as_array().unwrap();
    let mesh_of = |n: &str| nodes.iter().find(|x| x["name"] == n).unwrap()["mesh"].as_u64().unwrap();
    let m = mesh_of("pebble_1");
    for k in 2..=12 {
        assert_eq!(mesh_of(&format!("pebble_{k}")), m);
    }
    // Look-alike siblings share (turned and moved), a scaled one does not.
    assert_eq!(mesh_of("a"), mesh_of("b"));
    assert_ne!(mesh_of("big"), mesh_of("a"), "scaled: its own mesh");
    // The pebbles are the same sphere as a and b (built apart, under another
    // parent): they match by their mesh too.
    assert_eq!(mesh_of("pebble_1"), mesh_of("a"));
    assert_eq!(doc["meshes"].as_array().unwrap().len(), 2);
}

#[test]
fn equal_inline_materials_and_pictures_are_written_once() {
    // Not look-alikes (scales differ), but the same color: one material.
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [
        {"name": "a", "shape": {"op": "sphere", "radius": 0.1}, "material": {"color": "#888070"}},
        {"name": "b", "transform": {"translate": [1, 0, 0], "scale": [1.5, 1.5, 1.5]}, "shape": {"op": "sphere", "radius": 0.1}, "material": {"color": "#888070"}},
        {"name": "c", "transform": {"translate": [2, 0, 0]}, "shape": {"op": "sphere", "radius": 0.1}, "material": {"color": "#ff0000"}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let d = glb_json(&core::build_glb(&s).unwrap());
    let names: Vec<&str> = d["materials"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["a", "c"]);

    // Baked copies far apart (nothing near either) bake the same pictures.
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02, "textures": {"size": 64}}, "objects": [
        {"name": "a", "shape": {"op": "box", "size": [0.2, 0.2, 0.2]}, "material": {"color": "#888070"}},
        {"name": "b", "transform": {"translate": [1, 0, 0]}, "shape": {"op": "box", "size": [0.2, 0.2, 0.2]}, "material": {"color": "#888070"}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let d = glb_json(&core::build_glb(&s).unwrap());
    let images = d["images"].as_array().unwrap().len();
    let textures = d["textures"].as_array().unwrap().len();
    assert_eq!(images, textures);
    assert!(images < 6, "{images} pictures for two objects");
}

/// Textures on by themselves (one patterned object): plain copies get no
/// pictures; copies with a part-space pattern share one mesh and one set of
/// pictures; copies with world layers share one set when they look alike
/// where they stand, and get pictures of their own when they do not (inspect
/// says why) but still share their vertices and triangles.
#[test]
fn baked_copies_share_unless_their_pictures_depend_on_place() {
    let copies = |name: &str, mat: &str, x: f32| {
        // Muddy copies stand higher each time: more or less of them in mud.
        let rise = if name == "muddy" { 0.1 } else { 0.0 };
        (0..3)
            .map(|k| json!({"name": format!("{name}_{k}"), "transform": {"translate": [x, rise * k as f32, k as f32]}, "shape": {"op": "sphere", "radius": 0.1}, "material": mat}))
            .collect::<Vec<_>>()
    };
    let mut objects = Vec::new();
    objects.extend(copies("plain", "petal", 0.0));
    objects.extend(copies("wood", "wood", 2.0));
    objects.extend(copies("mossy", "mossy", 4.0));
    objects.extend(copies("muddy", "muddy", 6.0));
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02},
        "materials": {
            "petal": {"color": "#c8202a", "roughness": 0.45},
            "wood": {"color": "#8a6a4a", "pattern": {"kind": "wood", "scale": 0.05}},
            "mossy": {"color": "#8a8a8a", "layers": [{"name": "moss", "color": "#4f6a28", "mask": {"kind": "noise", "scale": 0.1}}]},
            "muddy": {"color": "#8a8a8a", "layers": [{"name": "mud", "color": "#40301c", "mask": {"kind": "height", "from": 0.15, "to": 0.05}}]}
        },
        "objects": objects});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let d = glb_json(&core::build_glb(&s).unwrap());
    let nodes = d["nodes"].as_array().unwrap();
    let mesh_of = |n: &str| nodes.iter().find(|x| x["name"] == n).unwrap()["mesh"].as_u64().unwrap() as usize;
    let textured = |n: &str| {
        d["meshes"][mesh_of(n)]["primitives"].as_array().unwrap().iter().any(|p| {
            d["materials"][p["material"].as_u64().unwrap() as usize]["pbrMetallicRoughness"].get("baseColorTexture").is_some()
        })
    };
    // Plain: no pictures, one mesh.
    assert!(!textured("plain_0"));
    assert_eq!(mesh_of("plain_0"), mesh_of("plain_2"));
    assert_eq!(d["materials"][d["meshes"][mesh_of("plain_0")]["primitives"][0]["material"].as_u64().unwrap() as usize]["name"], "petal");
    // A part-space pattern: baked once, shared.
    assert!(textured("wood_0"));
    assert_eq!(mesh_of("wood_0"), mesh_of("wood_1"));
    assert_eq!(mesh_of("wood_0"), mesh_of("wood_2"));
    // World layers that look alike on each copy (moss noise on far-apart
    // spheres): one set of pictures.
    assert!(textured("mossy_0"));
    assert_eq!(mesh_of("mossy_0"), mesh_of("mossy_1"));
    assert_eq!(mesh_of("mossy_0"), mesh_of("mossy_2"));
    // World layers that differ (mud up to a height): each copy its own pictures...
    assert!(textured("muddy_0"));
    assert_ne!(mesh_of("muddy_0"), mesh_of("muddy_1"));
    assert_eq!(d["meshes"].as_array().unwrap().len(), 6);
    let prim = |n: &str| d["meshes"][mesh_of(n)]["primitives"][0].clone();
    let base_of = |n: &str| d["materials"][prim(n)["material"].as_u64().unwrap() as usize]["pbrMetallicRoughness"]["baseColorTexture"]["index"].clone();
    assert_ne!(base_of("muddy_0"), base_of("muddy_1"));
    // ...but one set of vertices and triangles, written once.
    for n in ["muddy_1", "muddy_2"] {
        assert_eq!(prim(n)["attributes"], prim("muddy_0")["attributes"], "{n}");
        assert_eq!(prim(n)["indices"], prim("muddy_0")["indices"], "{n}");
    }
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let report = |n: &str| r["objects"].as_array().unwrap().iter().find(|o| o["path"] == n).unwrap().clone();
    assert!(report("muddy_1")["ownPicturesInFile"].as_str().is_some_and(|w| w.contains("mesh is shared")), "{}", report("muddy_1"));
    assert!(report("mossy_1").get("ownPicturesInFile").is_none(), "{}", report("mossy_1"));

    let warnings = |n: &str| r["objects"].as_array().unwrap().iter().find(|o| o["path"] == n).unwrap()["warnings"].to_string();
    assert!(warnings("muddy_0").contains("3 copies") && warnings("muddy_0").contains("share one mesh") && warnings("muddy_0").contains("layer"), "{}", warnings("muddy_0"));
    assert!(!warnings("muddy_1").contains("copies"), "said once");
    assert!(!warnings("mossy_0").contains("copies"), "{}", warnings("mossy_0"));
    assert!(!warnings("wood_0").contains("copies"));
}

/// An object that is mostly many repeated copies of a small shape: inspect
/// suggests copies as objects of their own.
#[test]
fn inspect_suggests_objects_for_a_heavy_repeat() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.0015}, "objects": [
        {"name": "row", "shape": {"op": "repeat", "spacing": [0, 0, 0.2], "count": [1, 1, 40],
            "child": {"op": "torus", "majorRadius": 0.05, "minorRadius": 0.012}}},
        {"name": "few", "shape": {"op": "repeat", "spacing": [0, 0, 0.2], "count": [1, 1, 2],
            "child": {"op": "torus", "majorRadius": 0.05, "minorRadius": 0.012}}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let o = |n: &str| r["objects"].as_array().unwrap().iter().find(|o| o["path"] == n).unwrap().clone();
    let row = o("row");
    assert!(row["triangles"].as_u64().unwrap() >= 20_000, "{}", row["triangles"]);
    assert!(row["warnings"].to_string().contains("40 copies made with repeat"), "{}", row["warnings"]);
    assert!(!o("few")["warnings"].to_string().contains("repeat"));
}

/// The signed volume of a mesh (positive when its triangles face outward).
fn volume(m: &core::mesh::Mesh) -> f32 {
    m.indices.chunks_exact(3).map(|t| {
        let p = |i: u32| glam::Vec3::from(m.positions[i as usize]);
        p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0
    }).sum()
}

/// A mirrored copy (`scale([-1, 1, 1])`), even one carried by another bone,
/// is the same mesh in its own space: made once, and in the file the same mesh
/// under a mirrored node, which readers turn the right way out.
#[test]
fn mirrored_copies_share_one_mesh() {
    // A fin that is not symmetric in x: its mirror is a different shape.
    let fin = json!({"op": "extrude", "points": [[0, 0], [0.3, 0], [0.05, 0.2]], "depth": 0.05});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "body", "shape": {"op": "box", "size": [0.2, 0.2, 0.2]},
         "skeleton": {"bones": [
            {"name": "root", "head": [0, 0, 0], "tail": [0, 0.1, 0], "parts": []},
            {"name": "fin_l", "parent": "root", "head": [0.1, 0, 0], "tail": [0.4, 0, 0], "parts": []},
            {"name": "fin_r", "parent": "root", "head": [-0.1, 0, 0], "tail": [-0.4, 0, 0], "parts": []}]},
         "children": [
            {"name": "fin_l", "shape": fin, "transform": {"translate": [0.1, 0, 0]}, "attach": "fin_l"},
            {"name": "fin_r", "shape": fin, "transform": {"translate": [-0.1, 0, 0], "scale": [-1, 1, 1]}, "attach": "fin_r"}]},
        {"name": "fin_a", "shape": fin, "transform": {"translate": [1, 0, 0]}},
        {"name": "fin_b", "shape": fin, "transform": {"translate": [-1, 0, 0], "scale": [-1, 1, 1]}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let built = core::build_objects(&s, &mats).unwrap();
    let find = |n: &str| -> &core::BuiltObject {
        fn walk<'a>(b: &'a [core::BuiltObject], n: &str) -> Option<&'a core::BuiltObject> {
            b.iter().find_map(|o| if o.name == n { Some(o) } else { walk(&o.children, n) })
        }
        walk(&built, n).unwrap()
    };
    for (a, b) in [("fin_l", "fin_r"), ("fin_a", "fin_b")] {
        let (a, b) = (find(a), find(b));
        assert!(std::sync::Arc::ptr_eq(&a.field, &b.field), "{} made again", b.name);
        assert_eq!(b.transform.scale, [-1.0, 1.0, 1.0]);
        assert!(volume(&b.mesh) > 0.0, "its own mesh faces outward");
    }
    assert_eq!(find("fin_r").attach.as_deref(), Some("fin_r"), "the copy keeps its own bone");
    // In the file: one mesh, the copy's node mirrored (glTF turns a mirrored
    // node's triangles the right way out).
    let doc_json = glb_json(&core::build_glb(&s).unwrap());
    let nodes = doc_json["nodes"].as_array().unwrap();
    let node = |n: &str| nodes.iter().find(|x| x["name"] == n).unwrap();
    assert_eq!(node("fin_a")["mesh"], node("fin_b")["mesh"]);
    assert_eq!(node("fin_b")["scale"], json!([-1.0, 1.0, 1.0]));
    // A copy on a bone the parent does not have is still an error.
    let mut bad = doc.clone();
    bad["objects"][0]["children"][1]["attach"] = json!("tail");
    // (Said when the scene is read, before anything is meshed.)
    let e = core::parse_scene(&bad.to_string()).err().expect("should fail").0;
    assert!(e.contains("fin_r: attach: the parent has no bone \"tail\""), "{e}");
}
