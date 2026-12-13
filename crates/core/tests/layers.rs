//! Material layers: fills stacked over a material, each where its mask says.

use codeto3d_core as core;
use core::render::{RenderOptions, Source, View};
use serde_json::{json, Value};

/// A blue cube 1 m across (resting on y = 0) with `layers` on its material.
fn cube(layers: Value) -> core::Scene {
    core::parse_scene(
        &json!({
            "version": 2,
            "settings": { "voxelSize": 0.02, "textures": { "size": 256 } },
            "materials": { "paint": { "color": "#2050c0", "roughness": 0.5, "layers": layers } },
            "objects": [{ "name": "cube", "material": "paint",
                "shape": { "op": "transform", "translate": [0, 0.5, 0], "child": { "op": "box", "size": [1, 1, 1] } } }]
        })
        .to_string(),
    )
    .unwrap()
}

fn picture(scene: &core::Scene, opts: RenderOptions) -> (usize, Vec<[u8; 3]>) {
    let png = core::render_png(scene, &RenderOptions { size: 128, labels: false, ..opts }).unwrap();
    let mut r = png::Decoder::new(&png[..]).read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).unwrap();
    let px = buf[..info.buffer_size()].chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect();
    (info.width as usize, px)
}

fn white(p: [u8; 3]) -> bool {
    p[0] > 150 && p[2] > 150 && (p[2] as i32 - p[0] as i32) < 40
}

fn blue(p: [u8; 3]) -> bool {
    p[2] as i32 > p[0] as i32 + 60
}

/// Dust on top: the top face turns white, the sides stay blue, in the preview
/// of the exact shape and in the exported file alike.
#[test]
fn a_facing_layer_covers_the_top_in_preview_and_export() {
    let scene = cube(json!([{ "name": "dust", "color": "#f0f0f0", "roughness": 1, "mask": { "kind": "facing", "angle": 40 } }]));
    for source in [Source::Field, Source::Glb] {
        let (w, px) = picture(&scene, RenderOptions { views: vec![View::Iso], source, ..Default::default() });
        let at = |x: usize, y: usize| px[y * w + x];
        // In the iso view the top face's middle is near (60, 32); the two
        // sides near (35, 75) and (90, 75).
        assert!(white(at(60, 32)), "{source:?} top {:?}", at(60, 32));
        for (x, y) in [(35, 75), (90, 75)] {
            assert!(blue(at(x, y)), "{source:?} side at ({x}, {y}): {:?}", at(x, y));
        }
    }
}

/// `render --layer` shows one mask alone; inspect says how much each covers.
#[test]
fn one_layer_can_be_seen_alone_and_measured() {
    let scene = cube(json!([
        { "name": "dust", "color": "#f0f0f0", "mask": { "kind": "facing", "angle": 40 } },
        { "name": "mud", "color": "#40301c", "mask": { "kind": "height", "from": 0.3, "to": 0.1 } },
    ]));
    let (w, px) = picture(&scene, RenderOptions { views: vec![View::Front], layer: Some("mud".into()), ..Default::default() });
    // Front view: the cube fills the middle; mud (white in the mask view) at its foot only.
    // The cube fills rows 11 to 117: down its middle, mud (white) only at its foot.
    let column: Vec<bool> = (14..115).map(|y| px[y * w + 64][0] > 150).collect();
    let first = column.iter().position(|&b| b).expect("mud at the foot") + 14;
    assert!((85..100).contains(&first), "mud starts at row {first}");
    assert!(column[first - 14..].iter().all(|&b| b), "mud all the way down");

    let r: Value = serde_json::from_str(&core::inspect_json(&scene).unwrap()).unwrap();
    let layers = r["objects"][0]["layers"].as_array().unwrap();
    let covers = |name: &str| layers.iter().find(|l| l["layer"] == name).unwrap()["covers"].as_f64().unwrap();
    // One face of six faces up; mud runs 10 to 30 cm up the four sides (and the bottom).
    assert!((covers("dust") - 1.0 / 6.0).abs() < 0.05, "dust {}", covers("dust"));
    let mud_expected = (1.0 + 4.0 * 0.2) / 6.0;
    assert!((covers("mud") - mud_expected).abs() < 0.07, "mud {}", covers("mud"));

    // A name no layer has: the error lists the names there are.
    let e = core::render_png(&scene, &RenderOptions { layer: Some("rust".into()), ..Default::default() }).unwrap_err().0;
    assert!(e.contains("\"rust\"") && e.contains("dust") && e.contains("mud"), "{e}");
    // A mask only shows on the exact shape.
    let e = core::render_png(&scene, &RenderOptions { layer: Some("mud".into()), source: Source::Mesh, ..Default::default() }).unwrap_err().0;
    assert!(e.contains("field"), "{e}");
}

