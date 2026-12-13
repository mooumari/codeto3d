//! Varnish (clearcoat), sheen, transmission, shine (specular) and subsurface:
//! checked, written to the .glb as glTF material extensions (subsurface in
//! the material's extras), kept on baked materials, read back from the file,
//! warned about when they fight, and visible in every preview.

use codeto3d_core as core;
use core::render::{RenderOptions, Source, View};
use serde_json::{json, Value};

fn scene(v: Value) -> core::Scene {
    core::parse_scene(&v.to_string()).unwrap()
}

fn error(v: Value) -> String {
    match core::parse_scene(&v.to_string()).and_then(|s| core::inspect_json(&s)) {
        Ok(_) => panic!("expected an error"),
        Err(e) => e.0,
    }
}

/// The JSON chunk of a .glb file.
fn glb_json(glb: &[u8]) -> Value {
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&glb[20..20 + len]).unwrap()
}

/// One sphere with material `m`.
fn ball(m: Value) -> core::Scene {
    scene(json!({
        "version": 2,
        "settings": { "voxelSize": 0.02 },
        "materials": { "m": m },
        "objects": [{ "name": "ball", "material": "m", "shape": { "op": "sphere", "radius": 0.5 } }]
    }))
}

const ALL: &str = r##"{
    "color": "#d0a080", "roughness": 0.5,
    "clearcoat": 0.6, "clearcoatRoughness": 0.1,
    "sheenColor": "#808080", "sheenRoughness": 0.4,
    "specular": 0.7, "specularColor": "#ffeedd",
    "subsurface": 0.4, "subsurfaceColor": "#ff8060", "subsurfaceRadius": 0.006
}"##;

const GLASS: &str = r##"{
    "color": "#e0f0ff", "roughness": 0.02,
    "transmission": 1, "ior": 1.376, "thickness": 0.01,
    "attenuationColor": "#80c0ff", "attenuationDistance": 0.05
}"##;

#[test]
fn every_setting_goes_into_the_file() {
    let s = scene(json!({
        "version": 2,
        "settings": { "voxelSize": 0.02 },
        "materials": {
            "skin": serde_json::from_str::<Value>(ALL).unwrap(),
            "glass": serde_json::from_str::<Value>(GLASS).unwrap(),
            "plain": { "color": "#808080" }
        },
        "objects": [
            { "name": "a", "material": "skin", "shape": { "op": "sphere", "radius": 0.5 } },
            { "name": "b", "material": "glass", "transform": { "translate": [2, 0, 0] }, "shape": { "op": "sphere", "radius": 0.5 } },
            { "name": "c", "material": "plain", "transform": { "translate": [4, 0, 0] }, "shape": { "op": "sphere", "radius": 0.5 } }
        ]
    }));
    let doc = glb_json(&core::build_glb(&s).unwrap());
    let mats = doc["materials"].as_array().unwrap();
    let get = |n: &str| mats.iter().find(|m| m["name"] == n).unwrap();
    let close = |v: &Value, want: f64| (v.as_f64().unwrap() - want).abs() < 1e-4;

    let skin = get("skin");
    let e = &skin["extensions"];
    assert!(close(&e["KHR_materials_clearcoat"]["clearcoatFactor"], 0.6), "{e}");
    assert!(close(&e["KHR_materials_clearcoat"]["clearcoatRoughnessFactor"], 0.1));
    // Colors are written linear: #808080 is about 0.2159.
    assert!(close(&e["KHR_materials_sheen"]["sheenColorFactor"][0], 0.2159), "{e}");
    assert!(close(&e["KHR_materials_sheen"]["sheenRoughnessFactor"], 0.4));
    assert!(close(&e["KHR_materials_specular"]["specularFactor"], 0.7));
    assert!(close(&e["KHR_materials_specular"]["specularColorFactor"][0], 1.0));
    assert!(e.get("KHR_materials_transmission").is_none());
    let sub = &skin["extras"]["codeto3d"]["subsurface"];
    assert!(close(&sub["weight"], 0.4), "{skin}");
    assert!(close(&sub["radius"], 0.006));
    assert!(close(&sub["color"][0], 1.0) && sub["color"][1].as_f64().unwrap() < 0.3);

    let glass = get("glass");
    let e = &glass["extensions"];
    assert!(close(&e["KHR_materials_transmission"]["transmissionFactor"], 1.0), "{e}");
    assert!(close(&e["KHR_materials_ior"]["ior"], 1.376));
    assert!(close(&e["KHR_materials_volume"]["thicknessFactor"], 0.01));
    assert!(close(&e["KHR_materials_volume"]["attenuationDistance"], 0.05));
    assert!(glass.get("alphaMode").is_none(), "transmission is not alpha blending: {glass}");

    let plain = get("plain");
    assert!(plain.get("extensions").is_none() && plain.get("extras").is_none(), "{plain}");

    let used: Vec<&str> = doc["extensionsUsed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    for x in ["KHR_materials_clearcoat", "KHR_materials_sheen", "KHR_materials_specular", "KHR_materials_transmission", "KHR_materials_ior", "KHR_materials_volume"] {
        assert!(used.contains(&x), "{x} not in {used:?}");
    }
    // None is required: a viewer that knows none of them still draws the model.
    assert!(doc.get("extensionsRequired").is_none_or(|r| !r.as_array().unwrap().iter().any(|v| v.as_str().unwrap().starts_with("KHR_materials"))));
}

