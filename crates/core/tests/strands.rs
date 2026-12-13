//! Strands (hair, fur, grass): grown from guides over a surface, the same
//! every time, kept out of the body, written to the .glb as lines and drawn by
//! the preview.

use codeto3d_core as core;
use core::render::{RenderOptions, Source, View};
use serde_json::{json, Value};

/// A ball with hair over its top half, from 8 guides.
fn ball(count: u32, extra: Value) -> Value {
    let guides: Vec<Value> = (0..8)
        .map(|k| {
            let az = k as f32 * 45f32.to_radians();
            let pts: Vec<[f32; 3]> = (0..=5)
                .map(|i| {
                    let el = (70.0 - i as f32 * 20.0).to_radians();
                    let r = 0.104 + i as f32 * 0.002;
                    [r * el.cos() * az.sin(), r * el.sin(), r * el.cos() * az.cos()]
                })
                .collect();
            json!(pts)
        })
        .collect();
    let mut strands = json!({
        "on": {"op": "sphere", "radius": 0.1},
        "where": {"op": "transform", "translate": [0, 0.15, 0], "child": {"op": "box", "size": [0.4, 0.3, 0.4]}},
        "fade": 0.01,
        "count": count,
        "guides": guides,
        "clumps": [{"count": 60, "tightness": 0.6}],
        "curl": {"radius": 0.003, "every": 0.05},
        "flyaways": {"share": 0.02, "amount": 0.01},
        "material": "hair",
        "seed": 3
    });
    if let Value::Object(m) = extra {
        for (k, v) in m {
            strands[k] = v;
        }
    }
    json!({"version": 2, "settings": {"ground": false},
        "materials": {
            "skin": {"color": "#e8b996", "roughness": 0.5},
            "hair": {"color": "#5a2d1b", "roughness": 0.3, "hair": {"rootColor": "#2e160c", "tipColor": "#7c4529", "variation": 0.2}}
        },
        "objects": [
            {"name": "head", "material": "skin", "voxelSize": 0.004, "shape": {"op": "sphere", "radius": 0.1}},
            {"name": "hair", "strands": strands}
        ]})
}

fn built(doc: &Value) -> (core::Scene, Vec<core::BuiltObject>) {
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let b = core::build_objects(&s, &mats).unwrap();
    (s, b)
}

fn strands_of(b: &[core::BuiltObject]) -> std::sync::Arc<core::strands::Strands> {
    b.iter().find(|o| o.name == "hair").unwrap().strands.clone().expect("the hair object has strands")
}

fn glb_json(glb: &[u8]) -> Value {
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&glb[20..20 + len]).unwrap()
}

#[test]
fn strands_are_the_same_every_time() {
    let doc = ball(3000, json!({}));
    let (_, a) = built(&doc);
    // A different seed makes other strands; the same seed the same ones, byte for byte.
    let (_, b) = built(&doc);
    let (sa, sb) = (strands_of(&a), strands_of(&b));
    assert_eq!(sa.count(), 3000);
    assert_eq!(sa.to_bytes(), sb.to_bytes());
    let (_, c) = built(&ball(3000, json!({"seed": 4})));
    assert_ne!(sa.to_bytes(), strands_of(&c).to_bytes());
    // And the files are the same too.
    let s = core::parse_scene(&doc.to_string()).unwrap();
    assert_eq!(core::build_glb(&s).unwrap(), core::build_glb(&s).unwrap());
}

#[test]
fn strands_stay_out_of_the_body_and_on_the_top() {
    let (s, b) = built(&ball(4000, json!({})));
    let st = strands_of(&b);
    assert_eq!(st.per, 16, "16 points a strand unless asked");
    // (Roots sit on the skin: a hair's breadth in counts as out.)
    let inside = st.points.iter().filter(|p| p.length() < 0.1 - 2e-5).count();
    assert!(inside * 1000 <= st.points.len(), "{inside} of {} points inside the ball", st.points.len());
    // Roots on the ball, in the `where` box (y above 0), and the strands about as long as the guides.
    for i in 0..st.count() {
        let root = st.strand(i)[0];
        assert!((root.length() - 0.1).abs() < 0.004, "root {root} off the surface");
        assert!(root.y > -0.005, "root {root} outside `where`");
    }
    let lengths = st.lengths();
    let mean = lengths.iter().sum::<f32>() / lengths.len() as f32;
    // The guides run 100 degrees round a 0.1 ball: about 0.18 long.
    assert!(mean > 0.14 && mean < 0.22, "mean length {mean}");
    // Inspect tells what was made, and nothing looks wrong.
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let o = r["objects"].as_array().unwrap().iter().find(|o| o["path"] == "hair").unwrap();
    assert_eq!(o["strands"]["strands"], 4000, "{o}");
    assert_eq!(o["strands"]["pointsPerStrand"], 16);
    assert!(o["warnings"].as_array().map_or(true, |w| w.is_empty()), "{}", o["warnings"]);
}

#[test]
fn inspect_warns_when_no_root_is_found() {
    // `where` far from the ball: no roots.
    let doc = ball(500, json!({"where": {"op": "transform", "translate": [2, 0, 0], "child": {"op": "sphere", "radius": 0.1}}}));
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let r = core::inspect_json(&s).unwrap();
    assert!(r.contains("no roots"), "{r}");
    // Bad settings are caught when the scene is read or built.
    let bad = ball(500, json!({"points": 1}));
    let e = core::parse_scene(&bad.to_string()).and_then(|s| core::build_glb(&s)).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("points"), "{e}");
}