#[test]
fn bad_layers_are_rejected_clearly() {
    let parse = |layers: Value| {
        let s = json!({ "version": 2, "materials": { "m": { "layers": layers, "wear": {} } },
            "objects": [{ "name": "a", "material": "m", "shape": { "op": "sphere", "radius": 1 } }] });
        core::parse_scene(&s.to_string()).and_then(|sc| core::material::Materials::from_scene(&sc).map(|_| ())).unwrap_err().0
    };
    let cases = [
        (json!([{ "mask": { "kind": "stripes" } }]), "stripes"),
        (json!([{ "mask": { "kind": "noise", "amount": 2 } }]), "amount must be between 0 and 1"),
        (json!([{ "mask": { "kind": "height", "from": 1, "to": 1 } }]), "two different heights"),
        (json!([{ "mask": { "kind": "facing", "direction": [0, 0, 0] } }]), "direction"),
        (json!([{ "mask": { "kind": "and", "masks": [] } }]), "at least one mask"),
        (json!([{ "opacity": 1.5 }]), "opacity"),
        (json!([{ "name": "a" }, { "name": "a" }]), "two layers are named \"a\""),
        (json!([{ "name": "wear" }]), "two layers are named \"wear\""),
        (json!([{ "mask": { "kind": "and", "masks": [{ "kind": "noise", "softness": -1 }] } }]), "layers[0]: mask: and[0]: softness"),
        (json!([{ "blend": "screen" }]), "blend must be \"normal\" or \"multiply\""),
        (json!([{ "mask": { "kind": "streaks", "length": 0 } }]), "length must be more than 0"),
        (json!([{ "mask": { "kind": "exposed", "amount": 3 } }]), "amount must be between 0 and 1"),
        (json!([{ "alpha": 0.5 }]), "alpha only works on a see-through material"),
    ];
    for (layers, want) in cases {
        let e = parse(layers.clone());
        assert!(e.contains(want), "{layers}: error {e:?} should mention {want:?}");
    }
}

/// A slab turned on its edge: what faces up in the world gets the dust, not
/// the face that was up before turning (masks look at the world, also when
/// baked in the object's own frame).
#[test]
fn masks_follow_the_world_when_an_object_is_turned() {
    let scene = core::parse_scene(
        &json!({
            "version": 2,
            "settings": { "voxelSize": 0.02, "textures": { "size": 256 } },
            "materials": { "paint": { "color": "#2050c0", "layers": [{ "color": "#f0f0f0", "mask": { "kind": "facing", "angle": 30 } }] } },
            "objects": [{ "name": "slab", "material": "paint", "transform": { "rotate": [90, 0, 0] },
                "shape": { "op": "box", "size": [1, 0.2, 1] } }]
        })
        .to_string(),
    )
    .unwrap();
    for source in [Source::Field, Source::Glb] {
        // From the front, the slab's big face (up before turning) fills the middle.
        let (w, px) = picture(&scene, RenderOptions { views: vec![View::Front], source, ..Default::default() });
        assert!(blue(px[64 * w + 64]), "{source:?}: the front face got dust: {:?}", px[64 * w + 64]);
        // From above, its narrow top edge is dusty.
        let (w, px) = picture(&scene, RenderOptions { views: vec![View::Top], source, ..Default::default() });
        assert!(white(px[64 * w + 64]), "{source:?}: no dust on top: {:?}", px[64 * w + 64]);
    }
}

