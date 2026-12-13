//! Cloth dropped onto the placed scene, and the `sheet` shape it is made of.

use codeto3d_core as core;
use serde_json::{json, Value};

fn build(doc: &Value) -> (core::Scene, Vec<core::BuiltObject>) {
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let b = core::build_objects(&s, &mats).unwrap();
    (s, b)
}

fn bounds(b: &core::BuiltObject) -> (glam::Vec3, glam::Vec3) {
    b.mesh.positions.iter().fold((glam::Vec3::splat(f32::INFINITY), glam::Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), &p| {
        (lo.min(p.into()), hi.max(p.into()))
    })
}

#[test]
fn a_tablecloth_lies_on_the_table_and_hangs_down_its_sides() {
    let doc = json!({"version": 2, "objects": [
        {"name": "table", "shape": {"op": "union", "children": [
            {"op": "transform", "translate": [0, 0.5, 0], "child": {"op": "box", "size": [0.6, 0.04, 0.4]}},
            {"op": "transform", "translate": [0, 0.24, 0], "child": {"op": "box", "size": [0.06, 0.48, 0.06]}}
        ]}},
        {"name": "cloth", "cloth": {"size": [0.9, 0.7], "at": [0, 0.65, 0], "spacing": 0.025}}
    ]});
    let (s, b) = build(&doc);
    let cloth = b.iter().find(|o| o.name == "cloth").unwrap();
    let (lo, hi) = bounds(cloth);
    // On the top (0.52), one thickness thick (over the table's middle; a
    // corner may bunch up higher).
    let mid = cloth.mesh.positions.iter().filter(|p| p[0].abs() < 0.25 && p[2].abs() < 0.15).map(|p| p[1]).fold(0.0f32, f32::max);
    assert!(mid > 0.52 && mid < 0.53, "top over the middle {mid}");
    assert!(hi.y < 0.56, "top {hi}");
    // The 15 cm flaps hang down the sides (well below the top), not out flat
    // (the corners flare out a little: 84 to 85 cm across).
    assert!(lo.y < 0.42, "lowest {lo}");
    assert!(hi.x - lo.x < 0.86 && hi.z - lo.z < 0.65, "spread out flat: {lo} {hi}");
    // Not through the table.
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let check = core::check::check(&s, &mats, &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    assert!(check["overlaps"].as_array().unwrap().is_empty(), "{}", check["overlaps"]);
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let placed: Vec<&str> = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(placed.iter().any(|p| p.starts_with("cloth: cloth 90 cm x 70 cm")), "{placed:?}");
    let rep = r["objects"].as_array().unwrap().iter().find(|o| o["path"] == "cloth").unwrap();
    assert_eq!(rep["pieces"], 1, "{rep}");
    assert!(rep["warnings"].as_array().unwrap().is_empty(), "{}", rep["warnings"]);
}

#[test]
fn a_towel_hangs_over_a_thin_rail() {
    // A rail thinner than the towel's point spacing: it must still catch it.
    let doc = json!({"version": 2, "objects": [
        {"name": "rail", "shape": {"op": "capsule", "from": [-0.4, 1, 0], "to": [0.4, 1, 0], "radius": 0.008}},
        {"name": "towel", "cloth": {"size": [0.3, 0.6], "at": [0, 1.1, 0], "spacing": 0.025, "friction": 0.5}}
    ]});
    let (_, b) = build(&doc);
    let towel = b.iter().find(|o| o.name == "towel").unwrap();
    let (lo, hi) = bounds(towel);
    // Over the rail (its top 1.008), both halves hanging (30 cm each): not on the floor.
    assert!(hi.y > 1.008 && hi.y < 1.03, "top {hi}");
    assert!(lo.y > 0.6 && lo.y < 0.8, "lowest {lo}");
    assert!(hi.z - lo.z < 0.15, "hangs in two halves, not spread: {lo} {hi}");
}

#[test]
fn a_sheet_is_its_triangles_made_thick() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.005}, "objects": [
        {"name": "s", "shape": {"op": "sheet", "points": [[0, 1, 0], [0.4, 1, 0], [0.4, 1, 0.3], [0, 1, 0.3]],
            "triangles": [[0, 1, 2], [0, 2, 3]], "thickness": 0.02}}
    ]});
    let (_, b) = build(&doc);
    let (lo, hi) = bounds(&b[0]);
    for (got, want) in [(lo.x, -0.01), (lo.y, 0.99), (lo.z, -0.01), (hi.x, 0.41), (hi.y, 1.01), (hi.z, 0.31)] {
        assert!((got - want).abs() < 0.003, "{lo} {hi}");
    }
}

