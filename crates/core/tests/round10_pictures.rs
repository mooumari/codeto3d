//! Round 10: baked pictures and paint. Lettering painted on gets the pixels
//! it needs and inspect says what it got; a sticker stops at a sharp crease;
//! a paint region's own material colors all of it; holes painted with
//! opacity 0 show in the field preview; pictures are sized by what is on
//! them; copies under lights share when close; a layer that shows nowhere
//! on an object is left out of it; faces of two objects in one place are
//! reported.

use codeto3d_core::{self as core, RenderOptions, View};
use serde_json::{json, Value};

fn scene(doc: &Value) -> core::Scene {
    core::parse_scene(&doc.to_string()).unwrap()
}

fn report(doc: &Value) -> Value {
    serde_json::from_str(&core::inspect_json(&scene(doc)).unwrap()).unwrap()
}

fn object<'a>(r: &'a Value, path: &str) -> &'a Value {
    r["objects"].as_array().unwrap().iter().find(|o| o["path"] == path).unwrap_or_else(|| panic!("no {path}"))
}

/// "2.6 mm" or "1.2 cm" in meters.
fn length(v: &Value) -> f32 {
    let s = v.as_str().unwrap_or_else(|| panic!("not a length: {v}"));
    let (n, unit) = s.split_once(' ').unwrap();
    let n: f32 = n.parse().unwrap();
    match unit {
        "mm" => n / 1000.0,
        "cm" => n / 100.0,
        _ => panic!("unit {unit}"),
    }
}

/// Five letters (squares 2.2 by 3.2 mm, as a font's glyphs are stored)
/// drawn on a knob's face as a slab, with a big floor in the scene so its
/// texture cell is coarse (5 mm).
fn knob_scene(texture_size: Option<u32>) -> Value {
    let k = 3.2e-6;
    let placed: Vec<Value> = (0..5).map(|i| json!([0, [k, 0, 0, k, -0.006 + i as f32 * 0.003, -0.0016]])).collect();
    let letters = json!({"op": "drawing", "depth": 0.004, "glyphs": [[[[0, 0], [700, 0], [700, 1000], [0, 1000]]]], "placed": placed});
    let mut knob = json!({"name": "knob", "voxelSize": 0.002, "material": "porcelain",
        "shape": {"op": "paint", "child": {"op": "transform", "rotate": [90, 0, 0], "child": {"op": "cylinder", "radius": 0.02, "height": 0.02}},
            "region": {"op": "material", "material": "ink", "child": {"op": "transform", "translate": [0, 0, 0.01], "child": letters}}}});
    if let Some(n) = texture_size {
        knob["textureSize"] = json!(n);
    }
    json!({"version": 2, "settings": {"textures": true},
        "materials": {"porcelain": {"color": "#f4efe4"}, "ink": {"color": "#111111"}},
        "objects": [
            {"name": "floor", "transform": {"translate": [0, -1, 0]}, "shape": {"op": "box", "size": [10, 0.1, 10]}},
            knob
        ]})
}

#[test]
fn painted_lettering_gets_fine_pixels_and_inspect_says_what_it_got() {
    // 3.2 mm labels painted on knobs (a drawing as a slab, not a sticker)
    // were baked at the scene's cell: inspect said 2.6 mm pixels whatever
    // textureSize was asked, and the letters came out pale smudges.
    let r = report(&knob_scene(None));
    let knob = object(&r, "knob");
    let detail = length(&knob["texturePixelDetail"]);
    assert!(detail <= 0.0004, "lettering pixel {detail} m: {knob}");
    // A bigger picture asked for: every pixel smaller, and said so.
    let small = report(&knob_scene(Some(512)));
    let big = report(&knob_scene(Some(2048)));
    let (p512, p2048) = (length(&object(&small, "knob")["texturePixel"]), length(&object(&big, "knob")["texturePixel"]));
    assert!(p2048 < p512 * 0.6, "2048 pixels: {p2048} m, 512: {p512} m");
}