/// A crevices layer darkens where another object meets the surface: a post
/// standing on a slab leaves a ring, in the exported pictures and in inspect.
#[test]
fn crevices_see_the_objects_around() {
    let scene = core::parse_scene(
        &json!({
            "version": 2,
            "settings": { "voxelSize": 0.01, "textures": { "size": 256 } },
            "materials": {
                "slab": { "color": "#bbbbbb", "roughness": 0.9,
                    "layers": [{ "name": "stain", "color": "#000000", "mask": { "kind": "crevices", "width": 0.05, "amount": 1 } }] },
                "post": { "color": "#c0a020" }
            },
            "objects": [
                { "name": "post", "material": "post", "shape": { "op": "transform", "translate": [0, 0.15, 0], "child": { "op": "cylinder", "radius": 0.05, "height": 0.3 } } },
                { "name": "slab", "material": "slab", "shape": { "op": "transform", "translate": [0, -0.02, 0], "child": { "op": "box", "size": [0.6, 0.04, 0.6] } } }
            ]
        })
        .to_string(),
    )
    .unwrap();
    let r: Value = serde_json::from_str(&core::inspect_json(&scene).unwrap()).unwrap();
    let slab = r["objects"].as_array().unwrap().iter().find(|o| o["path"] == "slab").unwrap();
    let covers = slab["layers"][0]["covers"].as_f64().unwrap();
    assert!(covers > 0.01, "stain covers {covers}");
    // From above: dark pixels ring the post, in the preview and the export alike.
    for source in [Source::Field, Source::Glb] {
        let (_, px) = picture(&scene, RenderOptions { views: vec![View::Top], source, ..Default::default() });
        let dark = px.iter().filter(|p| p.iter().all(|&c| c < 70)).count();
        assert!(dark > 25, "{source:?}: only {dark} dark pixels");
    }
}

/// Dirt on glass: a layer's alpha makes a see-through pane solid where it
/// shows. A red ball behind the pane shows through its clean top half, not
/// through its dirty bottom half, in the preview and in the exported file.
#[test]
fn a_layer_can_make_glass_solid() {
    let scene = core::parse_scene(
        &json!({
            "version": 2,
            "settings": { "voxelSize": 0.02, "textures": { "size": 256 } },
            "materials": {
                "glass": { "color": "#e0f0f0", "opacity": 0.15, "roughness": 0.1,
                    "layers": [{ "name": "dirt", "color": "#403020", "alpha": 1, "mask": { "kind": "height", "from": 0.52, "to": 0.48 } }] },
                "red": { "color": "#e01010" }
            },
            "objects": [
                { "name": "pane", "material": "glass", "shape": { "op": "transform", "translate": [0, 0.5, 0], "child": { "op": "box", "size": [1, 1, 0.04] } } },
                { "name": "ball", "material": "red", "shape": { "op": "transform", "translate": [0, 0.5, -0.5], "child": { "op": "sphere", "radius": 0.35 } } }
            ]
        })
        .to_string(),
    )
    .unwrap();
    let red = |p: [u8; 3]| p[0] as i32 > p[1] as i32 + 50;
    for source in [Source::Field, Source::Glb] {
        let (w, px) = picture(&scene, RenderOptions { views: vec![View::Front], source, ..Default::default() });
        let column: Vec<[u8; 3]> = (0..w).map(|y| px[y * w + w / 2]).collect();
        let reds = |rows: std::ops::Range<usize>| rows.filter(|&y| red(column[y])).count();
        // The ball spans about rows 40 to 88; the dirt starts at the middle (64).
        assert!(reds(44..60) > 10, "{source:?}: ball hidden behind clean glass: {:?}", &column[44..60]);
        assert_eq!(reds(70..86), 0, "{source:?}: ball seen through dirt: {:?}", &column[70..86]);
    }
    let glb = core::build_glb(&scene).unwrap();
    let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let doc: Value = serde_json::from_slice(&glb[20..20 + json_len]).unwrap();
    let glass = doc["materials"].as_array().unwrap().iter().find(|m| m["name"] == "glass").unwrap();
    assert_eq!(glass["alphaMode"], "BLEND");
    assert_eq!(glass["pbrMetallicRoughness"]["baseColorFactor"][3], 1.0, "the picture holds the opacity");
}

