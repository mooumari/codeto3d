//! Baked pictures that cost nothing where nothing differs (round 9): lights
//! that miss an object, copies that look alike where they sit, bumps stored
//! small, and pixels spent where the detail is.

use codeto3d_core as core;
use serde_json::{json, Value};

fn json_of(glb: &[u8]) -> Value {
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&glb[20..20 + len]).unwrap()
}

/// The pictures each named node's mesh reads (color, normal, metal/rough).
fn pictures_of(j: &Value, name: &str) -> Vec<u64> {
    let node = j["nodes"].as_array().unwrap().iter().find(|n| n["name"] == name).unwrap_or_else(|| panic!("no node {name}"));
    let mesh = &j["meshes"][node["mesh"].as_u64().unwrap() as usize];
    let mut out = Vec::new();
    for p in mesh["primitives"].as_array().unwrap() {
        let m = &j["materials"][p["material"].as_u64().unwrap() as usize];
        out.push(m["pbrMetallicRoughness"]["baseColorTexture"]["index"].as_u64().unwrap());
        out.push(m["normalTexture"]["index"].as_u64().unwrap());
    }
    out
}

/// Copies of one rounded box (built once: only their names and places
/// differ), in a material with `layers`, at `places`; `settings` added to
/// the scene's.
fn copies(layers: Value, places: &[[f32; 3]], settings: Value) -> core::Scene {
    let mut s = json!({ "voxelSize": 0.02, "textures": { "size": 128 } });
    for (k, v) in settings.as_object().unwrap() {
        s[k] = v.clone();
    }
    let objects: Vec<Value> = places
        .iter()
        .enumerate()
        .map(|(i, p)| {
            json!({ "name": format!("crate_{i}"), "material": "wood", "transform": { "translate": p },
                "shape": { "op": "box", "size": [0.4, 0.4, 0.4], "round": 0.03 } })
        })
        .collect();
    core::parse_scene(
        &json!({
            "version": 2,
            "settings": s,
            "materials": { "wood": { "color": "#a07040", "roughness": 0.7, "pattern": { "kind": "wood", "scale": 0.05 }, "layers": layers } },
            "objects": objects
        })
        .to_string(),
    )
    .unwrap()
}

#[test]
fn a_light_that_misses_copies_lets_them_share_one_set_of_pictures() {
    // Four crates far from a lamp and one right under it: the far ones bake
    // once (they used to bake one set each: a light made every material
    // depend on where it sits), the lit one its own.
    let lamp = json!({ "lights": [{ "name": "lamp", "at": [10.0, 1.0, 0.0], "color": "#ffaa55", "strength": 2, "range": 1.5 }] });
    let scene = copies(json!([]), &[[0.0, 0.2, 0.0], [1.0, 0.2, 0.0], [2.0, 0.2, 0.0], [3.0, 0.2, 0.0], [10.0, 0.2, 0.0]], lamp);
    let j = json_of(&core::build_glb(&scene).unwrap());
    let far = pictures_of(&j, "crate_0");
    for i in 1..4 {
        assert_eq!(pictures_of(&j, &format!("crate_{i}")), far, "crate_{i} shares the far crates' pictures");
    }
    assert_ne!(pictures_of(&j, "crate_4"), far, "the lit crate has its own");
    // One mesh for the far ones (each copy that bakes its own pictures
    // needs its own mesh in the file).
    let mesh_of = |name: &str| j["nodes"].as_array().unwrap().iter().find(|n| n["name"] == name).unwrap()["mesh"].clone();
    for i in 1..4 {
        assert_eq!(mesh_of(&format!("crate_{i}")), mesh_of("crate_0"));
    }
    assert_ne!(mesh_of("crate_4"), mesh_of("crate_0"));
    // And the lamp still shows where it reaches: the lit crate's color is brighter.
    let report: Value = serde_json::from_str(&core::inspect_json(&scene).unwrap()).unwrap();
    let layers = |name: &str| -> String {
        report["objects"].as_array().unwrap().iter().find(|o| o["path"] == name).map(|o| o["layers"].to_string()).unwrap_or_default()
    };
    assert!(layers("crate_4").contains("lamp"), "{}", layers("crate_4"));
    // Inspect leaves out a light that cannot reach an object (it said "not
    // on any sampled spot: lamp" for every material of every object).
    assert!(!layers("crate_0").contains("lamp"), "{}", layers("crate_0"));
}

