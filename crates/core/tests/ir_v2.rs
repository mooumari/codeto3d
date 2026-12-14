//! IR v2: materials, reusable defs, named parts, and v1 compatibility.

use codeto3d_core as core;
use serde_json::Value;

fn report(json: &str) -> Value {
    serde_json::from_str(&core::inspect_json(&core::parse_scene(json).unwrap()).unwrap()).unwrap()
}

fn error(json: &str) -> String {
    match core::parse_scene(json).and_then(|s| core::inspect_json(&s)) {
        Ok(_) => panic!("expected an error"),
        Err(e) => e.0,
    }
}

/// The JSON chunk of a .glb file.
fn glb_json(json: &str) -> Value {
    let glb = core::build_glb(&core::parse_scene(json).unwrap()).unwrap();
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&glb[20..20 + len]).unwrap()
}

const TWO_MATERIALS: &str = r##"{
  "version": 2,
  "materials": {
    "paint": { "color": "#cc2222", "roughness": 0.4 },
    "steel": { "color": "#aaaaaa", "metallic": 1, "roughness": 0.3 }
  },
  "objects": [{
    "name": "thing",
    "material": "paint",
    "shape": { "op": "union", "children": [
      { "op": "sphere", "radius": 0.5, "name": "body" },
      { "op": "material", "material": "steel", "name": "axle", "child":
        { "op": "transform", "translate": [1, 0, 0], "child": { "op": "box", "size": [0.4, 0.4, 0.4] } } }
    ]}
  }]
}"##;

#[test]
fn materials_become_separate_gltf_primitives() {
    let doc = glb_json(TWO_MATERIALS);
    let prims = doc["meshes"][0]["primitives"].as_array().unwrap();
    assert_eq!(prims.len(), 2);
    // Both primitives share one vertex buffer.
    assert_eq!(prims[0]["attributes"]["POSITION"], prims[1]["attributes"]["POSITION"]);
    let mats = doc["materials"].as_array().unwrap();
    let names: Vec<&str> = mats.iter().map(|m| m["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["paint", "steel"]);
    let steel = &mats[1]["pbrMetallicRoughness"];
    assert_eq!(steel["metallicFactor"], 1.0);
    // Uniformly colored parts carry their color on the material, without vertex colors.
    for p in prims {
        assert!(p["attributes"].get("COLOR_0").is_none());
    }
    let base = mats[0]["pbrMetallicRoughness"]["baseColorFactor"][0].as_f64().unwrap();
    let expected = core::color::srgb_to_linear(0xcc as f32 / 255.0) as f64;
    assert!((base - expected).abs() < 1e-3, "{base} vs {expected}");
}

#[test]
fn inspect_reports_materials_and_named_parts() {
    let r = report(TWO_MATERIALS);
    let o = &r["objects"][0];
    let mats = o["materials"].as_object().unwrap();
    assert!(mats["paint"].as_u64().unwrap() > 0);
    assert!(mats["steel"].as_u64().unwrap() > 0);
    let parts = o["parts"].as_array().unwrap();
    let axle = parts.iter().find(|p| p["name"] == "axle").expect("axle part");
    let cx = axle["worldBounds"]["center"][0].as_f64().unwrap();
    assert!((cx - 1.0).abs() < 1e-3, "axle center x {cx}");
    assert!(parts.iter().any(|p| p["name"] == "body"));
}

#[test]
fn smooth_blends_keep_vertex_colors() {
    let doc = glb_json(
        r##"{"objects":[{"name":"blob","shape":{"op":"union","smooth":0.3,"children":[
            {"op":"color","color":"#ff0000","child":{"op":"sphere","radius":0.5}},
            {"op":"color","color":"#0000ff","child":{"op":"transform","translate":[0.7,0,0],
              "child":{"op":"sphere","radius":0.5}}}]}}]}"##,
    );
    let p = &doc["meshes"][0]["primitives"][0];
    assert!(p["attributes"].get("COLOR_0").is_some());
    assert_eq!(doc["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"][0], 1.0);
}

#[test]
fn defs_are_reused_and_parts_listed_per_use() {
    let r = report(
        r##"{"version":2,
          "defs": { "wheel": { "op": "cylinder", "radius": 0.3, "height": 0.1, "name": "wheel" } },
          "objects":[{"name":"cart","shape":{"op":"union","children":[
            {"op":"transform","translate":[-1,0,0],"child":{"op":"ref","def":"wheel"}},
            {"op":"transform","translate":[1,0,0],"child":{"op":"ref","def":"wheel"}}]}}]}"##,
    );
    let o = &r["objects"][0];
    assert_eq!(o["pieces"], 2);
    let names: Vec<&str> = o["parts"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["wheel[0]", "wheel[1]"]);
}