/// A 20 cm block, its top edge on the +x side cut off at 60 degrees from
/// x = 0.1, y = 0.03 up (or not), with a 6 cm square sticker thrown at the
/// +x face across where the cut starts (5 cm of it below, 1 cm above).
fn crease_scene(cut: bool) -> Value {
    let block = json!({"op": "box", "size": [0.2, 0.2, 0.2]});
    let shape = if cut {
        let n = [0.5f32, 0.866];
        let c = [n[0] * 0.276, n[1] * 0.276];
        json!({"op": "subtract", "base": block, "cuts": [{"op": "transform", "translate": [c[0], c[1], 0], "rotate": [0, 0, 60], "child": {"op": "box", "size": [0.4, 0.4, 0.4]}}]})
    } else {
        block
    };
    json!({"version": 2, "settings": {"voxelSize": 0.002},
        "materials": {"red": {"color": "#b03030"}, "ink": {"color": "#ffffff"}},
        "objects": [{"name": "x", "shape": {"op": "paint", "child": {"op": "material", "material": "red", "child": shape},
            "region": {"op": "material", "material": "ink", "child": {"op": "sticker", "fills": [[[[-0.03, -0.03], [0.03, -0.03], [0.03, 0.03], [-0.03, 0.03]]]],
                "from": [1.0, 0.01, 0.0], "toward": [0.1, 0.01, 0.0]}}}}]})
}

#[test]
fn a_sticker_stops_at_a_sharp_crease() {
    // Thrown across the crease of a sidepod, the tops of the letters landed
    // on the slope beyond it as a second, stretched copy.
    let s = scene(&crease_scene(true));
    let mats = core::Materials::from_scene(&s).unwrap();
    let ink = mats.id("ink").unwrap();
    let o = core::build_objects(&s, &mats).unwrap().remove(0);
    let e = &o.mesh;
    let (mut front, mut slope) = (0.0f32, 0.0f32);
    for (t, fm) in e.indices.chunks_exact(3).zip(e.triangle_materials()) {
        if fm != ink {
            continue;
        }
        let [a, b, c] = [0, 1, 2].map(|k| glam::Vec3::from(e.positions[t[k] as usize]));
        let n = (b - a).cross(c - a);
        let area = n.length() * 0.5;
        if n.y > n.x * 0.5 {
            slope += area;
        } else {
            front += area;
        }
    }
    // 6 by 5 cm below the crease.
    assert!(front > 0.0025, "the sticker shows on the front: {front} m2");
    assert!(slope < 0.00005, "nothing on the slope beyond the crease: {slope} m2");
    let r = report(&crease_scene(true));
    assert!(object(&r, "x")["warnings"].to_string().contains("beyond a sharp crease"), "{}", object(&r, "x")["warnings"]);
    // A flat face: nothing left out, nothing said.
    let r = report(&crease_scene(false));
    assert!(!object(&r, "x")["warnings"].to_string().contains("crease"), "{}", object(&r, "x")["warnings"]);
}

/// A board painted with a tool's shape (a red handle and a steel head),
/// the region given `outer` around it or nothing.
fn board(outer: Option<&str>) -> Value {
    let tool = json!({"op": "union", "children": [
        {"op": "material", "material": "red", "child": {"op": "box", "size": [0.1, 0.3, 0.1]}},
        {"op": "material", "material": "steel", "child": {"op": "transform", "translate": [0, 0.2, 0], "child": {"op": "sphere", "radius": 0.08}}}
    ]});
    let region = match outer {
        Some(m) => json!({"op": "material", "material": m, "child": {"op": "transform", "translate": [0, 0, 0.025], "child": tool}}),
        None => json!({"op": "transform", "translate": [0, 0, 0.025], "child": tool}),
    };
    json!({"version": 2, "settings": {"voxelSize": 0.01},
        "materials": {"wood": {"color": "#a07040"}, "red": {"color": "#ff0000"}, "steel": {"color": "#8899aa", "metallic": 1}, "shadow": {"color": "#202020"}},
        "objects": [{"name": "board", "shape": {"op": "paint", "child": {"op": "material", "material": "wood", "child": {"op": "box", "size": [1, 1, 0.05]}}, "region": region}}]})
}

#[test]
fn a_paint_regions_own_material_colors_all_of_it() {
    // Tool shadows on a shadow board came out red, steel and wood: the
    // shape's own materials won over the region's.
    let r = report(&board(Some("shadow")));
    let m = &object(&r, "board")["materials"];
    assert!(m.get("shadow").is_some(), "{m}");
    assert!(m.get("red").is_none() && m.get("steel").is_none(), "{m}");
    // No material around the region: its inner ones stay (a two-color badge).
    let r = report(&board(None));
    let m = &object(&r, "board")["materials"];
    assert!(m.get("red").is_some() && m.get("steel").is_some(), "{m}");
}

