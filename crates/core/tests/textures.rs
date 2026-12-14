//! Baked textures: UVs, pictures and materials in the .glb.

use codeto3d_core as core;
use serde_json::Value;

/// A blue box with a thin white band painted around it.
fn banded(textures: &str) -> core::Scene {
    core::parse_scene(&format!(
        r##"{{"version":2,"settings":{{"voxelSize":0.02{textures}}},
        "materials":{{"paint":{{"color":"#ffffff","metallic":1,"roughness":0.2}}}},
        "objects":[{{"name":"b","shape":{{"op":"paint",
            "region":{{"op":"material","material":"paint","child":{{"op":"box","size":[2,0.06,2]}}}},
            "child":{{"op":"color","color":"#2050c0","child":{{"op":"box","size":[1,1,1]}}}}}}}}]}}"##
    ))
    .unwrap()
}

/// A PNG or JPEG picture: (width, height, RGB bytes).
fn decode(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        let mut d = png::Decoder::new(bytes).read_info().unwrap();
        let mut buf = vec![0; d.output_buffer_size()];
        let info = d.next_frame(&mut buf).unwrap();
        (info.width, info.height, buf)
    } else {
        let mut d = jpeg_decoder::Decoder::new(bytes);
        let buf = d.decode().unwrap();
        let info = d.info().unwrap();
        (info.width as u32, info.height as u32, buf)
    }
}

fn json_of(glb: &[u8]) -> Value {
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&glb[20..20 + len]).unwrap()
}

fn triangles(scene: &core::Scene) -> usize {
    let mats = core::material::Materials::from_scene(scene).unwrap();
    core::build_objects(scene, &mats).unwrap().iter().map(|o| o.mesh.triangle_count()).sum()
}