#[test]
fn strands_are_written_as_lines_with_widths() {
    let doc = ball(2000, json!({"points": 10}));
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let glb = core::build_glb(&s).unwrap();
    let j = glb_json(&glb);
    let nodes = j["nodes"].as_array().unwrap();
    let node = nodes.iter().find(|n| n["name"] == "hair_strands").expect("a node for the strands");
    let hair = &node["extras"]["codeto3d"]["hair"];
    assert_eq!(hair["strands"], 2000, "{hair}");
    assert_eq!(hair["points"], 10);
    let prim = &j["meshes"][node["mesh"].as_u64().unwrap() as usize]["primitives"][0];
    assert_eq!(prim["mode"], 1, "lines");
    let attrs = &prim["attributes"];
    let count = |a: &Value| j["accessors"][a.as_u64().unwrap() as usize]["count"].as_u64().unwrap();
    assert_eq!(count(&attrs["POSITION"]), 20000);
    assert_eq!(count(&attrs["_WIDTH"]), 20000);
    // 9 pieces a strand, two indices each.
    assert_eq!(count(&prim["indices"]), 2000 * 9 * 2);
    // The material carries the hair look for Blender.
    let mat = &j["materials"][prim["material"].as_u64().unwrap() as usize];
    let look = &mat["extras"]["codeto3d"]["hair"];
    assert!(look["rootColor"].is_array() && look["tipColor"].is_array(), "{mat}");
    assert!((look["variation"].as_f64().unwrap() - 0.2).abs() < 1e-6);
}

/// Hair pixels: brown-red and darker than the plain backdrop and the skin.
fn hair_pixels(png: &[u8]) -> usize {
    let p = core::compare::decode(png).unwrap();
    p.rgb.iter().filter(|c| c[0] > c[2] + 0.03 && c[0] < 0.6 && c[1] < 0.45).count()
}

#[test]
fn the_preview_draws_strands_from_the_field_and_from_the_file() {
    let doc = ball(6000, json!({}));
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let opts = |source| RenderOptions { size: 160, views: vec![View::Angle { yaw: 20.0, pitch: 20.0, fov: 35.0 }], labels: false, bloom: false, source, ..RenderOptions::default() };
    let field = core::render_png(&s, &opts(Source::Field)).unwrap();
    let mesh = core::render_png(&s, &opts(Source::Mesh)).unwrap();
    let glb = core::build_glb(&s).unwrap();
    let file = core::render_glb_file_png(&glb, &opts(Source::Glb)).unwrap();
    // The same ball without hair, for comparison.
    let mut bald = doc.clone();
    bald["objects"].as_array_mut().unwrap().pop();
    let bald = core::render_png(&core::parse_scene(&bald.to_string()).unwrap(), &opts(Source::Field)).unwrap();
    let none = hair_pixels(&bald);
    for (name, png) in [("field", &field), ("mesh", &mesh), ("file", &file)] {
        let n = hair_pixels(png);
        assert!(n > none + 1500, "{name}: {n} hair pixels (bald {none})");
    }
}

/// Pixels that differ between two pictures of the same size.
fn changed(a: &[u8], b: &[u8]) -> usize {
    let (a, b) = (core::compare::decode(a).unwrap(), core::compare::decode(b).unwrap());
    a.rgb.iter().zip(&b.rgb).filter(|(x, y)| x.iter().zip(y.iter()).any(|(p, q)| (p - q).abs() > 0.08)).count()
}

#[test]
fn zoomed_renders_show_strands_and_a_strands_only_object_can_be_framed() {
    let doc = ball(6000, json!({}));
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mut bald = doc.clone();
    bald["objects"].as_array_mut().unwrap().pop();
    let bald = core::parse_scene(&bald.to_string()).unwrap();
    let glb = core::build_glb(&s).unwrap();
    let bald_glb = core::build_glb(&bald).unwrap();
    let opts = |source, part: Option<&str>, focus: Option<&str>, clip| RenderOptions {
        size: 160, views: vec![View::Front], labels: false, bloom: false, source,
        part: part.map(String::from), focus: focus.map(String::from), clip, ..RenderOptions::default()
    };
    // A close-up of the top of the head: every source draws the hair there.
    for spot in ["0,0.12,0.03,0.06", "-0.06,0.06,-0.06,0.06,0.16,0.08"] {
        for (name, source) in [("field", Source::Field), ("mesh", Source::Mesh)] {
            for clip in [false, true] {
                let o = opts(source, Some(spot), None, clip);
                let n = changed(&core::render_png(&s, &o).unwrap(), &core::render_png(&bald, &o).unwrap());
                assert!(n > 5000, "{name} zoom {spot} (clip {clip}): {n} pixels changed by the hair");
            }
        }
        let o = opts(Source::Glb, Some(spot), None, false);
        let n = changed(&core::render_glb_file_png(&glb, &o).unwrap(), &core::render_glb_file_png(&bald_glb, &o).unwrap());
        assert!(n > 5000, "glb zoom {spot}: {n} pixels changed by the hair");
    }
    // The hair object is only strands: zoom and object take its name.
    for source in [Source::Field, Source::Mesh] {
        let z = core::render_png(&s, &opts(source, Some("hair"), None, false)).unwrap();
        assert!(hair_pixels(&z) > 1000, "--zoom hair: {}", hair_pixels(&z));
        let o = core::render_png(&s, &opts(source, None, Some("hair"), false)).unwrap();
        assert!(hair_pixels(&o) > 1000, "--object hair: {}", hair_pixels(&o));
    }
    let z = core::render_glb_file_png(&glb, &opts(Source::Glb, Some("hair"), None, false)).unwrap();
    assert!(hair_pixels(&z) > 1000, "glb --zoom hair: {}", hair_pixels(&z));
}