/// Baked pictures hold colors, metal and roughness; the new settings stay
/// material numbers next to them. Two materials that differ only in them
/// stay two materials when baked.
#[test]
fn baked_materials_keep_their_settings() {
    let s = scene(json!({
        "version": 2,
        "settings": { "voxelSize": 0.02, "textures": { "size": 128 } },
        "materials": {
            "cloth": { "color": "#4a8a86", "pattern": { "kind": "fabric", "scale": 0.01 }, "sheenColor": "#aaaaaa", "sheenRoughness": 0.5 },
            "lacquer": { "color": "#4a8a86", "clearcoat": 1 }
        },
        "objects": [{ "name": "a", "material": "cloth", "shape": { "op": "union", "children": [
            { "op": "sphere", "radius": 0.5 },
            { "op": "material", "material": "lacquer", "child": { "op": "transform", "translate": [0.9, 0, 0], "child": { "op": "sphere", "radius": 0.4 } } }
        ] } }]
    }));
    let doc = glb_json(&core::build_glb(&s).unwrap());
    let mats = doc["materials"].as_array().unwrap();
    let cloth = mats.iter().find(|m| m["name"] == "cloth").expect("cloth");
    assert!(cloth["pbrMetallicRoughness"].get("baseColorTexture").is_some(), "baked: {cloth}");
    assert!(cloth["extensions"].get("KHR_materials_sheen").is_some(), "{cloth}");
    let lacquer = mats.iter().find(|m| m["name"] == "lacquer").expect("lacquer stays its own material");
    assert!(lacquer["extensions"].get("KHR_materials_clearcoat").is_some(), "{lacquer}");
}

#[test]
fn wrong_values_are_errors() {
    let obj = json!([{ "name": "x", "material": "m", "shape": { "op": "sphere", "radius": 1 } }]);
    for (m, word) in [
        (json!({ "clearcoat": 1.5 }), "clearcoat must be between 0 and 1"),
        (json!({ "sheenRoughness": -0.1 }), "sheenRoughness"),
        (json!({ "transmission": 2 }), "transmission"),
        (json!({ "ior": 0.5 }), "ior must be between 1 and 10"),
        (json!({ "thickness": -1 }), "thickness must be 0 or more"),
        (json!({ "attenuationDistance": 0 }), "attenuationDistance must be more than 0"),
        (json!({ "specular": 3 }), "specular"),
        (json!({ "subsurface": 1.2 }), "subsurface must be between 0 and 1"),
        (json!({ "subsurfaceRadius": 0 }), "subsurfaceRadius must be more than 0"),
        (json!({ "sheenColor": "red" }), "sheenColor"),
        (json!({ "subsurfaceWeight": 0.5 }), "subsurfaceWeight"),
    ] {
        let e = error(json!({ "version": 2, "materials": { "m": m }, "objects": obj }));
        assert!(e.contains(word), "{word}: {e}");
    }
}

#[test]
fn inspect_lists_the_settings_and_warns_when_they_fight() {
    let s = scene(json!({
        "version": 2,
        "settings": { "voxelSize": 0.02 },
        "materials": {
            "foggy": { "color": "#ffffff", "transmission": 0.8, "opacity": 0.5 },
            "lonely": { "color": "#ffffff", "clearcoatRoughness": 0.3, "thickness": 0.01 },
            "skin": serde_json::from_str::<Value>(ALL).unwrap()
        },
        "objects": [
            { "name": "a", "material": "foggy", "shape": { "op": "sphere", "radius": 0.5 } },
            { "name": "b", "material": "lonely", "transform": { "translate": [2, 0, 0] }, "shape": { "op": "sphere", "radius": 0.5 } },
            { "name": "c", "material": "skin", "transform": { "translate": [4, 0, 0] }, "shape": { "op": "sphere", "radius": 0.5 } }
        ]
    }));
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let warns = |i: usize| r["objects"][i]["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(warns(0).iter().any(|w| w.contains("\"foggy\"") && w.contains("transmission") && w.contains("opacity")), "{:?}", warns(0));
    assert!(warns(1).iter().any(|w| w.contains("clearcoatRoughness does nothing")), "{:?}", warns(1));
    assert!(warns(1).iter().any(|w| w.contains("without transmission")), "{:?}", warns(1));
    assert!(!warns(2).iter().any(|w| w.contains("material \"skin\"")), "{:?}", warns(2));
    let skin = &r["materialOptics"]["skin"];
    assert_eq!(skin["clearcoat"], 0.6);
    assert_eq!(skin["sheenColor"], "#808080");
    assert_eq!(skin["subsurfaceColor"], "#ff8060");
    assert!(r["materialOptics"].get("plain").is_none());
}

