//! Shapes from mesh files (`meshShape`): the signed distance against exact
//! shapes, a steady sign with a hole, the same bytes every time, the file's
//! colors carried through a remesh, files kept by what they hold, errors and
//! the inspect report.

use codeto3d_core as core;
use core::render::{RenderOptions, Source, View};
use glam::Vec3;
use serde_json::{json, Value};

/// A minimal .glb: one node named `name` with one triangle mesh; with `uvs`
/// and `png`, a material whose base color is that picture.
fn glb(name: &str, positions: &[Vec3], uvs: Option<&[[f32; 2]]>, tris: &[[u32; 3]], png: Option<&[u8]>) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut add = |bytes: &[u8], bin: &mut Vec<u8>| {
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        views.push(json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len() }));
        bin.extend_from_slice(bytes);
        views.len() - 1
    };
    let pos: Vec<u8> = positions.iter().flat_map(|p| p.to_array()).flat_map(f32::to_le_bytes).collect();
    let ind: Vec<u8> = tris.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
    let vp = add(&pos, &mut bin);
    let vi = add(&ind, &mut bin);
    let (lo, hi) = positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
    let mut accessors = vec![
        json!({ "bufferView": vp, "componentType": 5126, "count": positions.len(), "type": "VEC3", "min": lo.to_array(), "max": hi.to_array() }),
        json!({ "bufferView": vi, "componentType": 5125, "count": tris.len() * 3, "type": "SCALAR" }),
    ];
    let mut attributes = json!({ "POSITION": 0 });
    let mut doc = json!({ "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "name": name, "mesh": 0 }] });
    let mut prim = json!({ "indices": 1 });
    if let (Some(uv), Some(png)) = (uvs, png) {
        let b: Vec<u8> = uv.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let vu = add(&b, &mut bin);
        accessors.push(json!({ "bufferView": vu, "componentType": 5126, "count": uv.len(), "type": "VEC2" }));
        attributes["TEXCOORD_0"] = json!(2);
        let vimg = add(png, &mut bin);
        doc["images"] = json!([{ "bufferView": vimg, "mimeType": "image/png" }]);
        doc["textures"] = json!([{ "source": 0 }]);
        doc["materials"] = json!([{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 }, "metallicFactor": 0, "roughnessFactor": 0.7 } }]);
        prim["material"] = json!(0);
    }
    prim["attributes"] = attributes;
    doc["meshes"] = json!([{ "primitives": [prim] }]);
    doc["accessors"] = json!(accessors);
    doc["bufferViews"] = json!(views);
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    doc["buffers"] = json!([{ "byteLength": bin.len() }]);
    let mut text = doc.to_string().into_bytes();
    while text.len() % 4 != 0 {
        text.push(b' ');
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&((12 + 8 + text.len() + 8 + bin.len()) as u32).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&text);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

/// A box `half` on each side of the origin, four corners per face (so each
/// face has its own picture coordinates, as exported models do): faces facing
/// +X read the left (red) half of a 2 x 1 picture, the others the right (blue).
fn box_mesh(half: f32, skip: Option<usize>) -> (Vec<Vec3>, Vec<[f32; 2]>, Vec<[u32; 3]>) {
    let (mut p, mut uv, mut t) = (Vec::new(), Vec::new(), Vec::new());
    let e = [Vec3::X, Vec3::Y, Vec3::Z];
    for a in 0..3 {
        for s in [1.0f32, -1.0] {
            let n = e[a] * s;
            let (mut u, mut v) = (e[(a + 1) % 3], e[(a + 2) % 3]);
            if s < 0.0 {
                std::mem::swap(&mut u, &mut v);
            }
            let c = n * half;
            let b = p.len() as u32;
            for (du, dv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                p.push(c + u * (du * half) + v * (dv * half));
                uv.push(if a == 0 && s > 0.0 { [0.25, 0.5] } else { [0.75, 0.5] });
            }
            t.push([b, b + 1, b + 2]);
            t.push([b, b + 2, b + 3]);
        }
    }
    if let Some(k) = skip {
        t.remove(k);
    }
    (p, uv, t)
}

fn red_blue_png() -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, 2, 1);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&[230, 20, 20, 20, 40, 230]).unwrap();
    }
    out
}

fn b64(b: &[u8]) -> String {
    core::picture::base64_encode(b)
}