#[test]
fn def_cycles_are_rejected() {
    let e = error(
        r#"{"version":2,"defs":{
            "a":{"op":"union","children":[{"op":"ref","def":"b"}]},
            "b":{"op":"round","radius":0.1,"child":{"op":"ref","def":"a"}}},
          "objects":[{"name":"x","shape":{"op":"ref","def":"a"}}]}"#,
    );
    assert!(e.contains("loop") && e.contains("a -> b -> a"), "{e}");
}

#[test]
fn unknown_names_are_reported() {
    let e = error(r#"{"version":2,"objects":[{"name":"x","shape":{"op":"ref","def":"nope"}}]}"#);
    assert!(e.contains("nope"), "{e}");
    let e = error(r#"{"version":2,"objects":[{"name":"x","material":"gold","shape":{"op":"sphere","radius":1}}]}"#);
    assert!(e.contains("gold"), "{e}");
    let e = error(
        r#"{"version":2,"materials":{"m":{"roughness":2}},"objects":[{"name":"x","shape":{"op":"sphere","radius":1}}]}"#,
    );
    assert!(e.contains("roughness"), "{e}");
    let e = error(r#"{"objects":[{"name":"x"},{"name":"x"}]}"#);
    assert!(e.contains("sibling"), "{e}");
}

#[test]
fn version_1_documents_still_work() {
    let doc = glb_json(
        r##"{"version":1,"objects":[{"name":"s","material":{"color":"#00ff00","metallic":0.5},
            "shape":{"op":"sphere","radius":1}}]}"##,
    );
    let m = &doc["materials"][0]["pbrMetallicRoughness"];
    assert_eq!(m["metallicFactor"], 0.5);
    assert!((m["baseColorFactor"][1].as_f64().unwrap() - 1.0).abs() < 1e-6);
}

#[test]
fn newer_versions_are_rejected() {
    let e = core::parse_scene(r#"{"version":99,"objects":[]}"#).err().unwrap().0;
    assert!(e.contains("99"), "{e}");
}

#[test]
fn glowing_and_see_through_materials_export() {
    let doc = glb_json(
        r##"{"version":2,"materials":{"lamp":{"color":"#ffffff","emissive":"#ff8000","emissiveStrength":3},
            "glass":{"color":"#88aaff","opacity":0.25}},
            "objects":[{"name":"a","material":"lamp","shape":{"op":"sphere","radius":0.5}},
                       {"name":"b","material":"glass","transform":{"translate":[2,0,0]},"shape":{"op":"sphere","radius":0.5}}]}"##,
    );
    let mats = doc["materials"].as_array().unwrap();
    let lamp = mats.iter().find(|m| m["name"] == "lamp").unwrap();
    assert_eq!(lamp["emissiveFactor"][0], 1.0);
    assert_eq!(lamp["extensions"]["KHR_materials_emissive_strength"]["emissiveStrength"], 3.0);
    assert!(doc["extensionsUsed"].as_array().unwrap().iter().any(|e| e == "KHR_materials_emissive_strength"));
    let glass = mats.iter().find(|m| m["name"] == "glass").unwrap();
    assert_eq!(glass["alphaMode"], "BLEND");
    assert_eq!(glass["pbrMetallicRoughness"]["baseColorFactor"][3], 0.25);
    let e = error(r#"{"version":2,"materials":{"m":{"opacity":1.5}},"objects":[{"name":"x","shape":{"op":"sphere","radius":1}}]}"#);
    assert!(e.contains("opacity"), "{e}");
}