#[test]
fn copies_share_world_layers_when_they_look_alike_there() {
    // Dust on top (world facing) and blotches of world noise: copies at the
    // same height, turned any way about the vertical, look alike (the
    // blotches differ, as random ones may), so they share one set.
    let dust = json!([{ "name": "dust", "color": "#f0ece0", "opacity": 0.8,
        "mask": { "kind": "and", "masks": [{ "kind": "facing", "direction": [0, 1, 0] }, { "kind": "noise", "scale": 0.1, "amount": 0.5 }] } }]);
    let scene = copies(dust, &[[0.0, 0.2, 0.0], [1.5, 0.2, 0.0], [3.0, 0.2, 1.0]], json!({}));
    let j = json_of(&core::build_glb(&scene).unwrap());
    assert_eq!(pictures_of(&j, "crate_1"), pictures_of(&j, "crate_0"));
    assert_eq!(pictures_of(&j, "crate_2"), pictures_of(&j, "crate_0"));
    assert_eq!(j["images"].as_array().unwrap().len(), 3);

    // Soot by height: a crate up in the soot looks unlike one on the floor
    // (its own pictures); two on the floor still share.
    let soot = json!([{ "name": "soot", "color": "#202020", "mask": { "kind": "height", "from": 2.0, "to": 3.0 } }]);
    let scene = copies(soot, &[[0.0, 0.2, 0.0], [1.5, 0.2, 0.0], [3.0, 3.0, 0.0]], json!({}));
    let j = json_of(&core::build_glb(&scene).unwrap());
    assert_eq!(pictures_of(&j, "crate_1"), pictures_of(&j, "crate_0"));
    assert_ne!(pictures_of(&j, "crate_2"), pictures_of(&j, "crate_0"), "the sooty one is its own");
}

#[test]
fn bumpy_normal_pictures_are_stored_as_jpeg_and_flat_ones_as_png() {
    // Fine bumps (fabric, brick, wood grain) are noise a PNG barely shrinks.
    let size = 128u32;
    let mut seed = 7u32;
    let bumpy: Vec<u8> = (0..size * size)
        .flat_map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let a = (seed >> 24) as u8 / 8;
            [120 + a, 136 - a, 250]
        })
        .collect();
    let flat: Vec<u8> = (0..size * size).flat_map(|_| [128u8, 128, 255]).collect();
    let b = core::bake::normal_picture(&bumpy, size);
    assert_eq!(core::bake::mime_of(&b), "image/jpeg");
    assert!(b.len() * 5 < core::bake::png_rgb(&bumpy, size).len() * 4);
    assert_eq!(core::bake::mime_of(&core::bake::normal_picture(&flat, size)), "image/png");
    // In a file: the bumpy wood's normal picture is a JPEG, said so.
    let j = json_of(&core::build_glb(&copies(json!([]), &[[0.0, 0.2, 0.0]], json!({ "textures": { "size": 256 } }))).unwrap());
    let normal = j["materials"][0]["normalTexture"]["index"].as_u64().unwrap() as usize;
    let image = j["textures"][normal]["source"].as_u64().unwrap() as usize;
    assert_eq!(j["images"][image]["mimeType"], "image/jpeg", "{}", j["images"]);
}