/// A scene of one object made of the mesh file `bytes`, with `shape` around the
/// `meshShape` node (`{}` in it) and extra settings.
fn scene_with(bytes: &[u8], shape: Value, settings: Value) -> core::Scene {
    let doc = json!({
        "version": 2,
        "settings": settings,
        "meshes": { "m": { "name": "test.glb", "data": b64(bytes) } },
        "objects": [{ "name": "thing", "shape": shape }]
    });
    core::parse_scene(&doc.to_string()).unwrap()
}

fn box_sdf(p: Vec3, half: f32) -> f32 {
    let q = p.abs() - Vec3::splat(half);
    q.max(Vec3::ZERO).length() + q.max_element().min(0.0)
}

fn source(bytes: &[u8], node: Option<&str>) -> std::sync::Arc<core::source::MeshSource> {
    let text = b64(bytes);
    core::source::load(&core::source::digest(&text), "test.glb", bytes, node).unwrap()
}

#[test]
fn a_closed_box_gives_the_exact_signed_distance() {
    let (p, _, t) = box_mesh(0.5, None);
    let src = source(&glb("box", &p, None, &t, None), None);
    assert!(src.closed(), "a box welded by position is closed");
    let mut s = 7u64;
    let mut r = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 40) as f32 / (1u64 << 24) as f32
    };
    for _ in 0..4000 {
        let q = Vec3::new(r(), r(), r()) * 2.4 - Vec3::splat(1.2);
        let (got, want) = (src.dist(q), box_sdf(q, 0.5));
        assert!((got - want).abs() < 1e-4, "at {q}: {got} vs {want}");
    }
    // The fast sign (lattice and crossings) agrees with the full sum.
    for _ in 0..2000 {
        let q = Vec3::new(r(), r(), r()) * 1.2 - Vec3::splat(0.6);
        assert_eq!(src.winding_fast(q) > 0.5, src.winding(q) > 0.5, "at {q}");
    }
}

#[test]
fn a_sphere_exported_by_the_engine_comes_back_within_its_tolerance() {
    let doc = json!({ "version": 2, "settings": { "voxelSize": 0.02 },
        "objects": [{ "name": "ball", "shape": { "op": "sphere", "radius": 0.5 } }] });
    let bytes = core::build_glb(&core::parse_scene(&doc.to_string()).unwrap()).unwrap();
    let src = source(&bytes, None);
    assert!(src.closed());
    for i in 0..2000 {
        let a = i as f32 * 2.399;
        let z = 1.0 - 2.0 * (i as f32 + 0.5) / 2000.0;
        let dir = Vec3::new((1.0 - z * z).sqrt() * a.cos(), z, (1.0 - z * z).sqrt() * a.sin());
        for rad in [0.1, 0.4, 0.49, 0.51, 0.6, 1.5] {
            let q = dir * rad;
            let (got, want) = (src.dist(q), rad - 0.5);
            // Simplified to a quarter voxel (5 mm), plus the flat facets between corners.
            assert!((got - want).abs() < 0.008, "at {q}: {got} vs {want}");
        }
    }
}