#[test]
fn inspect_locates_pieces_and_hollow_spaces() {
    let r = report(
        r#"{"version":2,"objects":[{"name":"x","shape":{"op":"union","children":[
            {"op":"subtract","name":"body","base":{"op":"sphere","radius":0.5},"cuts":[{"op":"sphere","radius":0.2}]},
            {"op":"transform","name":"eye","translate":[0.8,0,0],"child":{"op":"sphere","radius":0.1}}]}}]}"#,
    );
    let o = &r["objects"][0];
    assert_eq!(o["pieces"], 2);
    assert_eq!(o["hollowSpaces"], 1);
    let list = o["pieceList"].as_array().unwrap();
    assert!(list.iter().any(|p| p["part"] == "eye" && p.get("hollow").is_none()));
    assert!(list.iter().any(|p| p["part"] == "body" && p["hollow"] == true));
    let w = o["warnings"].as_array().unwrap();
    assert!(w.iter().any(|w| w.as_str().unwrap().contains("in part \"eye\"")), "{w:?}");

    // A room behind glass (a lantern) can be seen: no hidden-space warning.
    let r = report(
        r##"{"version":2,"materials":{"glass":{"color":"#ccddff","opacity":0.3}},"objects":[{"name":"x","shape":{"op":"union","children":[
            {"op":"subtract","base":{"op":"sphere","radius":0.5},"cuts":[{"op":"sphere","radius":0.4},
              {"op":"transform","translate":[0,0.6,0],"child":{"op":"box","size":[2,0.6,2]}}]},
            {"op":"material","material":"glass","child":{"op":"intersect","children":[
              {"op":"subtract","base":{"op":"sphere","radius":0.5},"cuts":[{"op":"sphere","radius":0.4}]},
              {"op":"transform","translate":[0,0.6,0],"child":{"op":"box","size":[2,0.6,2]}}]}}]}}]}"##,
    );
    let o = &r["objects"][0];
    let w: Vec<&str> = o["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
    assert!(!w.iter().any(|w| w.contains("hollow")), "{w:?}");
}

#[test]
fn render_can_focus_one_object() {
    let s = core::parse_scene(
        r#"{"version":2,"objects":[{"name":"big","shape":{"op":"sphere","radius":2}},
            {"name":"small","transform":{"translate":[5,0,0]},"shape":{"op":"box","size":[0.1,0.1,0.1]}}]}"#,
    )
    .unwrap();
    for source in [core::Source::Field, core::Source::Mesh] {
        let opts = |focus: Option<&str>| core::RenderOptions {
            size: 64,
            views: vec![core::View::Front],
            source,
            focus: focus.map(String::from),
            ..Default::default()
        };
        let all = core::render_png(&s, &opts(None)).unwrap();
        let one = core::render_png(&s, &opts(Some("small"))).unwrap();
        assert_ne!(all, one);
    }
    let e = core::render_png(&s, &core::RenderOptions { focus: Some("nope".into()), ..Default::default() }).unwrap_err();
    assert!(e.to_string().contains("small"), "{e}");
}

#[test]
fn focusing_a_child_draws_it_the_same_without_its_parent() {
    // Only the focused child is meshed; the parent above it still places it.
    let with = |parent: &str| {
        core::parse_scene(&format!(
            r#"{{"version":2,"settings":{{"voxelSize":0.02}},"objects":[{{"name":"p",{parent}"transform":{{"translate":[1,0,0]}},
                "children":[{{"name":"c","transform":{{"translate":[0,1,0]}},"shape":{{"op":"box","size":[0.3,0.2,0.1]}}}}]}}]}}"#
        ))
        .unwrap()
    };
    let opts = core::RenderOptions { size: 64, views: vec![core::View::Front], source: core::Source::Mesh, focus: Some("p/c".into()), ..Default::default() };
    let a = core::render_png(&with(r#""shape":{"op":"sphere","radius":0.5},"#), &opts).unwrap();
    let b = core::render_png(&with(""), &opts).unwrap();
    assert_eq!(a, b);
}

#[test]
fn inspect_warns_about_parts_thinner_than_the_grid() {
    let r = report(
        r##"{"version":2,"settings":{"voxelSize":0.02},"objects":[{"name":"x","voxelSize":0.02,"shape":{"op":"union","children":[
            {"op":"shell","name":"cup","thickness":0.01,"child":{"op":"sphere","radius":0.5}},
            {"op":"transform","scale":[0.5,0.5,0.5],"child":{"op":"sphere","name":"bead","radius":0.015}},
            {"op":"paint","child":{"op":"sphere","name":"fine","radius":0.2},
             "region":{"op":"color","color":"#ff0000","child":{"op":"box","name":"stripe","size":[1,0.005,1]}}}]}}]}"##,
    );
    let w: Vec<&str> = r["objects"][0]["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
    assert!(w.iter().any(|w| w.contains("shell") && w.contains("\"cup\"") && w.contains("0.5 voxels")), "{w:?}");
    // Scaled down by half: 0.015 radius is 0.015 across, under one voxel.
    assert!(w.iter().any(|w| w.contains("\"bead\"")), "{w:?}");
    // "fine" is thick enough: no warning calls it too thin. (It may still be
    // listed among the separate pieces the thin cup breaks into, which are
    // ranked by triangles: a coarser mesh moves it up that list.)
    assert!(!w.iter().any(|w| w.contains("\"fine\"") && !w.contains("separate pieces")), "{w:?}");
    // A thin paint stripe only colors the surface: it is warned about as a
    // painted line that breaks up, not as a part that may vanish.
    assert!(w.iter().any(|w| w.contains("\"stripe\"") && w.contains("painted lines")), "{w:?}");
    assert!(!w.iter().any(|w| w.contains("\"stripe\"") && w.contains("may vanish")), "{w:?}");
}

