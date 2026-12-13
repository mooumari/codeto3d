//! Pictures on surfaces (`picture` nodes), guide pictures, and laying pictures
//! made from the guide views back onto the model.

use codeto3d_core as core;
use core::pattern::Finish;
use core::picture::{base64_encode, Pictures};
use glam::{Mat4, Vec3};
use serde_json::{json, Value};

/// A square PNG, `n` x `n`, colored by `f(x, y) -> [r, g, b, a]`.
fn png(n: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> String {
    let (mut rgb, mut a) = (Vec::new(), Vec::new());
    for y in 0..n {
        for x in 0..n {
            let c = f(x, y);
            rgb.extend_from_slice(&c[..3]);
            a.push(c[3]);
        }
    }
    base64_encode(&core::bake::png_rgba(&rgb, &a, n))
}

fn parse(v: Value) -> core::Scene {
    core::parse_scene(&v.to_string()).unwrap()
}

const GRAY: Vec3 = Vec3::splat(0.5);

/// The color at world point `p` facing `n` with the scene's pictures laid on gray.
fn color_at(scene: &core::Scene, pts: &[(Vec3, Vec3)]) -> Vec<Vec3> {
    let mats = core::Materials::from_scene(scene).unwrap();
    let world = core::sdf::compile_world(scene, &mats, None).unwrap();
    let pics = Pictures::collect([(Mat4::IDENTITY, &world)]).expect("the scene has pictures");
    let mut pr = pics.probe();
    pts.iter()
        .map(|&(p, n)| {
            let m = world.sample(p - n * 1e-4).m;
            pr.apply(p, n.normalize(), m, 0.002, Finish { color: GRAY, roughness: 0.5, metallic: 0.0 }).color
        })
        .collect()
}

fn red_view(from: [f32; 3], toward: [f32; 3], width: f32) -> Value {
    json!({ "image": "red", "from": from, "toward": toward, "width": width })
}

fn is_red(c: Vec3) -> bool {
    c.x > 0.9 && c.y < 0.05 && c.z < 0.05
}

fn is_gray(c: Vec3) -> bool {
    (c - GRAY).abs().max_element() < 1e-4
}

#[test]
fn a_picture_shows_only_on_surfaces_facing_the_projector() {
    let scene = parse(json!({
        "version": 2,
        "images": { "red": png(8, |_, _| [255, 0, 0, 255]) },
        "objects": [{ "name": "ball", "shape": {
            "op": "picture", "views": [red_view([0.0, 0.0, 3.0], [0.0, 0.0, 0.0], 2.0)],
            "child": { "op": "sphere", "radius": 0.5 } } }]
    }));
    let on = |deg: f32| {
        let a = deg.to_radians();
        let n = Vec3::new(a.sin(), 0.0, a.cos());
        (n * 0.5, n)
    };
    let c = color_at(&scene, &[on(0.0), on(30.0), on(70.0), on(85.0), on(90.0), on(120.0), on(180.0)]);
    assert!(is_red(c[0]) && is_red(c[1]), "facing the projector: {:?} {:?}", c[0], c[1]);
    // Fading near the default fade angle (80°), then gone; never on the back.
    assert!(!is_red(c[2]) && !is_gray(c[2]), "at 70° it fades: {:?}", c[2]);
    for (k, deg) in [(3, 85), (4, 90), (5, 120), (6, 180)] {
        assert!(is_gray(c[k]), "at {deg}° the surface keeps its color: {:?}", c[k]);
    }
}

#[test]
fn what_stands_in_front_keeps_the_picture_off_what_is_behind_it() {
    // A wall with a picture, and a post in front of it (not painted).
    let scene = parse(json!({
        "version": 2,
        "images": { "red": png(8, |_, _| [255, 0, 0, 255]) },
        "objects": [{ "name": "wall", "shape": { "op": "union", "children": [
            { "op": "picture", "views": [red_view([0.0, 0.0, 2.0], [0.0, 0.0, 0.0], 2.0)],
              "child": { "op": "box", "size": [2.0, 2.0, 0.1] } },
            { "op": "transform", "translate": [0.0, 0.0, 0.5], "child": { "op": "box", "size": [0.2, 0.2, 0.2] } }
        ] } }]
    }));
    let c = color_at(&scene, &[
        (Vec3::new(0.6, 0.3, 0.05), Vec3::Z), // the wall, in the open
        (Vec3::new(0.0, 0.0, 0.05), Vec3::Z), // the wall, behind the post
        (Vec3::new(0.0, 0.0, 0.6), Vec3::Z),  // the post's front: not part of the painted shape
    ]);
    assert!(is_red(c[0]), "{:?}", c[0]);
    assert!(is_gray(c[1]), "hidden behind the post: {:?}", c[1]);
    assert!(is_gray(c[2]), "the post is not painted: {:?}", c[2]);
}

#[test]
fn transparent_pixels_regions_and_materials_limit_the_picture() {
    // Left half of the picture red, right half see-through.
    let half = png(16, |x, _| if x < 8 { [255, 0, 0, 255] } else { [0, 0, 0, 0] });
    // The upper half and the lower half (another material) of a wall.
    let wall = |extra: Value| {
        let slab = json!({ "op": "box", "size": [2.0, 1.0, 0.1] });
        let upper = json!({ "op": "transform", "translate": [0.0, 0.5, 0.0], "child": slab });
        let lower = json!({ "op": "material", "material": "tile", "child": { "op": "transform", "translate": [0.0, -0.5, 0.0], "child": slab } });
        let mut node = json!({ "op": "picture", "views": [red_view([0.0, 0.0, 2.0], [0.0, 0.0, 0.0], 2.0)],
            "child": { "op": "union", "children": [upper, lower] } });
        for (k, v) in extra.as_object().unwrap() {
            node[k] = v.clone();
        }
        parse(json!({ "version": 2, "images": { "red": half }, "materials": { "tile": { "color": "#808080" } },
            "objects": [{ "name": "wall", "shape": node }] }))
    };
    let pts = [
        (Vec3::new(-0.5, 0.5, 0.05), Vec3::Z), // upper left
        (Vec3::new(0.5, 0.5, 0.05), Vec3::Z),  // upper right: see-through pixels
        (Vec3::new(-0.5, -0.5, 0.05), Vec3::Z), // lower left: the tile material
        (Vec3::new(-0.2, 0.5, 0.05), Vec3::Z), // upper left, near the middle
    ];
    let c = color_at(&wall(json!({})), &pts);
    assert!(is_red(c[0]) && is_gray(c[1]) && is_red(c[2]), "{c:?}");
    let c = color_at(&wall(json!({ "material": "tile" })), &pts);
    assert!(is_gray(c[0]) && is_red(c[2]), "only on the tile: {c:?}");
    let c = color_at(&wall(json!({ "region": { "op": "box", "size": [0.4, 3.0, 1.0] } })), &pts);
    assert!(is_gray(c[0]) && is_gray(c[2]) && is_red(c[3]), "only inside the region: {c:?}");
}

#[test]
fn a_picture_moves_with_its_shape() {
    // Painted on a ball, then the ball (and its picture) moved 5 m along x.
    let scene = parse(json!({
        "version": 2,
        "images": { "red": png(8, |_, _| [255, 0, 0, 255]) },
        "objects": [{ "name": "ball", "transform": { "translate": [5.0, 0.0, 0.0] }, "shape": { "op": "transform", "rotate": [0.0, 90.0, 0.0], "child": {
            "op": "picture", "views": [red_view([0.0, 0.0, 3.0], [0.0, 0.0, 0.0], 2.0)],
            "child": { "op": "sphere", "radius": 0.5 } } } }]
    }));
    // Turned 90° around y, the picture now comes from +x.
    let c = color_at(&scene, &[(Vec3::new(5.5, 0.0, 0.0), Vec3::X), (Vec3::new(5.0, 0.0, 0.5), Vec3::Z)]);
    assert!(is_red(c[0]) && is_gray(c[1]), "{c:?}");
}

#[test]
fn world_space_views_stay_where_the_cameras_were() {
    // A camera at x = 5 looking down -z; the ball, painted at the origin, is moved there.
    let scene = parse(json!({
        "version": 2,
        "images": { "red": png(8, |_, _| [255, 0, 0, 255]) },
        "objects": [{ "name": "ball", "transform": { "translate": [5.0, 0.0, 0.0] }, "shape": {
            "op": "picture", "space": "world", "views": [red_view([5.0, 0.0, 3.0], [5.0, 0.0, 0.0], 2.0)],
            "child": { "op": "sphere", "radius": 0.5 } } }]
    }));
    let c = color_at(&scene, &[(Vec3::new(5.0, 0.0, 0.5), Vec3::Z), (Vec3::new(5.5, 0.0, 0.0), Vec3::X)]);
    assert!(is_red(c[0]) && is_gray(c[1]), "{c:?}");
}

fn decode(bytes: &[u8]) -> core::compare::Picture {
    core::compare::decode(bytes).unwrap()
}

#[test]
fn guides_write_every_picture_and_the_exact_cameras() {
    let r = 0.4;
    let scene = parse(json!({ "version": 2, "settings": { "voxelSize": 0.02 },
        "objects": [{ "name": "ball", "shape": { "op": "color", "color": "#c04020", "child": { "op": "sphere", "radius": r } } }] }));
    let views = core::View::parse_list("front,iso").unwrap();
    let n = 128;
    let files: std::collections::HashMap<String, Vec<u8>> = core::guides(&scene, &views, n).unwrap().into_iter().collect();
    for v in ["front", "iso"] {
        for kind in ["shaded", "color", "normal", "depth", "material", "object"] {
            let name = format!("{v}.{kind}.png");
            let p = decode(files.get(&name).unwrap_or_else(|| panic!("no {name}")));
            assert_eq!((p.w, p.h), (n as usize, n as usize), "{name}");
        }
    }
    let doc: Value = serde_json::from_slice(&files["cameras.json"]).unwrap();
    let cams = doc["cameras"].as_array().unwrap();
    assert_eq!(cams.len(), 2);
    let v3 = |v: &Value| Vec3::new(v[0].as_f64().unwrap() as f32, v[1].as_f64().unwrap() as f32, v[2].as_f64().unwrap() as f32);
    for c in cams {
        let (pos, dir, up, right) = (v3(&c["position"]), v3(&c["direction"]), v3(&c["up"]), v3(&c["right"]));
        assert!(dir.dot(up).abs() < 1e-4 && dir.dot(right).abs() < 1e-4 && (dir.cross(up) - right).length() < 1e-4);
        let near = c["depth"]["near"].as_f64().unwrap() as f32;
        let color = decode(&files[&format!("{}.color.png", c["view"].as_str().unwrap())]);
        let alpha = color.alpha.expect("the background is see-through");
        let fov = c["fov"].as_f64().unwrap() as f32;
        // Rebuild each pixel's ray from cameras.json and check it against what the
        // pictures show: a pixel shows the ball exactly when its ray meets it.
        let mut wrong = 0;
        for y in 0..n as usize {
            for x in 0..n as usize {
                let u = (x as f32 + 0.5) / n as f32 * 2.0 - 1.0;
                let v = 1.0 - (y as f32 + 0.5) / n as f32 * 2.0;
                let (o, d) = if fov == 0.0 {
                    let w = c["width"].as_f64().unwrap() as f32;
                    (pos + right * u * w * 0.5 + up * v * w * 0.5, dir)
                } else {
                    let t = (fov.to_radians() * 0.5).tan();
                    (pos, (dir + (right * u + up * v) * t).normalize())
                };
                // Distance from the ball's center to the ray.
                let miss = (o - d * o.dot(d)).length();
                let hit = alpha[y * n as usize + x] > 0.5;
                // Pixels right on the outline may go either way.
                if (miss < r * 0.97 && !hit) || (miss > r * 1.03 && hit) {
                    wrong += 1;
                }
            }
        }
        assert!(wrong == 0, "{}: {wrong} pixels disagree with the camera", c["view"]);
        // The nearest point is the ball's front: the camera's distance minus the radius.
        let expect = if fov == 0.0 { -pos.dot(dir) - r } else { pos.length() - r };
        assert!((near - expect).abs() < 0.01, "{}: near {near}, expected {expect}", c["view"]);
        // The middle pixel faces the camera: normal (0, 0, 1) is (128, 128, 255).
        let normal = decode(&files[&format!("{}.normal.png", c["view"].as_str().unwrap())]);
        let mid = normal.rgb[(n as usize / 2) * n as usize + n as usize / 2];
        assert!((mid[0] - 0.5).abs() < 0.05 && (mid[1] - 0.5).abs() < 0.05 && mid[2] > 0.97, "{mid:?}");
        // The color picture holds the ball's own color, without light.
        let col = color.rgb[(n as usize / 2) * n as usize + n as usize / 2];
        assert!((col[0] - 0xc0 as f32 / 255.0).abs() < 0.01 && (col[1] - 0x40 as f32 / 255.0).abs() < 0.01, "{col:?}");
    }
    assert_eq!(doc["objects"][0]["path"], "ball");
}

/// A box with a colored band and a post on top: the model whose colors go
/// around the trip. (Every spot of it is seen squarely by some guide view: a
/// spot no view sees keeps its own color.)
fn colorful(gray: bool, pictures: Option<(Vec<Value>, Value)>) -> core::Scene {
    let c = |hex: &str| if gray { "#808080".to_string() } else { hex.to_string() };
    let body = json!({ "op": "union", "children": [
        { "op": "paint", "child": { "op": "color", "color": c("#2050c0"), "child": { "op": "box", "size": [1.0, 0.6, 0.8] } },
          "region": { "op": "color", "color": c("#e0d020"), "child": { "op": "box", "size": [2.0, 0.15, 2.0] } } },
        { "op": "transform", "translate": [0.2, 0.45, 0.0], "child": { "op": "color", "color": c("#30a040"), "child": { "op": "cylinder", "radius": 0.15, "height": 0.3 } } }
    ] });
    let mut scene = json!({ "version": 2, "settings": { "voxelSize": 0.01 }, "objects": [{ "name": "toy", "shape": body }] });
    if let Some((views, images)) = pictures {
        let shape = scene["objects"][0]["shape"].take();
        scene["objects"][0]["shape"] = json!({ "op": "picture", "space": "world", "views": views, "child": shape });
        scene["images"] = images;
    }
    parse(scene)
}

#[test]
fn pictures_from_the_guide_views_bring_the_colors_back() {
    let n = 256;
    let original = colorful(false, None);
    let views = core::View::parse_list("front,back,left,right,top,bottom,iso").unwrap();
    let files: std::collections::HashMap<String, Vec<u8>> = core::guides(&original, &views, n).unwrap().into_iter().collect();
    let doc: Value = serde_json::from_slice(&files["cameras.json"]).unwrap();
    // What fromViews does: each camera's color picture, thrown back from where it was taken.
    let (mut pv, mut images) = (Vec::new(), serde_json::Map::new());
    for c in doc["cameras"].as_array().unwrap() {
        let name = c["view"].as_str().unwrap();
        images.insert(name.into(), json!(base64_encode(&files[&format!("{name}.color.png")])));
        let p = &c["position"];
        let d = &c["direction"];
        let toward = json!([p[0].as_f64().unwrap() + d[0].as_f64().unwrap(), p[1].as_f64().unwrap() + d[1].as_f64().unwrap(), p[2].as_f64().unwrap() + d[2].as_f64().unwrap()]);
        let fov = c["fov"].as_f64().unwrap();
        let mut v = json!({ "image": name, "from": p, "toward": toward, "up": c["up"] });
        if fov > 0.0 {
            v["width"] = json!(2.0 * (fov.to_radians() / 2.0).tan());
            v["perspective"] = json!(true);
        } else {
            v["width"] = c["width"].clone();
        }
        pv.push(v);
    }
    let back = colorful(true, Some((pv, Value::Object(images))));
    // Compare both from angles none of the guides used.
    let check = core::View::parse_list("30:25:0,-130:-35:0,200:10:30").unwrap();
    let a: std::collections::HashMap<String, Vec<u8>> = core::guides(&original, &check, n).unwrap().into_iter().collect();
    let b: std::collections::HashMap<String, Vec<u8>> = core::guides(&back, &check, n).unwrap().into_iter().collect();
    let gray = colorful(true, None);
    let g: std::collections::HashMap<String, Vec<u8>> = core::guides(&gray, &check, n).unwrap().into_iter().collect();
    for v in &check {
        let name = format!("{}.color.png", core::guide_name(*v));
        let (pa, pb, pg) = (decode(&a[&name]), decode(&b[&name]), decode(&g[&name]));
        let (aa, ab) = (pa.alpha.unwrap(), pb.alpha.unwrap());
        let (mut sum, mut far, mut count, mut sum_gray) = (0.0f32, 0, 0, 0.0f32);
        for i in 0..pa.rgb.len() {
            if aa[i] < 0.5 || ab[i] < 0.5 {
                continue;
            }
            let e = (0..3).map(|k| (pa.rgb[i][k] - pb.rgb[i][k]).abs()).fold(0.0, f32::max);
            sum += e;
            sum_gray += (0..3).map(|k| (pa.rgb[i][k] - pg.rgb[i][k]).abs()).fold(0.0, f32::max);
            far += (e > 0.15) as usize;
            count += 1;
        }
        let (mean, share) = (sum / count as f32, far as f32 / count as f32);
        if std::env::var_os("PICTURES_DEBUG").is_some() {
            eprintln!("{name}: mean error {mean:.4}, {:.2}% of pixels off; plain gray {:.3}", share * 100.0, sum_gray / count as f32);
            std::fs::write(format!("{}/../../target/rt-{}-a.png", env!("CARGO_MANIFEST_DIR"), core::guide_name(*v)), &a[&name]).unwrap();
            std::fs::write(format!("{}/../../target/rt-{}-b.png", env!("CARGO_MANIFEST_DIR"), core::guide_name(*v)), &b[&name]).unwrap();
        }
        let before = sum_gray / count as f32;
        // Close to the original everywhere but along color borders, where the
        // pictures' pixels blur them a little.
        assert!(mean < 0.03 && share < 0.04, "{name}: mean error {mean:.3}, {:.1}% of pixels off (plain gray was {before:.3})", share * 100.0);
        assert!(before > 0.2, "{name}: the test needs colors far from gray ({before:.3})");
    }
}