#[test]
fn a_box_with_a_hole_keeps_its_sign_and_meshes_closed() {
    // One of the two triangles of the top face is missing.
    let (p, _, t) = box_mesh(0.5, Some(2));
    let bytes = glb("open", &p, None, &t, None);
    let src = source(&bytes, None);
    assert!(!src.closed());
    assert_eq!(src.open_edges, 3);
    for q in [Vec3::ZERO, Vec3::new(0.3, 0.3, 0.3), Vec3::new(-0.2, 0.35, 0.1), Vec3::new(0.0, -0.45, 0.0)] {
        assert!(src.dist(q) < 0.0, "inside at {q}");
    }
    for q in [Vec3::new(0.0, 0.7, 0.0), Vec3::new(0.2, 0.55, -0.2), Vec3::new(0.0, 0.0, 0.8), Vec3::splat(2.0)] {
        assert!(src.dist(q) > 0.0, "outside at {q}");
    }
    let s = scene_with(&bytes, json!({ "op": "meshShape", "file": "m" }), json!({ "voxelSize": 0.04 }));
    let report: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let o = &report["objects"][0];
    assert_eq!(o["openEdges"], json!(0), "{o}");
    assert_eq!(o["nonManifoldEdges"], json!(0), "{o}");
    assert_eq!(o["pieces"], json!(1), "{o}");
    let vol = o["volume"].as_f64().unwrap();
    assert!((vol - 1.0).abs() < 0.05, "the hole is closed over: volume {vol}");
    let files = &report["meshFiles"][0];
    assert_eq!(files["closed"], json!(false));
    assert_eq!(files["openEdges"], json!(3));
    assert!(files["warnings"][0].as_str().unwrap().contains("not closed"), "{files}");
    let warned = o["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("is not closed"));
    assert!(warned, "the object says so too: {o}");
}

#[test]
fn booleans_and_blends_work_and_bytes_repeat() {
    let (p, _, t) = box_mesh(0.5, None);
    let bytes = glb("box", &p, None, &t, None);
    let shape = json!({ "op": "subtract",
        "base": { "op": "union", "smooth": 0.05, "children": [
            { "op": "meshShape", "file": "m" },
            { "op": "transform", "translate": [0, 0.5, 0], "child": { "op": "sphere", "radius": 0.25 } } ] },
        "cuts": [{ "op": "transform", "translate": [0.5, 0, 0], "child": { "op": "sphere", "radius": 0.2 } }] });
    let s = scene_with(&bytes, shape, json!({ "voxelSize": 0.03 }));
    let world = core::sdf::compile_world(&s, &core::material::Materials::from_scene(&s).unwrap(), None).unwrap();
    assert!(world.dist(Vec3::new(0.0, 0.7, 0.0)) < 0.0, "the sphere on top is added");
    assert!(world.dist(Vec3::new(0.45, 0.0, 0.0)) > 0.0, "the cut takes the side away");
    assert!(world.dist(Vec3::new(-0.3, 0.0, 0.0)) < 0.0);
    std::env::set_var("CODETO3D_NO_CACHE", "1");
    let a = core::build_glb(&s).unwrap();
    let b = core::build_glb(&s).unwrap();
    assert!(a == b, "the same bytes every time");
}

#[test]
fn the_files_colors_come_through_a_remesh() {
    let (p, uv, t) = box_mesh(0.5, None);
    let bytes = glb("box", &p, Some(&uv), &t, Some(&red_blue_png()));
    let s = scene_with(&bytes, json!({ "op": "meshShape", "file": "m" }), json!({ "voxelSize": 0.05 }));
    // Textures turn on by themselves, and the file's picture goes into them.
    let out = core::build_glb(&s).unwrap();
    let opts = |v: View| RenderOptions { size: 128, views: vec![v], source: Source::Glb, labels: false, bloom: false, ..RenderOptions::default() };
    let mid = |png: &[u8]| {
        let pic = core::compare::decode(png).unwrap();
        let c = pic.rgb[(pic.h / 2) * pic.w + pic.w / 2];
        Vec3::from(c)
    };
    let right = mid(&core::render_glb_file_png(&out, &opts(View::Right)).unwrap());
    let left = mid(&core::render_glb_file_png(&out, &opts(View::Left)).unwrap());
    assert!(right.x > right.z * 2.0, "the +X face is red: {right}");
    assert!(left.z > left.x * 2.0, "the -X face is blue: {left}");
    // The exact-shape preview reads the file's look too.
    let field = mid(&core::render_png(&s, &RenderOptions { source: Source::Field, ..opts(View::Right) }).unwrap());
    assert!(field.x > field.z * 2.0, "field preview: {field}");
    // Without its look, the plain color.
    let plain = scene_with(&bytes, json!({ "op": "color", "color": "#20e020", "child": { "op": "meshShape", "file": "m", "look": false } }), json!({ "voxelSize": 0.05 }));
    let g = mid(&core::render_png(&plain, &RenderOptions { source: Source::Field, ..opts(View::Right) }).unwrap());
    assert!(g.y > g.x * 2.0, "{g}");
    // Paint with its own material wins over the file's look.
    let painted = json!({ "version": 2, "settings": { "voxelSize": 0.05 }, "materials": { "white": { "color": "#f0f0f0" } },
        "meshes": { "m": { "data": b64(&bytes) } },
        "objects": [{ "name": "thing", "shape": { "op": "paint", "child": { "op": "meshShape", "file": "m" },
            "region": { "op": "material", "material": "white", "child": { "op": "box", "size": [2, 2, 2] } } } }] });
    let painted = core::parse_scene(&painted.to_string()).unwrap();
    let w = mid(&core::render_png(&painted, &RenderOptions { source: Source::Field, ..opts(View::Right) }).unwrap());
    assert!(w.z > 0.6 && w.x > 0.6, "painted white: {w}");
}

#[test]
fn a_file_is_kept_by_what_it_holds() {
    let (p, _, t) = box_mesh(0.5, None);
    let a = glb("box", &p, None, &t, None);
    let (p2, _, t2) = box_mesh(0.4, None);
    let b = glb("box", &p2, None, &t2, None);
    let sa = scene_with(&a, json!({ "op": "meshShape", "file": "m" }), json!({}));
    let sb = scene_with(&b, json!({ "op": "meshShape", "file": "m" }), json!({}));
    // Same name in the model, different bytes: different ids, and the shapes
    // (whose text keys what is kept) name them.
    let (ka, kb) = (sa.meshes.keys().next().unwrap().clone(), sb.meshes.keys().next().unwrap().clone());
    assert_ne!(ka, kb);
    assert!(ka.starts_with("mesh:"));
    let text = serde_json::to_string(&sa.objects[0]).unwrap();
    assert!(text.contains(&ka), "{text}");
    // The same bytes: the same id, and one source made per run.
    let sa2 = scene_with(&a, json!({ "op": "meshShape", "file": "m" }), json!({}));
    assert_eq!(sa2.meshes.keys().next(), Some(&ka));
    let one = source(&a, None);
    let two = source(&a, None);
    assert!(std::sync::Arc::ptr_eq(&one, &two));
}

#[test]
fn errors_say_what_is_wrong() {
    let err = |bytes: &[u8], shape: Value| -> String {
        let doc = json!({ "version": 2, "settings": { "voxelSize": 0.05 },
            "meshes": { "m": { "name": "test.glb", "data": b64(bytes) } },
            "objects": [{ "name": "thing", "shape": shape }] });
        match core::parse_scene(&doc.to_string()).and_then(|s| core::inspect_json(&s)) {
            Ok(_) => panic!("expected an error"),
            Err(e) => e.0,
        }
    };
    let (p, _, t) = box_mesh(0.5, None);
    let good = glb("crate", &p, None, &t, None);
    let e = err(&good, json!({ "op": "meshShape", "file": "m", "node": "barrel" }));
    assert!(e.contains("no node named \"barrel\"") && e.contains("crate"), "{e}");
    let e = err(b"not a glb at all", json!({ "op": "meshShape", "file": "m" }));
    assert!(e.contains("test.glb") && e.contains("not a .glb"), "{e}");
    let empty = glb("empty", &[Vec3::ZERO, Vec3::X, Vec3::Y], None, &[[0, 0, 1]], None);
    let e = err(&empty, json!({ "op": "meshShape", "file": "m" }));
    assert!(e.contains("no triangles"), "{e}");
    let e = err(&good, json!({ "op": "meshShape", "file": "nope" }));
    assert!(e.contains("no mesh file \"nope\""), "{e}");
    // A node by name works.
    let s = scene_with(&good, json!({ "op": "meshShape", "file": "m", "node": "crate" }), json!({ "voxelSize": 0.05 }));
    assert!(core::inspect_json(&s).is_ok());
}

/// The color at (fx, fy) of a picture (0..1 across and down).
fn pixel(png: &[u8], fx: f32, fy: f32) -> Vec3 {
    let pic = core::compare::decode(png).unwrap();
    let (x, y) = (((pic.w as f32 * fx) as usize).min(pic.w - 1), ((pic.h as f32 * fy) as usize).min(pic.h - 1));
    Vec3::from(pic.rgb[y * pic.w + x])
}

#[test]
fn the_files_look_stays_on_the_surface_the_file_owns() {
    let (p, uv, t) = box_mesh(0.5, None);
    let bytes = glb("box", &p, Some(&uv), &t, Some(&red_blue_png()));
    let green = |child: Value| json!({ "op": "color", "color": "#20e020", "child": child });
    let file = json!({ "op": "meshShape", "file": "m" });
    let opts = |source| RenderOptions { size: 128, views: vec![View::Right], source, labels: false, bloom: false, ..RenderOptions::default() };
    let greenish = |c: Vec3| c.y > c.x * 1.5 && c.y > c.z * 1.5;
    let reddish = |c: Vec3| c.x > c.z * 2.0 && c.x > c.y * 1.5;
    // A cut into the red face: its walls are the cut's (the plain color, as a
    // cut into any shape shows the base's own material), the face around it stays red.
    let cut = scene_with(&bytes, green(json!({ "op": "subtract", "base": file,
        "cuts": [{ "op": "transform", "translate": [0.5, 0, 0], "child": { "op": "sphere", "radius": 0.3 } }] })), json!({ "voxelSize": 0.03 }));
    let glb_out = core::build_glb(&cut).unwrap();
    for (name, png) in [("field", core::render_png(&cut, &opts(Source::Field)).unwrap()),
        ("baked", core::render_glb_file_png(&glb_out, &opts(Source::Glb)).unwrap())] {
        let wall = pixel(&png, 0.5, 0.5);
        assert!(greenish(wall), "{name}: the cut's wall shows the plain color, not the file's look: {wall}");
        let face = pixel(&png, 0.5, 0.2);
        assert!(reddish(face), "{name}: the face around the cut keeps the file's look: {face}");
    }
    // A ball blended onto the red face: the ball's own surface is its own color.
    let blend = scene_with(&bytes, json!({ "op": "union", "smooth": 0.05, "children": [file,
        { "op": "transform", "translate": [0.5, 0, 0], "child": green(json!({ "op": "sphere", "radius": 0.2 })) }] }), json!({ "voxelSize": 0.03 }));
    let ball = pixel(&core::render_png(&blend, &opts(Source::Field)).unwrap(), 0.5, 0.5);
    assert!(greenish(ball), "the blended ball is green: {ball}");
    // lookOff: no look inside the region (the top half of the box), the plain color there.
    let off = scene_with(&bytes, green(json!({ "op": "meshShape", "file": "m", "lookOffFade": 0.01,
        "lookOff": { "op": "transform", "translate": [0, 0.5, 0], "child": { "op": "box", "size": [2, 1, 2] } } })), json!({ "voxelSize": 0.03 }));
    let png = core::render_png(&off, &opts(Source::Field)).unwrap();
    let (top, bottom) = (pixel(&png, 0.5, 0.35), pixel(&png, 0.5, 0.65));
    assert!(greenish(top), "lookOff: plain on top: {top}");
    assert!(reddish(bottom), "the look stays below: {bottom}");
}

#[test]
fn look_options_are_checked() {
    let (p, _, t) = box_mesh(0.5, None);
    let bytes = glb("box", &p, None, &t, None);
    for shape in [json!({ "op": "meshShape", "file": "m", "lookBlend": -1 }), json!({ "op": "meshShape", "file": "m", "lookOffFade": -0.1,
        "lookOff": { "op": "sphere", "radius": 0.1 } })] {
        let doc = json!({ "version": 2, "meshes": { "m": { "name": "test.glb", "data": b64(&bytes) } }, "objects": [{ "name": "thing", "shape": shape }] });
        let r = core::parse_scene(&doc.to_string()).and_then(|s| core::inspect_json(&s));
        assert!(r.is_err(), "{shape}");
    }
}

#[test]
fn a_feathered_paint_fades_its_whole_look_in_the_field_and_the_bake() {
    // A white ball painted red over x > 0, with a 5 cm soft edge.
    let doc = |paint: Value| json!({ "version": 2, "settings": { "voxelSize": 0.01 },
        "materials": { "white": { "color": "#f0f0f0", "roughness": 0.9 }, "red": { "color": "#e01010", "roughness": 0.2, "metallic": 0.5 } },
        "objects": [{ "name": "ball", "material": "white", "shape": paint }] });
    let paint = |extra: Value| {
        let mut p = json!({ "op": "paint", "child": { "op": "sphere", "radius": 0.3 },
            "region": { "op": "material", "material": "red", "child": { "op": "transform", "translate": [0.5, 0, 0], "child": { "op": "box", "size": [1, 2, 2] } } } });
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };
    let s = core::parse_scene(&doc(paint(json!({ "feather": 0.05 }))).to_string()).unwrap();
    let world = core::sdf::compile_world(&s, &core::material::Materials::from_scene(&s).unwrap(), None).unwrap();
    let red = |x: f32| {
        let c = world.sample(Vec3::new(x, (0.09f32 - x * x).max(0.0).sqrt(), 0.0)).c;
        c.x - c.z
    };
    // Inside: red; 2.5 cm out: part way; 6 cm out: white.
    assert!(red(0.05) > 0.5, "inside: {}", red(0.05));
    let half = red(-0.025);
    assert!(half > 0.1 && half < red(0.05) - 0.1, "in the soft edge: {half}");
    assert!(red(-0.06).abs() < 0.02, "past the edge: {}", red(-0.06));
    // The same in the baked textures (front view: x runs left to right).
    let opts = |source| RenderOptions { size: 160, views: vec![View::Front], source, labels: false, bloom: false, ..RenderOptions::default() };
    let glb_out = core::build_glb(&s).unwrap();
    let field = core::render_png(&s, &opts(Source::Field)).unwrap();
    let baked = core::render_glb_file_png(&glb_out, &opts(Source::Glb)).unwrap();
    for (name, png) in [("field", &field), ("baked", &baked)] {
        let row: Vec<f32> = (0..9).map(|i| {
            let c = pixel(png, 0.35 + i as f32 * 0.0375, 0.5);
            c.x - c.z
        }).collect();
        assert!(row[0] < 0.1 && row[8] > 0.3, "{name}: white on the left, red on the right: {row:?}");
        let mid = row.iter().filter(|r| **r > row[0] + 0.05 && **r < row[8] - 0.05).count();
        assert!(mid >= 1, "{name}: a soft edge between them: {row:?}");
    }
    // Blend and feather together: an error.
    let both = core::parse_scene(&doc(paint(json!({ "feather": 0.05, "blend": 0.02 }))).to_string()).and_then(|s| core::inspect_json(&s));
    match both {
        Ok(_) => panic!("blend with feather should be an error"),
        Err(e) => assert!(e.0.contains("feather"), "{}", e.0),
    }
}

#[test]
fn the_files_look_follows_a_warp() {
    // The red +X face pushed 58 cm toward -X (a move brush over the whole box):
    // it now lies where the blue -X face was closest. Read at the nearest point
    // of the file it would turn blue; read where it came from, it stays red.
    let (p, uv, t) = box_mesh(0.5, None);
    let bytes = glb("box", &p, Some(&uv), &t, Some(&red_blue_png()));
    let green = |child: Value| json!({ "op": "color", "color": "#20e020", "child": child });
    let file = json!({ "op": "meshShape", "file": "m" });
    let opts = |source, view| RenderOptions { size: 128, views: vec![view], source, labels: false, bloom: false, ..RenderOptions::default() };
    let reddish = |c: Vec3| c.x > c.z * 2.0 && c.x > c.y * 1.5;
    let moved = scene_with(&bytes, green(json!({ "op": "warp", "child": file,
        "brushes": [{ "kind": "move", "at": [0, 0, 0], "radius": 3, "by": [-0.6, 0, 0] }] })), json!({ "voxelSize": 0.03 }));
    let s = core::sdf::compile_world(&moved, &core::material::Materials::from_scene(&moved).unwrap(), None).unwrap();
    assert!(s.dist(Vec3::new(-0.078, 0.0, 0.0)).abs() < 0.01, "the red face moved to x = -0.08: {}", s.dist(Vec3::new(-0.078, 0.0, 0.0)));
    let glb_out = core::build_glb(&moved).unwrap();
    for (name, png) in [("field", core::render_png(&moved, &opts(Source::Field, View::Right)).unwrap()),
        ("baked", core::render_glb_file_png(&glb_out, &opts(Source::Glb, View::Right)).unwrap())] {
        let face = pixel(&png, 0.5, 0.5);
        assert!(reddish(face), "{name}: the moved +X face keeps its red: {face}");
    }
    // A swell on the red face: the swollen surface is still the file's own
    // (it does not fall back to the plain green), and keeps its red.
    let swollen = scene_with(&bytes, green(json!({ "op": "warp", "child": file,
        "brushes": [{ "kind": "swell", "at": [0.5, 0, 0], "radius": 0.45, "by": 0.12 }] })), json!({ "voxelSize": 0.03 }));
    let s = core::sdf::compile_world(&swollen, &core::material::Materials::from_scene(&swollen).unwrap(), None).unwrap();
    assert!(s.dist(Vec3::new(0.6, 0.0, 0.0)) < -0.005, "the face swelled out past 0.6");
    let glb_out = core::build_glb(&swollen).unwrap();
    for (name, png) in [("field", core::render_png(&swollen, &opts(Source::Field, View::Front)).unwrap()),
        ("baked", core::render_glb_file_png(&glb_out, &opts(Source::Glb, View::Front)).unwrap())] {
        // Seen from the front, the bulge stands out on the right of the box.
        let side = pixel(&png, 0.86, 0.5);
        assert!(reddish(side), "{name}: the swollen side is red: {side}");
    }
}