#[test]
fn inspect_warns_about_thin_walls_made_by_cutting() {
    // A cup cut out of a cylinder: no single part is thin, but the wall left is.
    // (The object sets its own voxelSize, so automatic detail stays off.) Made
    // of straight cones, so it comes from the grid (cylinders alone are now
    // made exactly, their walls as thin as written).
    let cup = |inner: f32| {
        report(&format!(
            r#"{{"version":2,"settings":{{"voxelSize":0.008}},"objects":[{{"name":"x","voxelSize":0.008,"shape":{{"op":"subtract",
            "base":{{"op":"cone","bottomRadius":0.3,"topRadius":0.3,"height":0.6}},
            "cuts":[{{"op":"transform","translate":[0,0.05,0],"child":{{"op":"cone","bottomRadius":{inner},"topRadius":{inner},"height":0.6}}}}]}}}}]}}"#
        ))
    };
    let warns = |r: &Value| r["objects"][0]["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect::<Vec<_>>();
    let w = warns(&cup(0.293));
    assert!(w.iter().any(|w| w.contains("walls thinner")), "{w:?}");
    let w = warns(&cup(0.26));
    assert!(!w.iter().any(|w| w.contains("walls thinner")), "{w:?}");
    // Sharp tips and edges are thin only right at the point: no warning.
    let r = report(
        r#"{"version":2,"settings":{"voxelSize":0.008},"objects":[
        {"name":"teeth","shape":{"op":"repeat","spacing":[0.12,1,1],"count":[6,1,1],"child":{"op":"cone","bottomRadius":0.04,"topRadius":0,"height":0.25}}},
        {"name":"wedge","shape":{"op":"extrude","points":[[0,0],[0.5,0],[0,0.12]],"depth":0.4}}]}"#,
    );
    for o in r["objects"].as_array().unwrap() {
        let w: Vec<&str> = o["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
        assert!(!w.iter().any(|w| w.contains("walls thinner")), "{}: {w:?}", o["name"]);
        // ...and no finer mesh for them either.
        assert!(o.get("autoDetail").is_none(), "{}: {}", o["name"], o["autoDetail"]);
    }
}