#[test]
fn cloth_mistakes_are_explained() {
    let err = |cloth: Value, shape: bool| {
        let mut o = json!({"name": "c", "cloth": cloth});
        if shape {
            o["shape"] = json!({"op": "sphere", "radius": 1});
        }
        let doc = json!({"version": 2, "objects": [o]});
        let s = core::parse_scene(&doc.to_string());
        match s {
            Err(e) => e.0,
            Ok(s) => {
                let mats = core::material::Materials::from_scene(&s).unwrap();
                core::build_objects(&s, &mats).err().map(|e| e.0).unwrap_or_default()
            }
        }
    };
    let e = err(json!({"size": [1, 1], "at": [0, 1, 0]}), true);
    assert!(e.contains("give no shape"), "{e}");
    let e = err(json!({"size": [1, 1], "at": [0, 1, 0], "pin": "top"}), false);
    assert!(e.contains("pin must be"), "{e}");
    let e = err(json!({"size": [1, 1], "at": [0, 1, 0], "thickness": 0.05}), false);
    assert!(e.contains("too much for points"), "{e}");
    let e = err(json!({"size": [1, 1], "at": [0, 1, 0], "spacing": 0.001}), false);
    assert!(e.contains("more than 100 points"), "{e}");
    let e = err(json!({"size": [1, 1], "at": [0, 1, 0], "friction": 50}), false);
    assert!(e.contains("friction must be"), "{e}");
    // Starting inside something (here a big box) would throw it anywhere.
    let doc = json!({"version": 2, "objects": [
        {"name": "block", "shape": {"op": "box", "size": [1, 1, 1]}},
        {"name": "c", "cloth": {"size": [0.3, 0.3], "at": [0, 0.2, 0]}}
    ]});
    let e = core::parse_scene(&doc.to_string()).err().map(|e| e.0).unwrap_or_default();
    assert!(e.contains("starts inside block"), "{e}");
}

#[test]
fn a_pinned_flag_hangs_from_its_pole_without_floating() {
    // Its pinned edge starts just inside the pole: it goes out to its side.
    // Held by its pins, it is not floating, and a pinned cloth holds nothing up.
    let doc = json!({"version": 2, "objects": [
        {"name": "pole", "shape": {"op": "transform", "translate": [0, 1.25, 0], "child": {"op": "cylinder", "radius": 0.02, "height": 2.5}}},
        {"name": "flag", "cloth": {"size": [0.6, 0.4], "at": [0.31, 2.3, 0], "pin": "left", "spacing": 0.025}},
        {"name": "rod", "shape": {"op": "capsule", "from": [2.65, 2, -0.4], "to": [3.35, 2, -0.4], "radius": 0.01}},
        {"name": "curtain", "cloth": {"size": [0.6, 0.8], "at": [3, 2, 0], "pin": "back", "spacing": 0.025}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let check = core::check::check(&s, &mats, &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    let overlaps = check["overlaps"].as_array().unwrap();
    // At most a hair where it folds round the pole (its pinned row was a
    // straight line through it: 2.8 mm deep before).
    let deep = |o: &Value| o["push"][0]["distance"].as_f64().unwrap_or(1.0);
    assert!(!overlaps.iter().any(|o| (o["a"] == "flag" || o["b"] == "flag") && deep(o) > 0.003), "{}", check["overlaps"]);
    let floating = check["floating"].as_array().unwrap();
    assert_eq!(floating.len(), 1, "{}", check["floating"]);
    // The rod floats (a pinned curtain does not carry it); the cloths do not.
    assert_eq!(floating[0]["object"], "rod", "{}", check["floating"]);
    assert!(floating[0]["says"].as_str().unwrap().contains("pinned cloth"), "{}", check["floating"]);
}

#[test]
fn the_same_cloth_is_worked_out_once() {
    // A random spot, so no earlier run kept this one.
    let x = 10.0 + (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos() / 100 % 100_000) as f64 * 1e-5;
    let doc = json!({"version": 2, "objects": [
        {"name": "ball", "shape": {"op": "transform", "translate": [x, 0.2, 0], "child": {"op": "sphere", "radius": 0.2}}},
        {"name": "napkin", "cloth": {"size": [0.3, 0.3], "at": [x, 0.5, 0], "spacing": 0.02}}
    ]});
    let note = || {
        let r: Value = serde_json::from_str(&core::inspect_json(&core::parse_scene(&doc.to_string()).unwrap()).unwrap()).unwrap();
        r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).find(|p| p.starts_with("napkin")).unwrap()
    };
    let first = note();
    assert!(!first.contains("kept from then"), "{first}");
    // Not worked out again: the cloth kept, or the whole placed scene (which
    // says what it said the first time).
    let second = note();
    assert!(second.contains("kept from then") || second == first, "{second}");
    // A new color does not change how it falls: still kept.
    let mut doc = doc.clone();
    doc["objects"][0]["material"] = json!({"color": "#ff0000"});
    let r: Value = serde_json::from_str(&core::inspect_json(&core::parse_scene(&doc.to_string()).unwrap()).unwrap()).unwrap();
    let third = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).find(|p| p.starts_with("napkin")).unwrap();
    assert!(third.contains("kept from then"), "{third}");
    // Something new far away (out of the cloth's reach) does not either.
    let mut far = doc.clone();
    far["objects"].as_array_mut().unwrap().push(json!({"name": "far", "shape": {"op": "transform", "translate": [x + 5.0, 0.2, 0], "child": {"op": "box", "size": [0.3, 0.3, 0.3]}}}));
    let r: Value = serde_json::from_str(&core::inspect_json(&core::parse_scene(&far.to_string()).unwrap()).unwrap()).unwrap();
    let fourth = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).find(|p| p.starts_with("napkin")).unwrap();
    assert!(fourth.contains("kept from then"), "{fourth}");
    // The ball it falls on moved: it falls again.
    let mut near = doc.clone();
    near["objects"][0]["shape"]["translate"] = json!([x, 0.21, 0]);
    let r: Value = serde_json::from_str(&core::inspect_json(&core::parse_scene(&near.to_string()).unwrap()).unwrap()).unwrap();
    let fifth = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).find(|p| p.starts_with("napkin")).unwrap();
    assert!(!fifth.contains("kept from then"), "{fifth}");
}

#[test]
fn every_cloth_that_starts_inside_something_is_named_at_once() {
    // Both napkins start inside the block: one error names both, before any falls.
    let doc = json!({"version": 2, "objects": [
        {"name": "block", "shape": {"op": "box", "size": [1.0, 0.2, 1.0]}},
        {"name": "a", "cloth": {"size": [0.2, 0.2], "at": [-0.2, 0.0, 0], "spacing": 0.02}},
        {"name": "b", "cloth": {"size": [0.2, 0.2], "at": [0.2, 0.0, 0], "spacing": 0.02}}
    ]});
    let e = core::parse_scene(&doc.to_string()).err().expect("should fail").0;
    assert!(e.contains("a: cloth") && e.contains("b: cloth") && e.contains("starts inside"), "{e}");
}

#[test]
fn things_go_on_top_of_a_cloth_after_it_falls() {
    // A cup on a tablecloth (and a lid on the cup): placed once the cloth lies
    // on the table, so they stand on the cloth, not in it or on the bare table.
    let cup = json!({"op": "cylinder", "radius": 0.04, "height": 0.1});
    let lid = json!({"op": "cylinder", "radius": 0.045, "height": 0.01});
    let doc = json!({"version": 2, "objects": [
        {"name": "table", "shape": {"op": "transform", "translate": [0, 0.5, 0], "child": {"op": "box", "size": [0.6, 0.04, 0.6]}}},
        {"name": "cloth", "cloth": {"size": [0.8, 0.8], "at": [0, 0.53, 0], "spacing": 0.025}},
        {"name": "cup", "shape": cup, "transform": {"translate": [0.1, 0, 0.05]}, "place": [{"onTop": {"target": "cloth"}}]},
        {"name": "lid", "shape": lid, "transform": {"translate": [0.1, 0, 0.05]}, "place": [{"onTop": {"target": "cup"}}]}
    ]});
    let (s, b) = build(&doc);
    // In the world: the objects' meshes are in their own space, moved up.
    let up = |n: &str| b.iter().find(|o| o.name == n).unwrap().transform.translate[1];
    let lo = |n: &str| bounds(b.iter().find(|o| o.name == n).unwrap()).0.y + up(n);
    let hi = |n: &str| bounds(b.iter().find(|o| o.name == n).unwrap()).1.y + up(n);
    // The table's top is at 0.52, the cloth 6 mm thick on it.
    // (Over the table's top, which it lies flat on: its mesh has few points
    // there, big squares.)
    let cloth_top = b.iter().find(|o| o.name == "cloth").unwrap().mesh.positions.iter().filter(|p| p[0].abs() < 0.25 && p[2].abs() < 0.25).map(|p| p[1]).fold(0.0f32, f32::max);
    assert!((lo("cup") - cloth_top).abs() < 0.0015, "cup bottom {} on the cloth's top {cloth_top}", lo("cup"));
    assert!((lo("lid") - hi("cup")).abs() < 0.0015, "lid {} on the cup {}", lo("lid"), hi("cup"));
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let check = core::check::check(&s, &mats, &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    assert!(check["overlaps"].as_array().unwrap().is_empty(), "{}", check["overlaps"]);
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let placed: Vec<&str> = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(placed.iter().any(|p| p.starts_with("cup: on top of cloth")), "{placed:?}");
}

#[test]
fn a_coarse_cloth_does_not_cut_into_a_sharp_edge() {
    // Points 3 cm apart over a box's edges: the flat triangles between them cut
    // the edges' corners (3.3 mm into the box before).
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.003}, "objects": [
        {"name": "box", "shape": {"op": "transform", "translate": [0, 0.5, 0], "child": {"op": "box", "size": [0.4, 0.04, 0.4]}}},
        {"name": "rag", "cloth": {"size": [0.5, 0.5], "at": [0, 0.53, 0], "spacing": 0.03}}
    ]});
    let (s, _) = build(&doc);
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let check = core::check::check(&s, &mats, &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    assert!(check["overlaps"].as_array().unwrap().is_empty(), "{}", check["overlaps"]);
}