#[test]
fn the_field_preview_shows_holes_painted_with_opacity_zero() {
    // A sail with holes painted on (opacity 0): the export showed the holes,
    // the field preview pale solid patches.
    let doc = json!({"version": 2,
        "materials": {"cloth": {"color": "#e8dcc0"}, "hole": {"color": "#e8dcc0", "opacity": 0}, "red": {"color": "#c02010"}},
        "objects": [
            {"name": "sheet", "shape": {"op": "paint", "child": {"op": "material", "material": "cloth", "child": {"op": "box", "size": [1, 1, 0.02]}},
                "region": {"op": "material", "material": "hole", "child": {"op": "sphere", "radius": 0.2}}}},
            {"name": "back", "material": "red", "transform": {"translate": [0, 0, -0.5]}, "shape": {"op": "box", "size": [3, 3, 0.05]}}
        ]});
    let opts = RenderOptions { size: 101, views: vec![View::Front], labels: false, bloom: false, ..RenderOptions::default() };
    let p = core::compare::decode(&core::render_png(&scene(&doc), &opts).unwrap()).unwrap();
    let at = |x: usize, y: usize| p.rgb[y * p.w + x];
    let hole = at(p.w / 2, p.h / 2);
    assert!(hole[0] > hole[1] * 1.6 && hole[0] > hole[2] * 1.6, "the red wall shows through the hole: {hole:?}");
    // Along the middle row, out from the hole: the pale sheet, then the wall.
    let pale = (p.w / 2..p.w).filter(|&x| at(x, p.h / 2)[1] > 0.5 && at(x, p.h / 2)[2] > 0.4).count();
    assert!(pale >= 3, "the sheet is pale around the hole: {pale} pixels");
}

#[test]
fn a_small_patterned_part_does_not_make_the_whole_object_fine() {
    // Flower boxes: a few small terracotta pots with 3 cm grain among
    // leaves. The grain made the whole object's texture cell 2 cm (1024
    // pixels); now only the pots' triangles ask for it.
    let mut pots = Vec::new();
    for i in 0..4 {
        pots.push(json!({"op": "transform", "translate": [i as f32 * 2.0, 0, 0], "child": {"op": "box", "size": [0.3, 0.15, 0.15]}}));
    }
    let doc = json!({"version": 2, "settings": {"textures": true, "voxelSize": 0.04},
        "materials": {"terracotta": {"color": "#b5603c", "pattern": {"kind": "grain", "scale": 0.03}}, "leaf": {"color": "#406030"}},
        "objects": [{"name": "flowers", "shape": {"op": "union", "children": [
            {"op": "material", "material": "terracotta", "child": {"op": "union", "children": pots}},
            {"op": "material", "material": "leaf", "child": {"op": "transform", "translate": [3, 1.5, 0], "child": {"op": "box", "size": [7, 2.5, 0.6]}}}
        ]}}]});
    let r = report(&doc);
    let o = object(&r, "flowers");
    let size = o["textureSize"].as_u64().unwrap();
    assert!(size <= 512, "{size} pixels: {o}");
    // The pots still get their pixels: no warning that the grain fades.
    assert!(!o["warnings"].to_string().contains("fades to flat color"), "{}", o["warnings"]);
}

/// The width of a PNG or JPEG picture.
fn picture_width(b: &[u8]) -> u32 {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        return u32::from_be_bytes(b[16..20].try_into().unwrap());
    }
    // JPEG: the first start-of-frame marker.
    let mut i = 2;
    while i + 9 < b.len() {
        let (m, len) = (b[i + 1], u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize);
        if (0xc0..=0xc3).contains(&m) {
            return u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
        }
        i += 2 + len;
    }
    panic!("not a picture")
}

fn json_of(glb: &[u8]) -> (Value, &[u8]) {
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let j: Value = serde_json::from_slice(&glb[20..20 + len]).unwrap();
    let bin = &glb[20 + len + 8..];
    (j, bin)
}

/// The width of the color picture node `name` reads.
fn color_picture_width(glb: &[u8], name: &str) -> u32 {
    let (j, bin) = json_of(glb);
    let node = j["nodes"].as_array().unwrap().iter().find(|n| n["name"] == name).unwrap();
    let mesh = &j["meshes"][node["mesh"].as_u64().unwrap() as usize];
    let mat = &j["materials"][mesh["primitives"][0]["material"].as_u64().unwrap() as usize];
    let tex = mat["pbrMetallicRoughness"]["baseColorTexture"]["index"].as_u64().unwrap() as usize;
    let img = &j["images"][j["textures"][tex]["source"].as_u64().unwrap() as usize];
    let view = &j["bufferViews"][img["bufferView"].as_u64().unwrap() as usize];
    let (off, len) = (view["byteOffset"].as_u64().unwrap_or(0) as usize, view["byteLength"].as_u64().unwrap() as usize);
    picture_width(&bin[off..off + len])
}