#[test]
fn thin_walls_get_smaller_cells_on_their_own() {
    // The same thin cup, but the object leaves voxelSize to the scene: it is meshed
    // again with smaller cells, so the wall comes out whole and nothing warns.
    let r = report(
        r#"{"version":2,"settings":{"voxelSize":0.008},"objects":[{"name":"x","shape":{"op":"subtract",
        "base":{"op":"cone","bottomRadius":0.3,"topRadius":0.3,"height":0.6},
        "cuts":[{"op":"transform","translate":[0,0.05,0],"child":{"op":"cone","bottomRadius":0.293,"topRadius":0.293,"height":0.6}}]}}]}"#,
    );
    let o = &r["objects"][0];
    let w: Vec<&str> = o["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
    assert!(o["autoDetail"].as_str().is_some_and(|s| s.contains("thin walls")), "{o}");
    assert!(!w.iter().any(|w| w.contains("walls thinner")), "{w:?}");
    assert!(o["voxelSize"].as_f64().unwrap() < 0.004, "{}", o["voxelSize"]);
    assert_eq!(o["pieces"], 1, "{o}");
    assert_eq!(o["openEdges"], 0, "{o}");
    // A thick cup needs nothing.
    let r = report(
        r#"{"version":2,"settings":{"voxelSize":0.008},"objects":[{"name":"x","shape":{"op":"subtract",
        "base":{"op":"cone","bottomRadius":0.3,"topRadius":0.3,"height":0.6},
        "cuts":[{"op":"transform","translate":[0,0.05,0],"child":{"op":"cone","bottomRadius":0.26,"topRadius":0.26,"height":0.6}}]}}]}"#,
    );
    assert!(r["objects"][0].get("autoDetail").is_none(), "{}", r["objects"][0]);
    // A group that sets voxelSize chooses for its children too: no finer mesh, a warning.
    let r = report(
        r#"{"version":2,"settings":{"voxelSize":0.008},"objects":[{"name":"g","voxelSize":0.008,"children":[{"name":"x","shape":{"op":"subtract",
        "base":{"op":"cone","bottomRadius":0.3,"topRadius":0.3,"height":0.6},
        "cuts":[{"op":"transform","translate":[0,0.05,0],"child":{"op":"cone","bottomRadius":0.293,"topRadius":0.293,"height":0.6}}]}}]}]}"#,
    );
    let o = r["objects"].as_array().unwrap().iter().find(|o| o["path"] == "g/x").unwrap();
    assert!(o.get("autoDetail").is_none(), "{o}");
    assert!(o["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("walls thinner")), "{o}");
}

#[test]
fn expected_pieces_quiet_the_pieces_warning() {
    let scene = |pieces: &str| {
        format!(
            r#"{{"version":2,"objects":[{{"name":"visor",{pieces}"shape":{{"op":"union","children":[
            {{"op":"transform","translate":[-0.5,0,0],"child":{{"op":"sphere","radius":0.2}}}},
            {{"op":"transform","translate":[0.5,0,0],"child":{{"op":"sphere","radius":0.2}}}}]}}}}]}}"#
        )
    };
    let warns = |r: &Value| r["objects"][0]["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect::<Vec<_>>();
    let w = warns(&report(&scene("")));
    assert!(w.iter().any(|w| w.contains("pieces(2)")), "{w:?}");
    assert!(warns(&report(&scene(r#""pieces":2,"#))).iter().all(|w| !w.contains("pieces")));
    let w = warns(&report(&scene(r#""pieces":3,"#)));
    assert!(w.iter().any(|w| w.contains("expected 3")), "{w:?}");
}

#[test]
fn children_inherit_voxel_size_and_tolerance() {
    let r = report(
        r#"{"version":2,"settings":{"voxelSize":0.1},"objects":[{"name":"group","voxelSize":0.01,"tolerance":0,"children":[
            {"name":"ball","shape":{"op":"sphere","radius":0.5}},
            {"name":"coarse","voxelSize":0.05,"shape":{"op":"sphere","radius":0.5}}]}]}"#,
    );
    let kids = r["objects"].as_array().unwrap();
    let get = |p: &str| kids.iter().find(|o| o["path"] == p).unwrap();
    let ball = get("group/ball");
    assert!(ball["voxelSize"].as_f64().unwrap() < 0.011, "{ball}");
    assert!(get("group/coarse")["voxelSize"].as_f64().unwrap() > 0.04);
}

#[test]
fn previews_see_through_glass_and_show_glow() {
    // A red cube inside a glass ball, seen from the front.
    let scene = |opacity: f32, glow: &str| {
        core::parse_scene(&format!(
            r##"{{"version":2,"materials":{{"glass":{{"color":"#ffffff","opacity":{opacity}}},"lamp":{{"color":"#202020"{glow}}}}},"objects":[
            {{"name":"cube","shape":{{"op":"color","color":"#ff0000","child":{{"op":"box","size":[0.5,0.5,0.5]}}}}}},
            {{"name":"ball","material":"glass","shape":{{"op":"sphere","radius":1}}}},
            {{"name":"bulb","material":"lamp","transform":{{"translate":[2,0,0]}},"shape":{{"op":"sphere","radius":0.3}}}}]}}"##
        ))
        .unwrap()
    };
    let center = |s: &core::Scene, source: core::Source, x: f32| -> [i32; 3] {
        let opts = core::RenderOptions { size: 64, views: vec![core::View::Front], source, ..Default::default() };
        let png = core::render_png(s, &opts).unwrap();
        let dec = png::Decoder::new(std::io::Cursor::new(png));
        let mut r = dec.read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size()];
        r.next_frame(&mut buf).unwrap();
        // The scene spans x from -1 to 2.3 (center 0.65); the front view shows
        // 1.12 times half the widest side each way. The tile's middle row.
        let u = (x - 0.65) / (3.3 * 0.5 * 1.12);
        let px = (u + 1.0) * 0.5 * 64.0;
        let i = (32 * 64 + px as usize) * 3;
        [buf[i] as i32, buf[i + 1] as i32, buf[i + 2] as i32]
    };
    for source in [core::Source::Field, core::Source::Mesh] {
        let solid = center(&scene(1.0, ""), source, 0.0);
        let glass = center(&scene(0.3, ""), source, 0.0);
        assert!(solid[0] < solid[1] + 40, "solid ball should hide the cube: {solid:?} ({source:?})");
        assert!(glass[0] > glass[1] + 40, "the cube should show through: {glass:?} ({source:?})");
        let dark = center(&scene(1.0, ""), source, 2.0);
        let lit = center(&scene(1.0, r##","emissive":"#ffff00""##), source, 2.0);
        assert!(lit[0] > dark[0] + 60, "glow: {dark:?} -> {lit:?} ({source:?})");
    }
}

#[test]
fn paint_regions_keep_the_material_under_them_unless_they_set_one() {
    let r = report(
        r##"{"version":2,"materials":{"enamel":{"roughness":0.2},"red":{"color":"#ff0000"}},"objects":[
        {"name":"keep","shape":{"op":"paint","child":{"op":"material","material":"enamel","child":{"op":"sphere","radius":0.5}},
            "region":{"op":"color","color":"#0000ff","child":{"op":"transform","translate":[0.3,0,0],"child":{"op":"box","size":[0.4,0.4,0.4]}}}}},
        {"name":"own","shape":{"op":"paint","child":{"op":"material","material":"enamel","child":{"op":"sphere","radius":0.5}},
            "region":{"op":"material","material":"red","child":{"op":"transform","translate":[0.3,0,0],"child":{"op":"box","size":[0.4,0.4,0.4]}}}}}]}"##,
    );
    let mats = |i: usize| r["objects"][i]["materials"].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(mats(0), ["enamel"]);
    assert_eq!(mats(1), ["enamel", "red"]);
}