/// Front view pixels (RGB) of `s`.
fn pixels(s: &core::Scene, source: Source) -> (usize, Vec<[f32; 3]>) {
    let png = core::render_png(s, &RenderOptions { size: 128, views: vec![View::Front], labels: false, bloom: false, source, ..Default::default() }).unwrap();
    decode(&png)
}

fn decode(png: &[u8]) -> (usize, Vec<[f32; 3]>) {
    let mut r = png::Decoder::new(png).read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).unwrap();
    let px = buf[..info.buffer_size()].chunks_exact(3).map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]).collect();
    (info.width as usize, px)
}

/// The pixels the object covers: those unlike the background at the left
/// edge of their row.
fn covered(w: usize, px: &[[f32; 3]]) -> Vec<usize> {
    (0..px.len()).filter(|&i| (0..3).any(|c| (px[i][c] - px[i - i % w][c]).abs() > 6.0)).collect()
}

fn mean(px: &[[f32; 3]], at: &[usize], f: impl Fn([f32; 3]) -> f32) -> f32 {
    at.iter().map(|&i| f(px[i])).sum::<f32>() / at.len().max(1) as f32
}

/// The varnish adds a second, sharp highlight on a rough surface.
#[test]
fn clearcoat_adds_a_sharp_highlight() {
    for source in [Source::Field, Source::Mesh] {
        let (w, plain) = pixels(&ball(json!({ "color": "#203040", "roughness": 0.9 })), source);
        let (_, coat) = pixels(&ball(json!({ "color": "#203040", "roughness": 0.9, "clearcoat": 1, "clearcoatRoughness": 0.05 })), source);
        let on = covered(w, &plain);
        let bright = |px: &[[f32; 3]]| on.iter().filter(|&&i| px[i][0] > 200.0).count();
        assert!(bright(&coat) > bright(&plain) + 5, "{source:?}: {} vs {}", bright(&coat), bright(&plain));
    }
}

/// Sheen brightens toward the outline more than in the middle.
#[test]
fn sheen_brightens_the_outline() {
    let (w, plain) = pixels(&ball(json!({ "color": "#203060", "roughness": 0.8 })), Source::Field);
    let (_, sheen) = pixels(&ball(json!({ "color": "#203060", "roughness": 0.8, "sheenColor": "#ffffff", "sheenRoughness": 0.3 })), Source::Field);
    let on = covered(w, &plain);
    let c = (w / 2) as f32;
    let radius = |i: usize| (((i % w) as f32 - c).powi(2) + ((i / w) as f32 - c).powi(2)).sqrt();
    let rmax = on.iter().map(|&i| radius(i)).fold(0.0, f32::max);
    let rim: Vec<usize> = on.iter().copied().filter(|&i| radius(i) > rmax * 0.85).collect();
    let mid: Vec<usize> = on.iter().copied().filter(|&i| radius(i) < rmax * 0.4).collect();
    let lum = |p: [f32; 3]| p[0] + p[1] + p[2];
    let gain_rim = mean(&sheen, &rim, lum) - mean(&plain, &rim, lum);
    let gain_mid = mean(&sheen, &mid, lum) - mean(&plain, &mid, lum);
    assert!(gain_rim > 30.0 && gain_rim > gain_mid * 1.5, "rim {gain_rim}, middle {gain_mid}");
}