/// The scene's own layers and lights (round 8: a red night light faked with
/// a multiply layer on twenty materials and a mask that was always on).
fn lit_cubes(settings: Value) -> core::Scene {
    let mut s = json!({ "voxelSize": 0.02, "textures": { "size": 256 } });
    for (k, v) in settings.as_object().unwrap() {
        s[k] = v.clone();
    }
    let cube = |x: f32, m: &str| json!({ "name": format!("cube_{m}"), "material": m,
        "shape": { "op": "transform", "translate": [x, 0.5, 0], "child": { "op": "box", "size": [1, 1, 1] } } });
    core::parse_scene(
        &json!({
            "version": 2,
            "settings": s,
            "materials": {
                "grey": { "color": "#a0a0a0", "roughness": 0.6 },
                "rust": { "color": "#a0a0a0", "layers": [{ "name": "rust", "color": "#804020", "mask": { "kind": "facing", "direction": [0, -1, 0] } }] }
            },
            "objects": [cube(-0.8, "grey"), cube(0.8, "rust")]
        })
        .to_string(),
    )
    .unwrap()
}

#[test]
fn scene_layers_and_lights_reach_every_material_in_preview_and_export() {
    let plain = lit_cubes(json!({}));
    let tinted = lit_cubes(json!({ "layers": [{ "name": "night", "color": "#ff4040", "blend": "multiply", "mask": { "kind": "everywhere" } }] }));
    // A red lamp above the left cube only.
    let lamp = lit_cubes(json!({ "lights": [{ "at": [-0.8, 1.6, 0.0], "color": "#ff0000", "strength": 3, "range": 1.0 }] }));
    let opts = |source| RenderOptions { views: vec![View::Top], source, ..Default::default() };
    for source in [Source::Field, Source::Glb] {
        let (w, a) = picture(&plain, opts(source));
        let (_, b) = picture(&tinted, opts(source));
        let (_, c) = picture(&lamp, opts(source));
        // The middles of the two cubes' tops, seen from above.
        let (left, right) = (a.len() / w / 2 * w + w / 2 - w / 5, a.len() / w / 2 * w + w / 2 + w / 5);
        for at in [left, right] {
            // The tint: both cubes, whatever their own layers, turn red.
            assert!(b[at][0] as i32 > b[at][1] as i32 + 30 && (b[at][1] as i32) < a[at][1] as i32 - 30, "{source:?} tint at {at}: {:?} vs {:?}", b[at], a[at]);
        }
        // The lamp: the left top turns redder and brighter, the right stays.
        let redness = |p: [u8; 3]| p[0] as i32 - p[1] as i32;
        assert!(c[left][0] as i32 > a[left][0] as i32 + 20 && redness(c[left]) > redness(a[left]) + 40, "{source:?} lit {:?} vs {:?}", c[left], a[left]);
        assert!((0..3).all(|k| (c[right][k] as i32 - a[right][k] as i32).abs() < 6), "{source:?} unlit {:?} vs {:?}", c[right], a[right]);
    }
    // Shown alone and measured like any layer.
    let r: Value = serde_json::from_str(&core::inspect_json(&lamp).unwrap()).unwrap();
    assert!(r.to_string().contains("light1"), "{r}");
}

#[test]
fn bad_scene_lights_are_rejected_clearly() {
    let bad = |settings: Value| {
        let doc = json!({ "version": 2, "settings": settings, "objects": [{ "name": "a", "shape": { "op": "sphere", "radius": 0.5 } }] });
        core::parse_scene(&doc.to_string()).and_then(|s| core::inspect_json(&s)).map(|_| ()).unwrap_err().to_string()
    };
    assert!(bad(json!({ "lights": [{ "at": [0, 1, 0], "range": 0 }] })).contains("range must be more than 0"));
    assert!(bad(json!({ "lights": [{ "at": [0, 1, 0], "strength": -1 }] })).contains("strength must be 0 or more"));
    assert!(bad(json!({ "lights": [{ "at": [0, 1, 0], "name": "x" }], "layers": [{ "name": "x" }] })).contains("two scene layers or lights are named \"x\""));
}