#[test]
fn inspect_names_the_part_a_piece_is_really_on() {
    // A tilted rod's loose bounds cover the ball's center; the ball is the bigger
    // box, so picking the smallest box around the point said "rod".
    let r = report(
        r#"{"version":2,"settings":{"voxelSize":0.05},"objects":[{"name":"x","shape":{"op":"union","children":[
            {"op":"transform","name":"rod","rotate":[0,0,45],"child":{"op":"box","size":[3,0.1,0.1]}},
            {"op":"transform","name":"ball","translate":[1,-1,0],"child":{"op":"sphere","radius":1}}]}}]}"#,
    );
    let w = r["objects"][0]["warnings"].to_string();
    assert!(w.contains("separate pieces"), "{w}");
    // The ball's piece (centered at [1, -1, 0]) is named as the ball.
    assert!(w.contains(r#"(in part \"ball\")"#), "{w}");
    assert!(w.contains(r#"(in part \"rod\")"#), "{w}");
}

#[test]
fn inspect_warns_about_painted_lines_thinner_than_a_voxel() {
    // (On a rounded wall: on a sharp one the paint is cut in exactly.)
    let warn = |width: f32| {
        report(&format!(
            r##"{{"version":2,"settings":{{"voxelSize":0.08}},"objects":[{{"name":"wall","shape":{{"op":"paint",
                "child":{{"op":"box","size":[4,2,0.6],"round":0.05}},
                "region":{{"op":"color","color":"#555555","child":{{"op":"box","size":[{width},3,3]}}}}}}}}]}}"##
        ))["objects"][0]["warnings"]
            .to_string()
    };
    assert!(warn(0.05).contains("painted lines thinner than a voxel"), "{}", warn(0.05));
    assert!(!warn(0.12).contains("paint region"), "{}", warn(0.12));
}

#[test]
fn a_mirrored_pair_needs_no_pieces_count() {
    let warnings = |child: &str| {
        report(&format!(
            r#"{{"version":2,"settings":{{"voxelSize":0.05}},"objects":[{{"name":"lights","shape":{{"op":"mirror","axes":"x","child":{child}}}}}]}}"#
        ))["objects"][0]["warnings"]
            .to_string()
    };
    let one = r#"{"op":"transform","translate":[1,0,0],"child":{"op":"sphere","radius":0.3}}"#;
    assert!(!warnings(one).contains("separate pieces"), "{}", warnings(one));
    // Two pieces on each side is still worth a word.
    let two = r#"{"op":"union","children":[
        {"op":"transform","translate":[1,0,0],"child":{"op":"sphere","radius":0.3}},
        {"op":"transform","translate":[1,1,0],"child":{"op":"sphere","radius":0.3}}]}"#;
    assert!(warnings(two).contains("4 separate pieces"), "{}", warnings(two));
}