#[test]
fn many_plain_patches_pack_tight_instead_of_a_bigger_picture() {
    // 666 plain steel piano strings took a 2048-pixel picture for their
    // many patches: a plain object (only light and shade on it) packs them
    // tight at its own size.
    let strings: Vec<Value> = (0..300)
        .map(|i| json!({"op": "transform", "translate": [i as f32 * 0.012, 0, 0], "rotate": [0, 0, (i % 7) as f32 * 3.0], "child": {"op": "box", "size": [0.003, 1.2, 0.003]}}))
        .collect();
    let doc = json!({"version": 2, "settings": {"textures": true, "voxelSize": 0.002,
            "lights": [{"name": "lamp", "at": [1.8, 1.0, 1.0], "color": "#ffeecc", "strength": 1, "range": 4}]},
        "materials": {"steel": {"color": "#b0b4b8", "metallic": 1, "roughness": 0.3}},
        "objects": [{"name": "strings", "material": "steel", "shape": {"op": "union", "children": strings}}]});
    let glb = core::build_glb(&scene(&doc)).unwrap();
    let w = color_picture_width(&glb, "strings");
    assert!(w <= 1024, "{w} pixels for plain strings");
}

#[test]
fn a_layer_masked_by_height_shows_nowhere_on_an_object_below_it() {
    // Raising a soot band on a locomotive baked the wheels below it again:
    // the band shows nowhere on them, so it is left out of their materials
    // (and of what their pictures are kept by).
    let doc = json!({"version": 2, "settings": {"textures": true, "voxelSize": 0.02},
        "materials": {"green": {"color": "#1e4d2b", "layers": [
            {"name": "soot", "color": "#202020", "mask": {"kind": "and", "masks": [{"kind": "facing", "direction": [0, 1, 0]}, {"kind": "height", "from": 3.5, "to": 3.9}]}},
            {"name": "grime", "color": "#3a3026", "mask": {"kind": "noise", "scale": 0.2, "amount": 0.3}}
        ]}},
        "objects": [{"name": "wheel", "material": "green", "shape": {"op": "sphere", "radius": 0.5}}]});
    let s = scene(&doc);
    let mats = core::Materials::from_scene(&s).unwrap();
    let green = mats.id("green").unwrap();
    let below = core::bounds::Aabb::new(glam::Vec3::new(-1.0, 0.0, -1.0), glam::Vec3::new(1.0, 1.0, 1.0));
    let up = core::bounds::Aabb::new(glam::Vec3::new(-1.0, 3.0, -1.0), glam::Vec3::new(1.0, 3.6, 1.0));
    let off = mats.layers_unseen_in(&below);
    let soot = mats.list[green as usize].layers.iter().position(|l| l.name == "soot").unwrap() as u32;
    let grime = mats.list[green as usize].layers.iter().position(|l| l.name == "grime").unwrap() as u32;
    assert!(off.contains(&(green, soot)), "{off:?}");
    assert!(!off.contains(&(green, grime)), "noise shows anywhere: {off:?}");
    assert!(!mats.layers_unseen_in(&up).contains(&(green, soot)), "the band reaches the box up there");
    // Without it the materials look the same to the pictures' key as with
    // a band moved anywhere else above.
    let moved = {
        let mut d = doc.clone();
        d["materials"]["green"]["layers"][0]["mask"]["masks"][1]["from"] = json!(3.6);
        core::Materials::from_scene(&scene(&d)).unwrap()
    };
    let ids = [green];
    assert_eq!(
        mats.without_layers(&mats.layers_unseen_in(&below)).look_digest(&ids),
        moved.without_layers(&moved.layers_unseen_in(&below)).look_digest(&ids)
    );
    assert_ne!(mats.look_digest(&ids), moved.look_digest(&ids));
}

#[test]
fn faces_of_two_objects_in_one_place_are_reported() {
    // A board set into a box with its front flush with the box's: the two
    // fronts speckle through each other in a viewer.
    let doc = |gap: f32| {
        json!({"version": 2, "settings": {"voxelSize": 0.01},
            "objects": [
                {"name": "box", "shape": {"op": "box", "size": [1, 0.6, 0.4]}},
                {"name": "board", "setInto": ["box"], "transform": {"translate": [0, 0.1, 0.19 + gap]}, "shape": {"op": "box", "size": [0.6, 0.15, 0.02]}}
            ]})
    };
    let r = report(&doc(0.0));
    let w = object(&r, "board")["warnings"].to_string();
    assert!(w.contains("same place as \\\"box\\\"") && w.contains("z-fighting"), "{w}");
    // 1 cm in front: nothing said.
    let r = report(&doc(0.01));
    assert!(!r.to_string().contains("z-fighting"), "{}", object(&r, "board")["warnings"]);
}