/// A clear ball in front of a red box shows the box through it, in the
/// preview of the exact shape, of the mesh and of the file read back.
#[test]
fn transmission_shows_what_is_behind() {
    let make = |glass: Value| {
        scene(json!({
            "version": 2,
            "settings": { "voxelSize": 0.02 },
            "materials": { "glass": glass, "red": { "color": "#e01010", "roughness": 0.8 } },
            "objects": [
                { "name": "ball", "material": "glass", "shape": { "op": "sphere", "radius": 0.5 } },
                { "name": "box", "material": "red", "transform": { "translate": [0, 0, -1] }, "shape": { "op": "box", "size": [0.6, 0.6, 0.2] } }
            ]
        }))
    };
    let solid = make(json!({ "color": "#f0f0f0", "roughness": 0.1 }));
    let clear = make(json!({ "color": "#f0f0f0", "roughness": 0.1, "transmission": 1 }));
    for source in [Source::Field, Source::Mesh, Source::Glb] {
        let (w, a) = pixels(&solid, source);
        let (_, b) = pixels(&clear, source);
        let mid = (w / 2) * w + w / 2;
        let red = |p: [f32; 3]| p[0] - p[1];
        assert!(red(a[mid]) < 30.0, "{source:?} solid ball hides the box: {:?}", a[mid]);
        assert!(red(b[mid]) > 80.0, "{source:?} the box shows through: {:?}", b[mid]);
    }
}

/// Subsurface: light wraps past where the lit side ends, in the subsurface
/// color (redder and lighter there), in the field, mesh and file previews.
#[test]
fn subsurface_reddens_and_softens_the_dark_side() {
    let skin = json!({ "color": "#e8c0a0", "roughness": 0.5 });
    let mut sss = skin.clone();
    sss["subsurface"] = json!(1);
    sss["subsurfaceColor"] = json!("#ff4020");
    for source in [Source::Field, Source::Mesh, Source::Glb] {
        let (w, a) = pixels(&ball(skin.clone()), source);
        let (_, b) = pixels(&ball(sss.clone()), source);
        let on = covered(w, &a);
        let red = |p: [f32; 3]| p[0] - p[2];
        let lum = |p: [f32; 3]| p[0] + p[1] + p[2];
        // The darker half of the ball (away from the key light).
        let mut by_lum: Vec<usize> = on.clone();
        by_lum.sort_by(|&i, &j| lum(a[i]).total_cmp(&lum(a[j])));
        let dark = &by_lum[..by_lum.len() / 3];
        assert!(mean(&b, dark, red) > mean(&a, dark, red) + 8.0, "{source:?} redder: {} vs {}", mean(&b, dark, red), mean(&a, dark, red));
        assert!(mean(&b, dark, lum) > mean(&a, dark, lum), "{source:?} lighter");
    }
}

/// Thin parts glow with the rim light behind them; thick ones do not.
#[test]
fn subsurface_lets_thin_parts_glow() {
    let make = |m: Value| {
        scene(json!({
            "version": 2,
            "settings": { "voxelSize": 0.004 },
            "materials": { "m": m },
            "objects": [
                { "name": "thin", "material": "m", "transform": { "translate": [-0.3, 0, 0] }, "shape": { "op": "box", "size": [0.4, 0.4, 0.006] } },
                { "name": "thick", "material": "m", "transform": { "translate": [0.3, 0, 0] }, "shape": { "op": "box", "size": [0.4, 0.4, 0.4] } }
            ]
        }))
    };
    let plain = make(json!({ "color": "#906050", "roughness": 0.6 }));
    let sss = make(json!({ "color": "#906050", "roughness": 0.6, "subsurface": 1, "subsurfaceRadius": 0.01 }));
    for source in [Source::Field, Source::Glb] {
        let (w, a) = pixels(&plain, source);
        let (_, b) = pixels(&sss, source);
        let on = covered(w, &a);
        // Redder (the glow takes the subsurface color; a bright surface
        // gets no lighter once the tone mapping rolls it off).
        let red = |p: [f32; 3]| p[0] - p[2];
        let (left, right): (Vec<usize>, Vec<usize>) = on.iter().partition(|&&i| i % w < w / 2);
        let gain_thin = mean(&b, &left, red) - mean(&a, &left, red);
        let gain_thick = mean(&b, &right, red) - mean(&a, &right, red);
        assert!(gain_thin > gain_thick + 10.0, "{source:?}: thin {gain_thin}, thick {gain_thick}");
    }
}

/// Plain materials draw exactly as before: the new settings off change no pixel.
#[test]
fn plain_materials_draw_the_same() {
    let a = ball(json!({ "color": "#808080", "roughness": 0.4 }));
    let b = ball(json!({ "color": "#808080", "roughness": 0.4, "clearcoat": 0, "specular": 1, "ior": 1.5, "transmission": 0, "subsurface": 0 }));
    for source in [Source::Field, Source::Glb] {
        assert_eq!(pixels(&a, source).1, pixels(&b, source).1, "{source:?}");
    }
}