#[test]
fn inspect_names_no_part_when_none_is_near() {
    // A loose ball in the middle of a named tire is inside the tire's box but far
    // from it: it is in no part.
    let r = report(
        r#"{"version":2,"settings":{"voxelSize":0.02},"objects":[{"name":"wheel","shape":{"op":"union","children":[
            {"op":"torus","name":"tire","majorRadius":1,"minorRadius":0.15},
            {"op":"sphere","radius":0.1}]}}]}"#,
    );
    let w = r["objects"][0]["warnings"].to_string();
    assert!(w.contains("separate pieces"), "{w}");
    assert_eq!(w.matches(r#"(in part \"tire\")"#).count(), 1, "{w}");
}

#[test]
fn walls_too_thin_to_mesh_at_all_are_still_found() {
    // A flat sign half a cell thick (the first mesh is empty) and a cup whose wall
    // is an eighth of the scene's cell: both are found from the field and come
    // out whole. (The sign cut by a big box: a box, rounded or not, is made
    // exactly from its shape, with no grid.)
    let r = report(
        r#"{"version":2,"settings":{"voxelSize":0.004},"objects":[{"name":"sign","shape":{"op":"intersect","children":[{"op":"box","size":[0.2,0.12,0.002],"round":0.0004},{"op":"box","size":[50,50,50]}]}}]}"#,
    );
    let o = &r["objects"][0];
    assert!(o["autoDetail"].is_string(), "{o}");
    assert_eq!(o["pieces"], 1, "{o}");
    assert!(o["triangles"].as_u64().unwrap() > 0, "{o}");
    let r = report(
        r#"{"version":2,"settings":{"voxelSize":0.004},"objects":[{"name":"sign","shape":{"op":"box","size":[0.2,0.12,0.002]}}]}"#,
    );
    let o = &r["objects"][0];
    assert!(o.get("autoDetail").is_none(), "{o}");
    assert_eq!(o["triangles"], 12, "{o}");
    let cup = |op: &str| {
        let (a, b) = if op == "cylinder" {
            (r#""op":"cylinder","radius":0.05"#, r#""op":"cylinder","radius":0.045"#)
        } else {
            (r#""op":"cone","bottomRadius":0.05,"topRadius":0.05"#, r#""op":"cone","bottomRadius":0.045,"topRadius":0.045"#)
        };
        let r = report(&format!(
            r#"{{"version":2,"settings":{{"voxelSize":0.04}},"objects":[{{"name":"cup","shape":{{"op":"subtract",
            "base":{{{a},"height":0.1}},
            "cuts":[{{"op":"transform","translate":[0,0.005,0],"child":{{{b},"height":0.1}}}}]}}}}]}}"#
        ));
        r["objects"][0].clone()
    };
    let full = std::f64::consts::PI * (0.05f64.powi(2) * 0.1 - 0.045f64.powi(2) * 0.095);
    // Of straight cones: from the grid, found thin and made finer.
    let o = cup("cone");
    assert!(o["autoDetail"].is_string(), "{o}");
    assert_eq!(o["pieces"], 1, "{o}");
    assert!((o["volume"].as_f64().unwrap() / full - 1.0).abs() < 0.1, "{} vs {full}", o["volume"]);
    // Of cylinders: made exactly, whole, with no finer grid.
    let o = cup("cylinder");
    assert_eq!(o["pieces"], 1, "{o}");
    assert!((o["volume"].as_f64().unwrap() / full - 1.0).abs() < 0.01, "{} vs {full}", o["volume"]);
    assert!(o["warnings"].as_array().unwrap().is_empty(), "{o}");
}