#[test]
fn a_cloth_pinned_in_the_air_floats_and_a_banner_starts_beside_its_posts() {
    // Corners pinned in the middle of two posts go out to their inner sides
    // (they came out as crumpled spikes); a sheet pinned to nothing floats.
    let doc = json!({"version": 2, "objects": [
        {"name": "postL", "shape": {"op": "transform", "translate": [-0.5, 0.75, 0], "child": {"op": "cylinder", "radius": 0.03, "height": 1.5}}},
        {"name": "postR", "shape": {"op": "transform", "translate": [0.5, 0.75, 0], "child": {"op": "cylinder", "radius": 0.03, "height": 1.5}}},
        {"name": "banner", "cloth": {"size": [1.0, 0.5], "at": [0, 1.4, 0.25], "pin": "corners", "spacing": 0.04}},
        {"name": "sheet", "cloth": {"size": [0.4, 0.4], "at": [3, 1, 0], "pin": "back", "spacing": 0.025}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let check = core::check::check(&s, &mats, &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    // At most a hair where a pinned corner sits on its post (as the flag).
    let deep = |o: &Value| o["push"][0]["distance"].as_f64().unwrap_or(1.0);
    assert!(!check["overlaps"].as_array().unwrap().iter().any(|o| deep(o) > 0.003), "{}", check["overlaps"]);
    let floating = check["floating"].as_array().unwrap();
    assert_eq!(floating.len(), 1, "{}", check["floating"]);
    assert_eq!(floating[0]["object"], "sheet", "{}", check["floating"]);
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let placed: Vec<&str> = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    // Swinging down from its pins is not sliding.
    assert!(!placed.iter().any(|p| p.contains("slid")), "{placed:?}");
}

#[test]
fn a_towel_that_slides_off_its_rail_says_so() {
    // Hung 4:1 over a slippery rail it slides off onto the ground; hung evenly
    // over a rough one it stays (and says nothing of coming off).
    let doc = json!({"version": 2, "objects": [
        {"name": "rail", "shape": {"op": "capsule", "from": [-0.3, 1, 0], "to": [0.3, 1, 0], "radius": 0.015}},
        {"name": "slips", "cloth": {"size": [0.3, 0.7], "at": [0, 1.03, 0.21], "friction": 0.1, "spacing": 0.03}},
        {"name": "rail2", "shape": {"op": "capsule", "from": [1.7, 1, 0], "to": [2.3, 1, 0], "radius": 0.015}},
        {"name": "stays", "cloth": {"size": [0.3, 0.7], "at": [2, 1.03, 0], "friction": 0.8, "spacing": 0.03}}
    ]});
    let r: Value = serde_json::from_str(&core::inspect_json(&core::parse_scene(&doc.to_string()).unwrap()).unwrap()).unwrap();
    let placed: Vec<String> = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    let of = |n: &str| placed.iter().find(|p| p.starts_with(n)).unwrap().clone();
    assert!(of("slips").contains("came off what it was on and ended on the ground"), "{}", of("slips"));
    assert!(!of("stays").contains("came off"), "{}", of("stays"));
}

#[test]
fn a_towel_held_by_friction_does_not_creep_off() {
    // Hung 3:1 over a rod at friction 0.5 real cloth holds (it would up to
    // about 4.8:1). It crept off a centimeter a second, gone by 12 s.
    let doc = json!({"version": 2, "objects": [
        {"name": "rail", "shape": {"op": "capsule", "from": [-0.3, 1, 0], "to": [0.3, 1, 0], "radius": 0.015}},
        {"name": "towel", "cloth": {"size": [0.3, 0.7], "at": [0, 1.03, 0.175], "friction": 0.5, "seconds": 12}}
    ]});
    let r: Value = serde_json::from_str(&core::inspect_json(&core::parse_scene(&doc.to_string()).unwrap()).unwrap()).unwrap();
    let placed: Vec<String> = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    let towel = placed.iter().find(|p| p.starts_with("towel")).unwrap();
    let cm: f32 = towel.split("lowest point at height ").nth(1).unwrap().split(" cm").next().unwrap().parse().unwrap();
    assert!(cm > 45.0, "{towel}");
}

#[test]
fn a_coarse_towel_on_a_rod_grips_as_a_rope_round_a_post() {
    // Beads 3 cm apart over a 3 cm rod: the rod lies between them, and the
    // cloth's turn over it pressed on nothing: 3:1 at friction 0.5 slid off
    // (real cloth holds up to about 4.8:1). At friction 0.2 (up to 1.9:1),
    // 2:1 slides off.
    let doc = json!({"version": 2, "objects": [
        {"name": "rail", "shape": {"op": "capsule", "from": [-0.3, 1, 0], "to": [0.3, 1, 0], "radius": 0.015}},
        {"name": "holds", "cloth": {"size": [0.3, 0.7], "at": [0, 1.03, 0.175], "friction": 0.5, "seconds": 6, "spacing": 0.03}},
        {"name": "rail2", "shape": {"op": "capsule", "from": [-0.3, 1, 2], "to": [0.3, 1, 2], "radius": 0.015}},
        {"name": "slides", "cloth": {"size": [0.3, 0.7], "at": [0, 1.03, 2.117], "friction": 0.2, "seconds": 6, "spacing": 0.03}}
    ]});
    let r: Value = serde_json::from_str(&core::inspect_json(&core::parse_scene(&doc.to_string()).unwrap()).unwrap()).unwrap();
    let placed: Vec<String> = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    let of = |n: &str| placed.iter().find(|p| p.starts_with(n)).unwrap().clone();
    let cm: f32 = of("holds").split("lowest point at height ").nth(1).unwrap().split(" cm").next().unwrap().parse().unwrap();
    assert!(cm > 45.0, "{}", of("holds"));
    assert!(of("slides").contains("ended on the ground"), "{}", of("slides"));
}

#[test]
fn a_cloth_mostly_over_a_table_edge_slides_off() {
    // 10 cm on the top and 40 cm over the edge: real cloth slides off (it
    // stuck, its last row hooked on the corner); half on it, it stays.
    let table = |x: f64| json!({"name": format!("table{x}"), "shape": {"op": "transform", "translate": [x, 0.73, 0], "child": {"op": "box", "size": [0.8, 0.04, 0.6]}}});
    let doc = json!({"version": 2, "objects": [
        table(0.0),
        {"name": "off", "cloth": {"size": [0.5, 0.4], "at": [0.55, 0.8, 0], "friction": 0.4, "spacing": 0.03}},
        table(2.0),
        {"name": "stays", "cloth": {"size": [0.5, 0.4], "at": [2.4, 0.8, 0], "friction": 0.8, "spacing": 0.03}}
    ]});
    let r: Value = serde_json::from_str(&core::inspect_json(&core::parse_scene(&doc.to_string()).unwrap()).unwrap()).unwrap();
    let placed: Vec<String> = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    let of = |n: &str| placed.iter().find(|p| p.starts_with(n)).unwrap().clone();
    assert!(of("off").contains("came off what it was on and ended on the ground"), "{}", of("off"));
    assert!(!of("stays").contains("came off"), "{}", of("stays"));
}

#[test]
fn a_cloth_on_a_poles_tip_is_not_pulled_long_there() {
    // A 30 cm cloth hanging off a pole's tip (r 1 cm): all its weight on a
    // few springs, stretched 85% there. More rounds where it is stretched.
    let doc = json!({"version": 2, "objects": [
        {"name": "pole", "shape": {"op": "transform", "translate": [0, 0.5, 0], "child": {"op": "cylinder", "radius": 0.01, "height": 1.0}}},
        {"name": "cloth", "cloth": {"size": [0.3, 0.3], "at": [0, 1.03, 0], "seconds": 3, "friction": 0.5}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let note = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).find(|p| p.starts_with("cloth:")).unwrap().to_string();
    let most = note.split("stretched up to ").nth(1).map(|t| t.split('%').next().unwrap().parse::<f32>().unwrap()).unwrap_or(0.0);
    assert!(most < 40.0, "{note}");
}

#[test]
fn a_cloth_off_the_middle_of_a_thin_post_stays_on_its_tip() {
    // Turned and 3.6 cm off the middle of a 6 mm post: with the turns from
    // 5% stretched on, the cloth was pulled off the rim and fell round it.
    let doc = json!({"version": 2, "objects": [
        {"name": "post", "shape": {"op": "transform", "translate": [0, 0.3, 0], "child": {"op": "cylinder", "radius": 0.006, "height": 0.6}}},
        {"name": "cloth", "cloth": {"size": [0.3, 0.15], "at": [0.03, 0.62, 0.02], "seconds": 4, "friction": 0.5, "turn": 30}}
    ]});
    let (_, b) = build(&doc);
    let cloth = b.iter().find(|o| o.name == "cloth").unwrap();
    let (lo, hi) = bounds(cloth);
    assert!(hi.y > 0.6 && lo.y > 0.2, "fell off the post: {lo} {hi}");
}

#[test]
fn a_small_cloth_on_a_thin_post_is_not_pulled_long_at_its_rim() {
    // A 20 cm cloth on a 6 mm post: pushed out of the top's sharp rim after
    // the springs pulled it in, a spring there came out 80% long.
    let doc = json!({"version": 2, "objects": [
        {"name": "post", "shape": {"op": "transform", "translate": [0, 0.3, 0], "child": {"op": "cylinder", "radius": 0.006, "height": 0.6}}},
        {"name": "cloth", "cloth": {"size": [0.2, 0.2], "at": [0, 0.62, 0], "seconds": 3, "friction": 0.5}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let note = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).find(|p| p.starts_with("cloth:")).unwrap().to_string();
    let most = note.split("stretched up to ").nth(1).map(|t| t.split('%').next().unwrap().parse::<f32>().unwrap()).unwrap_or(0.0);
    assert!(most < 40.0, "{note}");
}

#[test]
fn scatter_and_straps_use_what_stands_on_a_cloth() {
    // A bowl stands on the tablecloth (placed after it falls); pebbles are
    // scattered on the bowl and a band goes round it: both after the bowl.
    let doc = json!({"version": 2, "objects": [
        {"name": "table", "shape": {"op": "transform", "translate": [0, 0.5, 0], "child": {"op": "box", "size": [0.6, 0.04, 0.6]}}},
        {"name": "cloth", "cloth": {"size": [0.8, 0.8], "at": [0, 0.53, 0], "spacing": 0.025}},
        {"name": "pebble", "shape": {"op": "sphere", "radius": 0.008}, "scatter": {"count": 3, "on": "bowl"}},
        {"name": "band", "strap": {"around": "bowl", "at": [0.1, 0.56, 0.05], "width": 0.01, "thickness": 0.003}},
        {"name": "bowl", "shape": {"op": "cylinder", "radius": 0.06, "height": 0.05}, "transform": {"translate": [0.1, 0, 0.05]}, "place": [{"onTop": {"target": "cloth"}}]}
    ]});
    let (s, b) = build(&doc);
    let up = |n: &str| b.iter().find(|o| o.name == n).unwrap().transform.translate[1];
    let lo = |n: &str| bounds(b.iter().find(|o| o.name == n).unwrap()).0.y + up(n);
    let hi = |n: &str| bounds(b.iter().find(|o| o.name == n).unwrap()).1.y + up(n);
    for k in 1..=3 {
        let p = format!("pebble_{k}");
        assert!((lo(&p) - hi("bowl")).abs() < 0.002, "{p} at {} on the bowl's top {}", lo(&p), hi("bowl"));
    }
    let band = b.iter().find(|o| o.name == "band").unwrap();
    assert!(!band.mesh.indices.is_empty());
    assert!(lo("bowl") > 0.52, "the bowl {} stands on the cloth", lo("bowl"));
    let placed = s.placed.join("\n");
    assert!(placed.contains("band:") && placed.contains("pebble"), "{placed}");
}

#[test]
fn cheap_mistakes_are_found_before_the_cloth_falls() {
    // The cloth would fail too (it starts inside the block), but only after the
    // names and shapes are checked: those are found first.
    let doc = |extra: Value| {
        json!({"version": 2, "objects": [
            {"name": "block", "shape": {"op": "box", "size": [1, 1, 1]}},
            {"name": "cloth", "cloth": {"size": [0.3, 0.3], "at": [0, 0.2, 0]}},
            extra
        ]})
    };
    let err = |extra: Value| core::parse_scene(&doc(extra).to_string()).err().map(|e| e.0).unwrap_or_default();
    let e = err(json!({"name": "band", "strap": {"around": "jar", "at": [0, 0.5, 0], "width": 0.01, "thickness": 0.003}}));
    assert!(e.contains("band: strap: around: no object \"jar\""), "{e}");
    let e = err(json!({"name": "pebble", "shape": {"op": "sphere", "radius": 0.01}, "scatter": {"count": 2, "on": "bowl"}}));
    assert!(e.contains("pebble: scatter: on: no object \"bowl\""), "{e}");
    let e = err(json!({"name": "cup", "shape": {"op": "sphere", "radius": 0.01}, "place": [{"onTop": {"target": "block#lid"}}]}));
    assert!(e.contains("block has no named parts"), "{e}");
    // A plate on the cloth whose outline crosses itself.
    let e = err(json!({"name": "plate", "shape": {"op": "extrude", "points": [[0, 0], [0.08, 0.05], [0.08, 0], [0.01, 0.07]], "depth": 0.01}, "place": [{"onTop": {"target": "cloth"}}]}));
    assert!(e.contains("crosses itself"), "{e}");
    // And a good scene still gets to the cloth's own mistake.
    let e = err(json!({"name": "plate", "shape": {"op": "sphere", "radius": 0.01}, "place": [{"onTop": {"target": "cloth"}}]}));
    assert!(e.contains("starts inside block"), "{e}");
}

/// A scene with cloth is kept whole too: read again, it comes back with the
/// fallen cloth and everything placed on it, and its .glb file is kept.
#[test]
fn a_scene_with_cloth_is_kept_with_its_fallen_cloth() {
    // A random spot, so no earlier run kept this one. (The table rounded: a
    // plain box is made in no time, and the timing below needs some making.)
    let x = 20.0 + (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos() / 100 % 100_000) as f64 * 1e-5;
    let doc = json!({"version": 2, "objects": [
        {"name": "table", "shape": {"op": "transform", "translate": [x, 0.5, 0], "child": {"op": "box", "size": [0.6, 0.04, 0.6], "round": 0.005}}},
        {"name": "cloth", "cloth": {"size": [0.8, 0.8], "at": [x, 0.53, 0], "spacing": 0.025}},
        {"name": "cup", "shape": {"op": "cylinder", "radius": 0.04, "height": 0.1}, "transform": {"translate": [x + 0.1, 0.0, 0.05]}, "place": [{"onTop": {"target": "cloth"}}]}
    ]});
    let surface = |s: &core::Scene| s.objects.iter().find(|o| o.name == "cloth").unwrap().cloth_surface.clone().expect("a fallen cloth");
    let t = std::time::Instant::now();
    let first = core::parse_scene(&doc.to_string()).unwrap();
    let glb_first = core::build_glb(&first).unwrap();
    let made = t.elapsed();
    let t = std::time::Instant::now();
    let second = core::parse_scene(&doc.to_string()).unwrap();
    let glb_second = core::build_glb(&second).unwrap();
    let kept = t.elapsed();
    assert_eq!(*surface(&first), *surface(&second));
    assert_eq!(first.placed, second.placed);
    assert_eq!(serde_json::to_string(&first).unwrap(), serde_json::to_string(&second).unwrap());
    assert!(glb_first == glb_second, "the same file");
    // Nothing fell, was placed or meshed again.
    assert!(kept * 4 < made, "kept {kept:?}, made {made:?}");
}

#[test]
fn a_cloth_hangs_from_a_strap_or_from_points() {
    // An apron hung flat against a wall: hanging from the start, held only by
    // the middle 20 cm of its top edge (a strap on a hook), it hangs down the
    // wall without swinging into a heap. A towel held at one point hangs below it.
    let doc = json!({"version": 2, "objects": [
        {"name": "wall", "shape": {"op": "transform", "translate": [0, 1, -0.05], "child": {"op": "box", "size": [3, 2, 0.1]}}},
        // A rail just in front of the cloths (which are 6 mm thick): they touch it.
        {"name": "rail", "shape": {"op": "capsule", "from": [-1, 1.6, 0.0205], "to": [1, 1.6, 0.0205], "radius": 0.005}},
        {"name": "apron", "cloth": {"size": [0.4, 0.6], "at": [-0.6, 1.6, 0.012], "hang": true, "pin": "back", "pinWidth": 0.2, "spacing": 0.025}},
        {"name": "towel", "cloth": {"size": [0.3, 0.4], "at": [0.6, 1.6, 0.012], "hang": true, "pinPoints": [[0.6, 1.6, 0.012]], "spacing": 0.025}}
    ]});
    let (s, b) = build(&doc);
    for name in ["apron", "towel"] {
        let c = b.iter().find(|o| o.name == name).unwrap();
        let (lo, hi) = bounds(c);
        // Down the wall's face: thin in z, from about its top down its length.
        assert!(hi.y < 1.63 && hi.y > 1.55, "{name}: {lo} {hi}");
        assert!(lo.z > -0.005 && hi.z < 0.12, "{name} stays off and near the wall: {lo} {hi}");
        assert!(lo.y < 1.2, "{name} hangs down: {lo} {hi}");
    }
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let check = core::check::check(&s, &mats, &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    // Held by their pins on the rail: neither floats (the rail does: it is not fixed to the wall here).
    let floating: Vec<&str> = check["floating"].as_array().unwrap().iter().map(|f| f["object"].as_str().unwrap()).collect();
    assert!(!floating.iter().any(|f| *f == "apron" || *f == "towel"), "{}", check["floating"]);
    // The strap's sides are free: the apron is narrower at the top than flat (its corners fall in).
    let placed = s.placed.join("\n");
    assert!(placed.contains("apron: cloth"), "{placed}");
}

#[test]
fn cloth_pin_options_are_checked() {
    let err = |cloth: Value| {
        let doc = json!({"version": 2, "objects": [{"name": "c", "cloth": cloth}]});
        core::parse_scene(&doc.to_string()).err().map(|e| e.0).unwrap_or_default()
    };
    let e = err(json!({"size": [1, 1], "at": [0, 1, 0], "pinWidth": 0.2}));
    assert!(e.contains("pinWidth holds part of an edge"), "{e}");
    let e = err(json!({"size": [1, 1], "at": [0, 1, 0], "pinPoints": [[3, 1, 0]]}));
    assert!(e.contains("pinPoints[0]") && e.contains("from the flat sheet"), "{e}");
}

#[test]
fn a_curtain_started_at_a_thick_rods_middle_hangs_touching_it() {
    // The held edge on the rod's middle line and the next row still inside the
    // rod (3 cm round, points 2.5 cm apart): not an error; the sheet moves out
    // of the rod, and hangs touching it, not a few mm off (called floating).
    let doc = json!({"version": 2, "objects": [
        {"name": "rod", "shape": {"op": "capsule", "from": [-0.4, 2, 0], "to": [0.4, 2, 0], "radius": 0.03}},
        {"name": "curtain", "cloth": {"size": [0.6, 0.8], "at": [0, 2, 0.4], "pin": "back", "spacing": 0.025}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let check = core::check::check(&s, &mats, &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    let touch = check["touching"].as_array().unwrap();
    assert!(touch.iter().any(|t| (t["a"] == "curtain" || t["b"] == "curtain") && (t["a"] == "rod" || t["b"] == "rod")), "{}", check["summary"]);
    let floating = check["floating"].as_array().unwrap();
    assert!(!floating.iter().any(|f| f["object"] == "curtain"), "{}", check["floating"]);
    // Something else in its way is still an error, naming it.
    let doc = json!({"version": 2, "objects": [
        {"name": "rod", "shape": {"op": "capsule", "from": [-0.4, 2, 0], "to": [0.4, 2, 0], "radius": 0.03}},
        {"name": "shelf", "shape": {"op": "transform", "translate": [0, 2, 0.5], "child": {"op": "box", "size": [1, 0.05, 0.2]}}},
        {"name": "curtain", "cloth": {"size": [0.6, 0.8], "at": [0, 2, 0.4], "pin": "back", "spacing": 0.025}}
    ]});
    let e = core::parse_scene(&doc.to_string()).err().map(|e| e.0).unwrap_or_default();
    assert!(e.contains("starts inside shelf"), "{e}");
}

#[test]
fn a_coat_held_at_points_closer_than_its_width_folds() {
    // A coat (62 cm wide) turned to face x, hung by three points on a hanger
    // only 34 cm wide. The held points move onto the pins, so the sheet gathers
    // between them, and a tiny start ripple lets it buckle: not a flat card.
    let pins = [[0.0, 2.03, 0.0], [0.0, 1.97, -0.17], [0.0, 1.97, 0.17]];
    let doc = json!({"version": 2, "objects": [
        {"name": "coat", "cloth": {"size": [0.62, 0.95], "at": [0, 2.03, 0], "turn": 90, "hang": true,
            "pinPoints": pins, "spacing": 0.025, "seconds": 2}}
    ]});
    let (_, b) = build(&doc);
    let c = b.iter().find(|o| o.name == "coat").unwrap();
    let (lo, hi) = bounds(c);
    // Its spread across the sheet (x, it faces x) is far more than its 6 mm thickness.
    assert!(hi.x - lo.x > 0.03, "coat stayed flat: {lo} {hi}");
    // Each pin holds the sheet: some point of the surface right at it.
    for p in pins {
        let p = glam::Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32);
        let near = c.mesh.positions.iter().map(|&q| glam::Vec3::from(q).distance(p)).fold(f32::INFINITY, f32::min);
        assert!(near < 0.012, "pin {p} is {near} from the coat");
    }
}

#[test]
fn a_curtain_put_into_a_side_wall_is_an_error_naming_the_wall_at_once() {
    // A curtain hung by its top edge, its outer 15 cm inside a side wall (and
    // well clear of its rod): it was taken for being in its rod down its whole
    // length, its held edge slid sideways out of the wall, and it fell for
    // minutes into a wad stretched five times over. It is the wall, said
    // before anything falls.
    let doc = json!({"version": 2, "objects": [
        {"name": "side_wall", "shape": {"op": "transform", "translate": [3.55, 2.1, -1.1], "child": {"op": "box", "size": [0.3, 4.2, 3.4]}}},
        {"name": "rod", "shape": {"op": "capsule", "from": [-3.4, 3.38, 0.3], "to": [3.4, 3.38, 0.3], "radius": 0.02}},
        {"name": "curtain", "cloth": {"size": [1.6, 2.95], "at": [2.75, 3.36, 0.335], "hang": true, "pin": "back"}}
    ]});
    let t = std::time::Instant::now();
    let e = core::parse_scene(&doc.to_string()).err().map(|e| e.0).unwrap_or_default();
    assert!(e.contains("curtain: cloth") && e.contains("starts inside side_wall"), "{e}");
    // The point said is on the sheet where it was put (not past its edge).
    let at: Vec<f32> = e.split('[').nth(1).unwrap().split(']').next().unwrap().split(',').map(|v| v.trim().parse().unwrap()).collect();
    assert!(at[0] >= 3.4 && at[0] <= 3.551 && (at[2] - 0.335).abs() < 1e-3, "{e}");
    assert!(t.elapsed().as_secs_f32() < 20.0, "took {:?}", t.elapsed());
}

#[test]
fn a_hanging_sheet_held_on_a_rods_front_face_keeps_its_width() {
    // A noren hung by its back edge exactly on the front of its rod (held points
    // touching it): the edge was moved out toward `at` (the middle of the top
    // edge), along itself, and the sheet came out 20 cm wide of 41, twisted
    // and stretched 40%. Now it moves out along the sheet toward its middle and
    // hangs flat at full width.
    let doc = json!({"version": 2, "objects": [
        {"name": "rod", "shape": {"op": "capsule", "from": [-0.5, 1.9, -1.51], "to": [0.5, 1.9, -1.51], "radius": 0.01}},
        {"name": "noren", "cloth": {"size": [0.41, 0.75], "at": [0, 1.9, -1.5], "hang": true, "pin": "back", "spacing": 0.012}}
    ]});
    let (s, b) = build(&doc);
    let noren = b.iter().find(|o| o.name == "noren").unwrap();
    let (lo, hi) = bounds(noren);
    assert!(hi.x - lo.x > 0.4, "width {lo} {hi}");
    assert!(hi.z - lo.z < 0.05, "twisted or folded: depth {lo} {hi}");
    assert!(hi.y < 1.9 && lo.y > 1.9 - 0.78, "height {lo} {hi}");
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let placed: Vec<&str> = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(!placed.iter().any(|p| p.contains("stretched")), "{placed:?}");
}

#[test]
fn a_held_edge_deep_in_a_beam_is_an_error() {
    // Only the held edge in something (a beam 30 cm deep over the sheet), the
    // free sheet hanging below it: not a holder.
    let doc = json!({"version": 2, "objects": [
        {"name": "beam", "shape": {"op": "transform", "translate": [0, 2.0, 0], "child": {"op": "box", "size": [2, 0.6, 0.4]}}},
        {"name": "banner", "cloth": {"size": [0.5, 2.0], "at": [0, 2.1, 0], "hang": true, "pin": "back", "spacing": 0.04}}
    ]});
    let e = core::parse_scene(&doc.to_string()).err().map(|e| e.0).unwrap_or_default();
    assert!(e.contains("banner: cloth") && e.contains("inside beam"), "{e}");
}

#[test]
fn cloths_apart_fall_side_by_side_and_come_out_as_alone() {
    // Two tablecloths on two tables far apart fall at once; each comes out as
    // it does with the other left out (and a third, right over the first, after
    // it, on it).
    let table = |x: f32| json!({"op": "transform", "translate": [x, 0.5, 0], "child": {"op": "box", "size": [0.6, 0.04, 0.4]}});
    let cloth = |x: f32, y: f32| json!({"size": [0.7, 0.5], "at": [x, y, 0], "spacing": 0.03});
    let both = json!({"version": 2, "objects": [
        {"name": "t1", "shape": table(0.0)}, {"name": "t2", "shape": table(5.0)},
        {"name": "c1", "cloth": cloth(0.0, 0.6)}, {"name": "c2", "cloth": cloth(5.0, 0.6)}, {"name": "c3", "cloth": cloth(0.0, 0.7)}
    ]});
    let alone = json!({"version": 2, "objects": [
        {"name": "t1", "shape": table(0.0)}, {"name": "t2", "shape": table(5.0)}, {"name": "c2", "cloth": cloth(5.0, 0.6)}
    ]});
    let (_, b) = build(&both);
    let (_, a) = build(&alone);
    let pos = |b: &[core::BuiltObject], n: &str| b.iter().find(|o| o.name == n).unwrap().mesh.positions.clone();
    assert_eq!(pos(&b, "c2"), pos(&a, "c2"));
    // The third lies on the first.
    let (lo1, hi1) = bounds(b.iter().find(|o| o.name == "c1").unwrap());
    let top3 = b.iter().find(|o| o.name == "c3").unwrap().mesh.positions.iter().filter(|p| p[0].abs() < 0.1 && p[2].abs() < 0.1).map(|p| p[1]).fold(0.0f32, f32::max);
    assert!(top3 > hi1.y - 0.001 && lo1.y < 0.52, "c3 top {top3}, c1 {lo1} {hi1}");
}

#[test]
fn a_curtain_a_little_off_its_rod_hangs_from_it() {
    // Pinned 5 mm in front of its rod (held up by a post): held, not floating
    // (one 3 mm off was only "a hair from what holds it up", one 5 mm off was
    // floating). A rope whose end is 1 cm off its hook too.
    let doc = json!({"version": 2, "objects": [
        {"name": "post", "shape": {"op": "transform", "translate": [0.45, 1.0, 0], "child": {"op": "box", "size": [0.05, 2.0, 0.05]}}},
        {"name": "rod", "shape": {"op": "capsule", "from": [-0.4, 1.9, 0], "to": [0.45, 1.9, 0], "radius": 0.01}},
        {"name": "curtain", "cloth": {"size": [0.5, 0.8], "at": [0, 1.9, 0.018], "hang": true, "pin": "back", "spacing": 0.025}},
        {"name": "cord", "rope": {"from": [0.45, 1.5, 0.035], "to": [0.45, 1.2, 0.035], "length": 0.4, "radius": 0.004}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let check = core::check::check(&s, &mats, &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    let floating = check["floating"].as_array().unwrap();
    assert!(floating.is_empty(), "{}", check["floating"]);
    let hair = check["nearlyHeld"].as_array().map(|a| a.len()).unwrap_or(0);
    assert_eq!(hair, 0, "{}", check["nearlyHeld"]);
}