#[test]
fn textures_are_baked_into_the_glb() {
    let glb = core::build_glb(&banded(r#","textures":{"size":256}"#)).unwrap();
    let j = json_of(&glb);
    assert_eq!(j["images"].as_array().unwrap().len(), 3, "color, normal, metal/rough");
    assert_eq!(j["samplers"].as_array().unwrap().len(), 1);
    for p in j["meshes"][0]["primitives"].as_array().unwrap() {
        let a = &p["attributes"];
        assert!(a.get("TEXCOORD_0").is_some() && a.get("TANGENT").is_some());
        assert!(a.get("COLOR_0").is_none(), "colors come from the picture");
    }
    // Materials keep their own names and read the pictures. The thin band owns
    // no triangles (it lives in the pictures); inspect lists it as a paint.
    let mats = j["materials"].as_array().unwrap();
    let names: Vec<&str> = mats.iter().map(|m| m["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"default"), "{names:?}");
    let report: Value = serde_json::from_str(&core::inspect_json(&banded(r#","textures":{"size":256}"#)).unwrap()).unwrap();
    let o = &report["objects"][0];
    let listed = o["materials"].get("paint").is_some() || o["paints"].as_array().unwrap().iter().any(|p| p == "paint");
    assert!(listed, "{o}");
    for m in mats {
        let pbr = &m["pbrMetallicRoughness"];
        assert!(pbr.get("baseColorTexture").is_some() && pbr.get("metallicRoughnessTexture").is_some());
        assert!(m.get("normalTexture").is_some());
    }
}

#[test]
fn the_color_picture_holds_both_paints() {
    let glb = core::build_glb(&banded(r#","textures":{"size":256}"#)).unwrap();
    let j = json_of(&glb);
    let bin_at = 20 + u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize + 8;
    let image = |i: usize| {
        let v = &j["bufferViews"][j["images"][i]["bufferView"].as_u64().unwrap() as usize];
        let (o, n) = (v["byteOffset"].as_u64().unwrap() as usize, v["byteLength"].as_u64().unwrap() as usize);
        decode(&glb[bin_at + o..bin_at + o + n]).2
    };
    let base = image(0);
    let px: Vec<&[u8]> = base.chunks_exact(3).collect();
    assert!(px.iter().any(|p| p[0] > 240 && p[1] > 240 && p[2] > 240), "white band");
    assert!(px.iter().any(|p| p[2] > 150 && p[0] < 60), "blue body");
    // The band is metal: some pixels blue (metal) 255, others 0.
    let mr = image(2);
    assert!(mr.chunks_exact(3).any(|p| p[2] == 255) && mr.chunks_exact(3).any(|p| p[2] == 0));
    // The box is flat: almost every normal pixel says "no bump".
    let normal = image(1);
    let flat = normal.chunks_exact(3).filter(|p| p[2] > 250).count();
    assert!(flat * 10 > normal.len() / 3 * 9, "{flat}");
}

#[test]
fn painted_lines_cost_no_triangles_with_textures() {
    let plain = triangles(&banded(""));
    let textured = triangles(&banded(r#","textures":true"#));
    assert!(textured * 2 < plain, "{textured} vs {plain}");
}

#[test]
fn texture_sizes_are_checked() {
    let e = core::parse_scene(r#"{"version":2,"settings":{"textures":{"size":10}},"objects":[]}"#).unwrap_err();
    assert!(e.0.contains("textures size"), "{}", e.0);
    assert!(core::parse_scene(r#"{"version":2,"settings":{"textures":"yes"},"objects":[]}"#).is_err());
}

fn wood_box(settings: &str) -> core::Scene {
    core::parse_scene(&format!(
        r##"{{"version":2,"settings":{{"voxelSize":0.02{settings}}},
        "materials":{{"oak":{{"color":"#b07a45","pattern":{{"kind":"wood","color2":"#5a3418","scale":0.05,"axis":[1,0,0]}}}}}},
        "objects":[{{"name":"plank","material":"oak","shape":{{"op":"box","size":[1,0.2,0.4]}}}}]}}"##
    ))
    .unwrap()
}

#[test]
fn a_pattern_turns_textures_on_and_shows_in_them() {
    let glb = core::build_glb(&wood_box("")).unwrap();
    let j = json_of(&glb);
    assert_eq!(j["images"].as_array().map(|a| a.len()), Some(3), "a pattern needs textures");
    // Color as JPEG (small), shine as PNG (exact); bumps as JPEG when that is
    // much smaller (wood grain bumps all over), else PNG.
    let mimes: Vec<&str> = j["images"].as_array().unwrap().iter().map(|i| i["mimeType"].as_str().unwrap()).collect();
    assert_eq!(mimes[0], "image/jpeg");
    assert_eq!(mimes[2], "image/png");
    let bin_at = 20 + u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize + 8;
    let v = &j["bufferViews"][j["images"][0]["bufferView"].as_u64().unwrap() as usize];
    let (o, n) = (v["byteOffset"].as_u64().unwrap() as usize, v["byteLength"].as_u64().unwrap() as usize);
    let buf = decode(&glb[bin_at + o..bin_at + o + n]).2;
    // Light and dark wood both show.
    let reds: Vec<u8> = buf.chunks_exact(3).map(|p| p[0]).collect();
    let (lo, hi) = (*reds.iter().min().unwrap(), *reds.iter().max().unwrap());
    assert!(hi - lo > 40, "{lo}..{hi}");
    // Off when asked.
    let plain = json_of(&core::build_glb(&wood_box(r#","textures":false"#)).unwrap());
    assert!(plain.get("images").is_none());
}

#[test]
fn bad_patterns_are_refused() {
    let bad = |pattern: &str| {
        core::parse_scene(&format!(
            r##"{{"version":2,"materials":{{"m":{{"pattern":{pattern}}}}},"objects":[{{"name":"b","material":"m","shape":{{"op":"sphere","radius":1}}}}]}}"##
        ))
        .and_then(|s| core::material::Materials::from_scene(&s))
        .err()
        .map(|e| e.0)
        .unwrap_or_default()
    };
    assert!(bad(r#"{"kind":"marble"}"#).contains("wood, brushed"));
    assert!(bad(r#"{"kind":"wood","scale":0}"#).contains("scale"));
    assert!(bad(r#"{"kind":"wood","axis":[0,0,0]}"#).contains("axis"));
    assert!(bad(r#"{"kind":"rust","roughness2":2}"#).contains("roughness2"));
    assert!(!bad(r##"{"kind":"stone","color2":"#333333","bump":2,"seed":4}"##).contains("pattern"));
}

#[test]
fn an_object_can_ask_for_its_own_picture_size() {
    let s = core::parse_scene(
        r##"{"version":2,"settings":{"voxelSize":0.02,"textures":{"size":256}},
        "materials":{"oak":{"color":"#b07a45","pattern":{"kind":"wood"}}},
        "objects":[{"name":"a","material":"oak","shape":{"op":"box","size":[1,0.2,0.4]}},
                   {"name":"b","material":"oak","textureSize":128,"transform":{"translate":[2,0,0]},"shape":{"op":"box","size":[1,0.2,0.4]}}]}"##,
    )
    .unwrap();
    let glb = core::build_glb(&s).unwrap();
    let j = json_of(&glb);
    let bin_at = 20 + u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize + 8;
    let widths: Vec<u32> = (0..j["images"].as_array().unwrap().len())
        .map(|i| {
            let v = &j["bufferViews"][j["images"][i]["bufferView"].as_u64().unwrap() as usize];
            let (o, n) = (v["byteOffset"].as_u64().unwrap() as usize, v["byteLength"].as_u64().unwrap() as usize);
            decode(&glb[bin_at + o..bin_at + o + n]).0
        })
        .collect();
    assert_eq!(widths, vec![256, 256, 256, 128, 128, 128]);
    let e = core::parse_scene(r#"{"version":2,"objects":[{"name":"a","textureSize":9,"shape":{"op":"sphere","radius":1}}]}"#).unwrap_err();
    assert!(e.0.contains("textureSize"), "{}", e.0);
}

/// A pattern is placed in each basic shape's own frame, before it is turned:
/// a cylinder's own axis is y however it is turned, so wood grain follows
/// every leg of a chair. The exact field and the fast evaluator agree.
#[test]
fn patterns_sit_in_each_shapes_own_frame() {
    let scene = core::parse_scene(
        r##"{"version":2,"materials":{"steel":{"color":"#888888","metallic":1}},
        "objects":[{"name":"lens","transform":{"translate":[1,0,0]},"shape":{"op":"material","material":"steel","child":
          {"op":"transform","rotate":[90,0,0],"child":{"op":"cylinder","radius":0.2,"height":0.1}}}}]}"##,
    )
    .unwrap();
    let mats = core::Materials::from_scene(&scene).unwrap();
    let world = core::sdf::compile_world(&scene, &mats, None).unwrap();
    let tape = core::tape::Tape::compile(&world);
    let mut ev = core::tape::Evaluator::new(&tape);
    // A point on the front face (object space 0.1, 0.05, 0.05): in the
    // cylinder's own frame the turn is undone, so its z becomes its y.
    let p = glam::Vec3::new(1.1, 0.05, 0.05);
    let (a, b) = (world.sample(p).l, ev.sample(p).l);
    assert!((a - b).length() < 1e-5, "{a} {b}");
    assert!((a.x - 0.1).abs() < 1e-4 && (a.y.abs() - 0.05).abs() < 1e-4 && (a.z.abs() - 0.05).abs() < 1e-4, "{a}");
    assert!((a - glam::Vec3::new(0.1, 0.05, 0.05)).length() > 0.05, "the turn is undone: {a}");
}

/// The darkest value in any of the glb's color pictures.
fn darkest_color(glb: &[u8]) -> u8 {
    let j = json_of(glb);
    let bin_at = 20 + u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize + 8;
    let mut lo = 255;
    for m in j["materials"].as_array().unwrap() {
        let Some(t) = m["pbrMetallicRoughness"]["baseColorTexture"]["index"].as_u64() else { continue };
        let img = j["textures"][t as usize]["source"].as_u64().unwrap() as usize;
        let v = &j["bufferViews"][j["images"][img]["bufferView"].as_u64().unwrap() as usize];
        let (o, n) = (v["byteOffset"].as_u64().unwrap() as usize, v["byteLength"].as_u64().unwrap() as usize);
        let buf = decode(&glb[bin_at + o..bin_at + o + n]).2;
        lo = lo.min(*buf.iter().min().unwrap());
    }
    lo
}

/// Dirt baked on one object sees the objects next to it, like the preview:
/// grime gathers on a floor around a box standing on it.
#[test]
fn dirt_gathers_where_objects_meet() {
    let scene = |with_box: bool| {
        let other = if with_box {
            r#",{"name":"box","material":"clean","transform":{"translate":[0,0.1,0]},"shape":{"op":"box","size":[0.2,0.2,0.2]}}"#
        } else {
            ""
        };
        core::parse_scene(&format!(
            r##"{{"version":2,"settings":{{"voxelSize":0.01,"textures":{{"size":256}}}},
            "materials":{{"floor":{{"color":"#ffffff","roughness":0.8,"dirt":{{"color":"#000000","width":0.05,"amount":0.8}}}},
                          "clean":{{"color":"#ffffff"}}}},
            "objects":[{{"name":"floor","material":"floor","transform":{{"translate":[0,-0.02,0]}},"shape":{{"op":"box","size":[0.6,0.04,0.6]}}}}{other}]}}"##
        ))
        .unwrap()
    };
    let alone = darkest_color(&core::build_glb(&scene(false)).unwrap());
    let with_box = darkest_color(&core::build_glb(&scene(true)).unwrap());
    assert!(alone > 240, "a bare floor stays clean: {alone}");
    assert!(with_box < 150, "grime around the box: {with_box}");
}

#[test]
fn wear_style_options_are_read_and_checked() {
    let scene = |wear: &str| {
        core::parse_scene(&format!(
            r##"{{"version":2,"materials":{{"m":{{"color":"#aa3322","wear":{wear}}}}},"objects":[{{"name":"a","material":"m","shape":{{"op":"box","size":[0.1,0.1,0.1]}}}}]}}"##
        ))
        .and_then(|s| core::Materials::from_scene(&s).map(|m| m.list.iter().find_map(|i| i.wear.clone()).unwrap()))
    };
    let w = scene(r#"{"chips":0,"chipSize":0.02}"#).unwrap();
    assert_eq!((w.chips, w.chip_size), (0.0, 0.02));
    let d = scene(r#"{"width":0.004}"#).unwrap();
    assert!((d.chips - 1.0).abs() < 1e-6 && (d.chip_size - 0.006).abs() < 1e-6, "{d:?}");
    assert!(scene(r#"{"chips":2}"#).unwrap_err().0.contains("chips"));
    assert!(scene(r#"{"chipSize":0}"#).unwrap_err().0.contains("chipSize"));
}

/// `render --source glb` reads the file back and draws its pictures: the thin
/// white band, which lives only in the baked picture, shows across the blue box.
#[test]
fn the_glb_preview_draws_the_baked_pictures() {
    let scene = banded(r#","textures":{"size":256}"#);
    let opts = core::render::RenderOptions {
        size: 128,
        views: vec![core::render::View::Front],
        source: core::render::Source::Glb,
        labels: false,
        ..Default::default()
    };
    let png = core::render_png(&scene, &opts).unwrap();
    let (w, _, rgb) = decode(&png);
    let w = w as usize;
    let px = |x: usize, y: usize| {
        let i = (y * w + x) * 3;
        [rgb[i] as f32, rgb[i + 1] as f32, rgb[i + 2] as f32]
    };
    let blue = |p: [f32; 3]| p[2] > p[0] * 1.6;
    let column: Vec<[f32; 3]> = (0..128).map(|y| px(64, y)).collect();
    let top = column.iter().position(|p| blue(*p)).unwrap();
    let bottom = column.iter().rposition(|p| blue(*p)).unwrap();
    let band = column[top..bottom].iter().filter(|p| !blue(**p) && p[0] > 150.0).count();
    assert!(bottom - top > 80, "the blue box shows");
    assert!((2..12).contains(&band), "the white band shows as a thin stripe: {band} pixels");
    // With textures on, the mesh preview draws the file too: the band is too thin
    // for vertex colors alone, but it shows.
    let mesh = core::render_png(&scene, &core::render::RenderOptions { source: core::render::Source::Mesh, ..opts.clone() }).unwrap();
    assert_eq!(mesh, png, "the mesh preview draws the baked pictures");
    // The wireframe draws the bare triangles: no band.
    let wire = core::render_png(&scene, &core::render::RenderOptions { source: core::render::Source::Wireframe, ..opts.clone() }).unwrap();
    let (_, _, m) = decode(&wire);
    let white = (top..bottom).filter(|&y| { let i = (y * w + 64) * 3; m[i] > 150 && !blue([m[i] as f32, m[i + 1] as f32, m[i + 2] as f32]) }).count();
    assert!(white < band, "the wireframe shows no band: {white} pixels");
    // An unknown object is an error that names the objects there are.
    let e = core::render_png(&scene, &core::render::RenderOptions { focus: Some("nope".into()), ..opts }).err().unwrap().to_string();
    assert!(e.contains("no object named"), "{e}");
}

/// Triangles of at least `area` whose own material covers less than `share` of
/// them (by many spots spread over each), as (material, its share, middle).
fn misnamed_triangles(o: &core::BuiltObject, area: f32, share: f32) -> Vec<(u32, f32, glam::Vec3)> {
    const N: usize = 10;
    let e = &o.mesh;
    let mut probe = o.field.probe();
    let mut bad = Vec::new();
    for (t, &m) in e.indices.chunks_exact(3).zip(&e.triangle_materials()) {
        let p = |k: usize| glam::Vec3::from(e.positions[t[k] as usize]);
        if (p(1) - p(0)).cross(p(2) - p(0)).length() / 2.0 < area {
            continue;
        }
        let (mut on, mut all) = (0, 0);
        for i in 0..N {
            for j in 0..N - i {
                let (a, b) = ((i as f32 + 1.0 / 3.0) / N as f32, (j as f32 + 1.0 / 3.0) / N as f32);
                let q = p(0) * (1.0 - a - b) + p(1) * a + p(2) * b;
                all += 1;
                on += (probe.sample(q).m == m) as usize;
            }
        }
        if (on as f32) < share * all as f32 {
            bad.push((m, on as f32 / all as f32, (p(0) + p(1) + p(2)) / 3.0));
        }
    }
    bad
}

/// Corners of the preview's triangles of material `m` brighter than `limit`
/// in some channel (linear), as (corner, its color).
fn light_corners(o: &core::BuiltObject, m: u32, limit: f32) -> Vec<([f32; 3], [f32; 3])> {
    let (e, _) = o.shaded();
    e.indices
        .chunks_exact(3)
        .zip(&e.triangle_materials())
        .filter(|(_, &f)| f == m)
        .flat_map(|(t, _)| t.iter().copied())
        .filter(|&v| e.colors[v as usize].iter().any(|&c| c > limit))
        .map(|v| (e.positions[v as usize], e.colors[v as usize]))
        .collect()
}

#[test]
fn with_textures_a_triangle_takes_the_material_on_most_of_it() {
    // A ridged dark bowl with a gold holder over its front, all one union (a
    // helmet): with textures the mesh's triangles cross the holder's edge, and
    // one taking the gold of its middle streaked gold along the ridges.
    let ell = r#"{"op":"ellipsoid","radii":[0.118,0.11,0.132]}"#;
    let ridges = format!(
        r#"{{"op":"slice","normal":[0,-1,0],"offset":0.005,"child":{{"op":"intersect","children":[{{"op":"round","radius":0.0025,"child":{ell}}},
        {{"op":"radialRepeat","count":40,"child":{{"op":"transform","rotate":[90,0,0],"child":{{"op":"extrude","depth":4,"points":[[0,0],[2,-0.0283],[2,0],[2,0.0283]]}}}}}}]}}}}"#
    );
    let scene = core::parse_scene(&format!(
        r##"{{"version":2,"settings":{{"voxelSize":0.0018}},
        "materials":{{"lacquer":{{"color":"#141110","roughness":0.22,"dirt":{{"width":0.01,"amount":0.5}}}},"gold":{{"color":"#d4a640","metallic":1,"roughness":0.3}}}},
        "objects":[{{"name":"bowl","shape":{{"op":"union","children":[
            {{"op":"material","material":"lacquer","child":{{"op":"slice","normal":[0,-1,0],"offset":0,"child":{ell}}}}},
            {{"op":"material","material":"lacquer","child":{ridges}}},
            {{"op":"material","material":"gold","child":{{"op":"intersect","children":[{{"op":"round","radius":0.004,"child":{ell}}},
                {{"op":"transform","translate":[0,0.035,0.11],"child":{{"op":"box","size":[0.07,0.07,0.06]}}}}]}}}}]}}}}]}}"##
    ))
    .unwrap();
    let mats = core::material::Materials::from_scene(&scene).unwrap();
    let o = core::build_objects(&scene, &mats).unwrap().remove(0);
    // Triangles over about two cells: the big ones a wrong material shows on.
    // Not on the flat bottom: the holder ends on the same plane as the bowl
    // there, so either material is right.
    let mut bad = misnamed_triangles(&o, 6e-6, 0.3);
    bad.retain(|(_, _, c)| c.y > 0.002);
    assert!(bad.is_empty(), "{} triangles mostly of another material: {:?}", bad.len(), &bad[..bad.len().min(10)]);
    // The preview's lacquer triangles are dark at every corner: a corner on
    // the gold holder's edge colored them gold up the ridges. (Not on the
    // flat bottom: both parts are cut off there, either side is right.)
    let lacquer = mats.list.iter().position(|m| m.name == "lacquer").unwrap() as u32;
    let mut light = light_corners(&o, lacquer, 0.3);
    light.retain(|(p, _)| p[1] > 0.002);
    assert!(light.is_empty(), "{} lacquer corners colored like gold: {:?}", light.len(), &light[..light.len().min(10)]);
}

#[test]
fn with_textures_a_small_mark_does_not_color_a_whole_key_top() {
    // A dark key top with a small light letter in its middle (a typewriter):
    // the top is a few big triangles around the middle, and one whose middle
    // fell on the letter made the whole top look light.
    let scene = core::parse_scene(
        r##"{"version":2,"settings":{"voxelSize":0.0005,"textures":true},
        "materials":{"top":{"color":"#070708","roughness":0.22},"letter":{"color":"#f2eee2","roughness":0.3}},
        "objects":[{"name":"key","shape":{"op":"paint",
            "region":{"op":"material","material":"letter","child":{"op":"union","children":[
                {"op":"box","size":[0.0012,0.02,0.007]},{"op":"box","size":[0.006,0.02,0.0012]}]}},
            "child":{"op":"material","material":"top","child":{"op":"cylinder","radius":0.007,"height":0.004,"round":0.0008}}}}]}"##,
    )
    .unwrap();
    let mats = core::material::Materials::from_scene(&scene).unwrap();
    let o = core::build_objects(&scene, &mats).unwrap().remove(0);
    let bad = misnamed_triangles(&o, 0.0, 0.3);
    assert!(bad.is_empty(), "{} triangles mostly of another material: {:?}", bad.len(), &bad[..bad.len().min(10)]);
    // And the preview's dark triangles stay dark at every corner: one corner
    // on the letter lit up all the triangles around it.
    let top = mats.list.iter().position(|m| m.name == "top").unwrap() as u32;
    let light = light_corners(&o, top, 0.3);
    assert!(light.is_empty(), "{} dark corners colored like the letter: {:?}", light.len(), &light[..light.len().min(10)]);
}

/// How many picture pixels more than one triangle claims (two places of the
/// surface painted into one spot: one of them shows the other's colors).
fn shared_pixels(u: &core::uv::Unwrapped, size: u32) -> usize {
    use glam::Vec2;
    let s = size as usize;
    let mut count = vec![0u8; s * s];
    let px = |i: u32| Vec2::from(u.uvs[i as usize]) * size as f32;
    for t in u.mesh.indices.chunks_exact(3) {
        let (a, b, c) = (px(t[0]), px(t[1]), px(t[2]));
        let area = (b - a).perp_dot(c - a);
        if area.abs() < 1e-9 {
            continue;
        }
        let lo = a.min(b).min(c).floor().max(Vec2::ZERO);
        let hi = a.max(b).max(c).ceil().min(Vec2::splat(size as f32));
        for y in lo.y as usize..hi.y as usize {
            for x in lo.x as usize..hi.x as usize {
                let q = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                let w = [(b - q).perp_dot(c - q) / area, (c - q).perp_dot(a - q) / area, (a - q).perp_dot(b - q) / area];
                if w.iter().all(|&v| v > 1e-3) {
                    count[y * s + x] = count[y * s + x].saturating_add(1);
                }
            }
        }
    }
    count.iter().filter(|&&n| n > 1).count()
}

/// A balloon's shell, open at the bottom: its outside near the mouth and its
/// inside seen through the mouth both face down, so one patch could take both
/// and lay them over each other (the outside then showed the mouth's colors as
/// a fan of stripes). No pixel may belong to two places.
#[test]
fn patches_never_lie_over_themselves() {
    let scene = core::parse_scene(
        r##"{"version":2,"settings":{"voxelSize":0.05,"textures":{"size":2048}},
        "objects":[{"name":"b","shape":{"op":"subtract",
            "base":{"op":"color","color":"#c02020","child":{"op":"revolve","points":[[0,4.6],[1.6,4.6],[1.65,4.68],[2.6,5.8],[4.6,8.0],[6.6,10.8],[7.5,13.6],[7.35,16.0],[6.1,18.6],[3.7,20.6],[1.3,21.4],[0,21.5]]}},
            "cuts":[{"op":"transform","translate":[0,6.15,0],"child":{"op":"cone","bottomRadius":1.48,"topRadius":0.5,"height":3.2}}]
        }}]}"##,
    )
    .unwrap();
    let mats = core::material::Materials::from_scene(&scene).unwrap();
    let objs = core::build_objects(&scene, &mats).unwrap();
    let (shaded, _) = objs[0].shaded();
    let u = core::uv::unwrap(&shaded, 2048).unwrap();
    assert_eq!(shared_pixels(&u, 2048), 0, "{} patches", u.charts);
}

/// A big coarse part (a 6 m container at 6 cm voxels) with a sticker on it:
/// the automatic picture size follows the sticker's letters, not the coarse
/// voxels, so a stroke stays several pixels wide (at the part's own cell it
/// got 512 pixels, 4 cm each, and a letter's stroke on a rib vanished).
#[test]
fn a_sticker_on_a_coarse_part_gets_pixels_for_its_letters() {
    let scene = core::parse_scene(
        r##"{"version":2,"settings":{"voxelSize":0.06,"textures":true},
        "materials":{"ink":{"color":"#ffffff"}},
        "objects":[{"name":"c","shape":{"op":"paint",
            "child":{"op":"color","color":"#2f6b45","child":{"op":"box","size":[6,2.6,2.4]}},
            "region":{"op":"material","material":"ink","child":{"op":"sticker",
                "fills":[[[[-2,-0.3],[2,-0.3],[2,0.3],[-2,0.3]]]],"from":[0,0,6],"toward":[0,0,1.2]}}}}]}"##,
    )
    .unwrap();
    let report: Value = serde_json::from_str(&core::inspect_json(&scene).unwrap()).unwrap();
    let o = &report["objects"][0];
    assert_eq!(o["textureSize"], 1024, "{o}");
    let warnings = o["warnings"].as_array().unwrap();
    assert!(!warnings.iter().any(|w| w.as_str().unwrap().contains("sticker")), "{warnings:?}");
}

/// A groove sunk into a flat steel plate, seen face-on: the field preview
/// darkens it (ambient occlusion), and so must the exported file, or sunk
/// letters and bolt heads seen face-on wash out. The darkening rides in the
/// red of the metal/rough picture, named as glTF's occlusion picture.
#[test]
fn cracks_darken_in_the_export_as_in_the_field() {
    let doc = serde_json::json!({"version": 2, "settings": {"voxelSize": 0.002, "textures": true, "ground": false},
        "materials": {"steel": {"color": "#9da1a6", "metallic": 1, "roughness": 0.35}},
        "objects": [{"name": "plate", "material": "steel", "shape": {"op": "subtract",
            "base": {"op": "box", "size": [0.12, 0.12, 0.02]},
            "cuts": [{"op": "transform", "translate": [0, 0, 0.01], "child": {"op": "box", "size": [0.012, 0.08, 0.012]}}]}}]});
    let scene = core::parse_scene(&doc.to_string()).unwrap();
    let j = json_of(&core::build_glb(&scene).unwrap());
    assert!(j["materials"].as_array().unwrap().iter().all(|m| m.get("occlusionTexture").is_some()), "{}", j["materials"]);
    let opts = |source| core::RenderOptions { size: 120, views: vec![core::View::Front], labels: false, bloom: false, source, ..core::RenderOptions::default() };
    let field = core::compare::decode(&core::render_png(&scene, &opts(core::render::Source::Field)).unwrap()).unwrap();
    let glb = core::compare::decode(&core::render_png(&scene, &opts(core::render::Source::Glb)).unwrap()).unwrap();
    let lum = |p: &core::compare::Picture, x: usize, y: usize| p.rgb[y * p.w + x].iter().sum::<f32>() / 3.0;
    // The groove's floor (middle) against the open face beside it.
    let (fg, fo) = (lum(&field, 60, 60), lum(&field, 80, 60));
    let (gg, go) = (lum(&glb, 60, 60), lum(&glb, 80, 60));
    assert!(fg < fo - 0.05, "the field darkens the groove: {fg} vs {fo}");
    assert!(gg < go - 0.05, "so does the export: {gg} vs {go} (field {fg} vs {fo})");
    assert!((gg - fg).abs() < 0.06, "about as much: {gg} vs {fg}");
}

/// Books in a row, each red leather with light pages inside that reach no
/// outside face, under a tight `maxTriangles`: the budget bends the mesh
/// several cells off the shape. The bake must still find the real surface
/// (it slid at most 1.5 cells, read the pages inside, and light wedges showed
/// on the leather): no baked pixel is page-light.
#[test]
fn a_tight_triangle_budget_does_not_bake_the_inside() {
    let books: Vec<Value> = (0..8)
        .map(|i| {
            let x = -0.14 + i as f32 * 0.04;
            serde_json::json!({"op": "transform", "translate": [x, 0.12, 0], "rotate": [0, 0, (i as f32 * 7.0) % 9.0 - 4.0], "child":
                {"op": "paint",
                 "child": {"op": "color", "color": "#8a1010", "child": {"op": "box", "size": [0.03, 0.24, 0.18]}},
                 "region": {"op": "color", "color": "#f0e8d0", "child": {"op": "box", "size": [0.02, 0.23, 0.17]}}}})
        })
        .collect();
    let doc = serde_json::json!({"version": 2, "settings": {"voxelSize": 0.004, "textures": {"size": 512}},
        "objects": [{"name": "row", "maxTriangles": 300, "shape": {"op": "union", "children": books}}]});
    let scene = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&scene).unwrap();
    let o = core::build_objects(&scene, &mats).unwrap().remove(0);
    let (shaded, _) = o.shaded();
    let u = core::uv::unwrap(&shaded, 512).unwrap();
    let baked = core::bake::bake(&u, &o.field, &mats, 512, glam::Mat4::IDENTITY, None, None, 0.0);
    let light = baked.base.chunks_exact(3).filter(|c| c[1] > 150).count();
    assert!(light == 0, "{light} page-light pixels on the leather ({} triangles)", o.mesh.triangle_count());
}

/// Hundreds of tiny blobs (a bonsai's needle clusters): thousands of small
/// patches. A picture size asked for is kept: the patches are packed tight
/// (one empty pixel around each) instead of the picture being doubled (four
/// times the pixels to paint and store). They still never overlap.
#[test]
fn an_asked_picture_size_is_kept_for_many_tiny_patches() {
    let doc = serde_json::json!({"version": 2,
        "materials": {"leaf": {"color": "#2d5a26", "layers": [{"name": "tips", "color": "#7aa33f", "mask": {"kind": "noise", "scale": 0.02}}]}},
        "objects": [{"name": "pad", "material": "leaf", "voxelSize": 0.002, "textureSize": 256,
            "shape": {"op": "repeat", "spacing": [0.012, 0.012, 0.012], "count": [20, 1, 20],
                "child": {"op": "sphere", "radius": 0.004}}}]});
    let scene = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&scene).unwrap();
    let o = core::build_objects(&scene, &mats).unwrap().remove(0);
    let (shaded, _) = o.shaded();
    // Too many patches for the usual room around each.
    assert!(core::uv::unwrap(&shaded, 256).is_none(), "the test needs more patches");
    let u = core::uv::unwrap_tight(&shaded, 256).expect("tight packing fits");
    assert_eq!(u.padding, 1.0);
    assert!(u.patch_pixels >= 2.0, "{} pixels across", u.patch_pixels);
    assert_eq!(shared_pixels(&u, 256), 0);
    // The file's pictures keep the size asked for.
    let glb = core::build_glb(&scene).unwrap();
    let j = json_of(&glb);
    let bin_at = 20 + u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize + 8;
    for img in j["images"].as_array().unwrap() {
        let v = &j["bufferViews"][img["bufferView"].as_u64().unwrap() as usize];
        let (o, n) = (v["byteOffset"].as_u64().unwrap() as usize, v["byteLength"].as_u64().unwrap() as usize);
        let (w, h, _) = decode(&glb[bin_at + o..bin_at + o + n]);
        assert_eq!((w, h), (256, 256));
    }
}