#[test]
fn automatic_detail_stays_cheap_on_big_sheets_and_blades() {
    // A 3 m sheet 2 mm thick (cut by a big box: not made from its shape) would
    // need millions of cells: no new mesh, a warning.
    let r = report(r#"{"version":2,"objects":[{"name":"sheet","shape":{"op":"transform","rotate":[10,0,0],"child":{"op":"intersect","children":[{"op":"box","size":[3,0.002,3],"round":0.0004},{"op":"box","size":[50,50,50]}]}}}]}"#);
    let o = &r["objects"][0];
    assert!(o.get("autoDetail").is_none(), "{o}");
    assert!(o["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("too thin even for automatic detail")), "{o}");
    assert!(o["triangles"].as_u64().unwrap() < 100_000, "{}", o["triangles"]);
    // A wedge tapering to a sharp edge: smaller cells, but not absurdly so.
    let r = report(
        r#"{"version":2,"settings":{"voxelSize":0.0025},"objects":[{"name":"blade","shape":{"op":"extrude","points":[[0,0],[0.2,0],[0.2,0.004]],"depth":0.04}}]}"#,
    );
    let o = &r["objects"][0];
    assert!(o["voxelSize"].as_f64().unwrap() > 0.0025 / 8.0, "{o}");
}

#[test]
fn automatic_detail_keeps_thin_parts_of_thicker_objects() {
    // A lamp in a 6 m room (cells near 4 cm): a 1.6 cm pole and a 2 mm shade. The
    // first finer cells come from the pole; one more round finds the shade.
    let lamp = r#"{"op":"union","children":[
        {"op":"cylinder","radius":0.008,"height":0.35},
        {"op":"transform","translate":[0,0.2,0],"child":{"op":"subtract","base":{"op":"cylinder","radius":0.15,"height":0.2},
          "cuts":[{"op":"cylinder","radius":0.148,"height":0.21}]}}]}"#;
    let r = report(&format!(
        r#"{{"version":2,"objects":[{{"name":"floor","shape":{{"op":"box","size":[6,0.1,6]}}}},{{"name":"lamp","shape":{lamp}}}]}}"#
    ));
    let o = &r["objects"][1];
    assert!(o.get("autoDetail").is_some(), "{o}");
    // (The shade floats round the pole: two pieces, both whole.) True volume: the
    // pole 7.04e-5 and the shade 3.74e-4.
    assert_eq!(o["pieces"], 2, "{o}");
    let v = o["volume"].as_f64().unwrap();
    assert!((v - 4.44e-4).abs() < 0.2e-4, "{v}");
    // The shade alone, too thin for the room's cells to show at all: it is not lost.
    let shade = r#"{"op":"subtract","base":{"op":"cylinder","radius":0.15,"height":0.2},"cuts":[{"op":"cylinder","radius":0.149,"height":0.21}]}"#;
    let r = report(&format!(
        r#"{{"version":2,"objects":[{{"name":"floor","shape":{{"op":"box","size":[6,0.1,6]}}}},{{"name":"shade","shape":{shade}}}]}}"#
    ));
    let o = &r["objects"][1];
    assert_eq!(o["pieces"], 1, "{o}");
    // A 7 cm apple in a room of 5 cm cells comes out round, not as a few flat faces.
    let r = report(
        r#"{"version":2,"objects":[{"name":"floor","shape":{"op":"box","size":[8,0.1,8]}},{"name":"apple","shape":{"op":"sphere","radius":0.04}}]}"#,
    );
    let o = &r["objects"][1];
    assert!(o["voxelSize"].as_f64().unwrap() < 0.015, "{o}");
    // A tiny volume is shown as itself, not rounded to 0.
    let r = report(r#"{"version":2,"settings":{"voxelSize":0.0005},"objects":[{"name":"bead","shape":{"op":"sphere","radius":0.005}}]}"#);
    let v = r["objects"][0]["volume"].as_f64().unwrap();
    assert!((v - 5.24e-7).abs() < 0.3e-7, "{v}");
}

#[test]
fn small_volumes_far_from_the_middle_stay_right() {
    // A 1 cm bead 3 m from the world's middle: summing from there in single
    // precision lost every digit (letters came out 200 times too big, or negative).
    for at in ["[0,0,0]", "[-1,1.4,-2.89]", "[40,3,-25]"] {
        let r = report(&format!(
            r#"{{"version":2,"objects":[{{"name":"bead","voxelSize":0.0005,"transform":{{"translate":{at}}},"shape":{{"op":"sphere","radius":0.005}}}}]}}"#
        ));
        let o = &r["objects"][0];
        let v = o["volume"].as_f64().unwrap();
        assert!((v - 5.24e-7).abs() < 0.3e-7, "{at}: {v}");
        assert_eq!(o["hollowSpaces"], 0, "{at}: {o}");
    }
}

#[test]
fn needles_in_a_big_hall_are_not_lost() {
    // A 0.5 mm needle 3 cm long in a 20 m hall asks for cells finer than the
    // guard allows (1000 times the hall's); the finest allowed still give it a few
    // cells across, so it is tried, not dropped.
    let r = report(
        r#"{"version":2,"objects":[{"name":"floor","shape":{"op":"box","size":[20,0.1,20]}},
            {"name":"needle","shape":{"op":"cylinder","radius":0.00025,"height":0.03}}]}"#,
    );
    let o = &r["objects"][1];
    assert_eq!(o["pieces"], 1, "{o}");
    let v = o["volume"].as_f64().unwrap();
    assert!((v - 5.9e-9).abs() < 1.0e-9, "{v}");
}