/// A big plain grey slab with a small worn yellow band across one end.
fn slab_with_band() -> core::Scene {
    core::parse_scene(
        &json!({
            "version": 2,
            "settings": { "voxelSize": 0.03, "textures": true },
            "materials": {
                "grey": { "color": "#5f6a73", "roughness": 0.55 },
                "yellow": { "color": "#efbe0f", "wear": { "color": "#6b6b6b", "width": 0.004, "amount": 0.2 } }
            },
            "objects": [{ "name": "frame", "shape": { "op": "union", "children": [
                { "op": "material", "material": "grey", "child": { "op": "box", "size": [12.0, 0.3, 0.3] } },
                { "op": "material", "material": "yellow", "child": { "op": "transform", "translate": [5.5, 0, 0], "child": { "op": "box", "size": [0.1, 0.32, 0.32] } } }
            ] } }]
        })
        .to_string(),
    )
    .unwrap()
}

#[test]
fn a_small_detailed_band_on_a_big_plain_object_gets_more_pixels() {
    // The band's patches are laid larger than the plain steel's, from the
    // same picture: plain parts give up their pixels first.
    let scene = slab_with_band();
    let mats = core::Materials::from_scene(&scene).unwrap();
    let o = core::build_objects(&scene, &mats).unwrap().remove(0);
    let plan = core::bake::texel_plan(&o.mesh, &o.field, &mats, o.texel_cell, o.sticker_cell, Some(512), 1024);
    let most = plan.boost.iter().copied().fold(0.0f32, f32::max);
    assert!(most >= 2.0, "the band is boosted: {most}");
    assert!(plan.boost.iter().filter(|&&b| b == 1.0).count() > 0, "the plain steel is not");
    assert!(plan.fine_pixel < plan.plain_pixel * 0.5, "{plan:?}");
    // Laid out: the band's triangles get more pixels per meter than the steel's.
    let u = core::uv::unwrap_boosted(&o.mesh, plan.size, &plan.boost).unwrap();
    let (got, planned) = core::bake::boosted_density(&u, plan.size, &plan).unwrap();
    assert!(got > 1.5 / plan.plain_pixel, "band pixels per meter {got}, plain {}", 1.0 / plan.plain_pixel);
    assert!(got > planned * 0.5, "{got} of {planned}");
}

#[test]
fn a_sticker_makes_only_its_own_patches_fine() {
    // A 60 cm box with a 2 cm sticker: the whole box used to get the
    // sticker's pixels (a 7 cm tea cup carried 1.2 MB of pictures).
    let doc = r##"{"version":2,"settings":{"voxelSize":0.01,"textures":true},"materials":{"red":{"color":"#b03030"},"ink":{"color":"#ffffff"}},
        "objects":[{"name":"x","shape":{"op":"paint","child":{"op":"material","material":"red","child":{"op":"box","size":[0.6,0.6,0.6]}},
        "region":{"op":"material","material":"ink","child":{"op":"sticker","fills":[[[[-0.01,-0.01],[0.01,-0.01],[0.01,0.01],[-0.01,0.01]]]],
        "from":[0,0,1],"toward":[0,0,0]}}}}]}"##;
    let scene = core::parse_scene(doc).unwrap();
    let mats = core::Materials::from_scene(&scene).unwrap();
    let o = core::build_objects(&scene, &mats).unwrap().remove(0);
    let cell = o.sticker_cell.expect("a sticker");
    assert!(cell < o.texel_cell);
    let plan = core::bake::texel_plan(&o.mesh, &o.field, &mats, o.texel_cell, o.sticker_cell, None, 1024);
    // Only the side it is on (two triangles of twelve) is laid larger.
    assert_eq!(plan.boost.iter().filter(|&&b| b > 2.0).count(), 2, "{plan:?}");
    assert_eq!(plan.boost.iter().filter(|&&b| b == 1.0).count(), 10, "{plan:?}");
    // Its pixels are much finer than the same picture spread evenly over
    // the box (what every side got before), the other sides' coarser.
    let even = (6.0 * 0.36f32 / 0.5).sqrt() / plan.size as f32;
    assert!(plan.fine_pixel < even * 0.5, "{} vs {even}", plan.fine_pixel);
    assert!(plan.plain_pixel > even, "{} vs {even}", plan.plain_pixel);
}
