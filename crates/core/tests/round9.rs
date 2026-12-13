//! Warnings, checks and errors found noisy, wrong or missing in round 9.

use codeto3d_core as core;
use serde_json::{json, Value};

fn scene(doc: &Value) -> core::ir::Scene {
    core::parse_scene(&doc.to_string()).unwrap()
}

fn inspect(doc: &Value) -> Value {
    serde_json::from_str(&core::inspect_json(&scene(doc)).unwrap()).unwrap()
}

fn check(doc: &Value) -> Value {
    serde_json::from_str(&core::check_json(&scene(doc), None, None).unwrap()).unwrap()
}

fn warnings(r: &Value, path: &str) -> String {
    let o = r["objects"].as_array().unwrap().iter().find(|o| o["path"] == path).unwrap_or_else(|| panic!("no {path}"));
    o["warnings"].to_string()
}

fn at(t: [f32; 3], child: Value) -> Value {
    json!({"op": "transform", "translate": t, "child": child})
}

fn bx(size: [f32; 3]) -> Value {
    json!({"op": "box", "size": size})
}

#[test]
fn a_warning_that_lists_places_is_said_once_for_all_its_objects() {
    // 40 ferns with thin walls, each its own places: one line, naming them.
    let objects: Vec<Value> = (0..5)
        .map(|k| {
            json!({"path": format!("fern_{k}"), "warnings": [format!(
                "walls thinner than about 1.5 voxels in {} area(s), about 8.{k} mm thick (voxel 0.008): around [{k}.5, 0.2, -6.7] size [0.09, 0.05, 0.18]; around [{k}.2, 0.2, -6.7] size [0.04, 0.02, 0.1]. Walls this thin break up into ragged bits, holes or a string of beads. Make them at least 2 voxels thick (0.016), or lower this object's voxelSize",
                4 + k % 2
            )]})
        })
        .chain((0..3).map(|k| {
            json!({"path": format!("post_{k}"), "warnings": [format!(
                "object is made of 3 separate pieces that do not touch, or touch only along a line or at a point: 3404 triangles at [{k}.29, 1.4, 0.0] size [4.7, 1.1, 1.8]; 56 triangles at [6.1, 1.6, -0.9] size [0.18, 0.12, 0.1]; 40 triangles at [6.2, 1.6, -0.9] size [0.18, 0.12, 0.1]. If they are meant to be apart (a pair of eyes), say so with pieces(3); otherwise move or grow parts until they overlap"
            )]})
        }))
        .chain((0..2).map(|k| {
            json!({"path": format!("lamp_{k}"), "warnings": [format!(
                "{} copies of this shape share one mesh in the .glb but each get their own baked pictures, because material \"m{k}\": layer \"night\" (its pattern is laid in world space). Copies share one set of pictures too when their materials have only part-space patterns (no layers, wear, dirt or pictures)",
                2 + k
            )]})
        }))
        .collect();
    let mut r = json!({"objects": objects});
    core::inspect::group_repeated(&mut r);
    let rep = r["repeated"].as_array().unwrap_or_else(|| panic!("nothing grouped: {r}"));
    let says: Vec<&str> = rep.iter().map(|g| g["says"].as_str().unwrap()).collect();
    let thin = says.iter().find(|s| s.contains("walls thinner")).unwrap_or_else(|| panic!("{says:?}"));
    assert!(thin.starts_with("on 5 objects (fern_0, fern_1"), "{thin}");
    assert!(!thin.contains('['), "places are left to each object's own warning: {thin}");
    assert!(thin.contains("4 to 5 area(s)"), "{thin}");
    let pieces = says.iter().find(|s| s.contains("separate pieces")).unwrap_or_else(|| panic!("{says:?}"));
    assert!(pieces.starts_with("on 3 objects"), "{pieces}");
    assert!(pieces.contains("pieces(3)"), "{pieces}");
    let copies = says.iter().find(|s| s.contains("share one mesh")).unwrap_or_else(|| panic!("{says:?}"));
    assert!(copies.starts_with("on 2 objects (lamp_0, lamp_1)"), "{copies}");
    // Every warning stands for one item, so the summary says it only there.
    assert_eq!(rep.iter().map(|g| g["items"].as_array().unwrap().len()).sum::<usize>(), 10);
}

#[test]
fn a_tapered_blade_tip_is_not_a_thin_wall_but_a_thin_plate_is() {
    // Grass blades: capsules from 2.5 cm down to 2 mm, at cells of 8 mm.
    let blades: Vec<Value> = (0..6)
        .map(|k| {
            let a = k as f32 * 1.05;
            json!({"op": "capsule", "from": [0, 0, 0], "to": [a.cos() * 0.12, 0.5, a.sin() * 0.12], "radius": 0.025, "radiusEnd": 0.002})
        })
        .collect();
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.008}, "objects": [
        {"name": "tuft", "shape": {"op": "union", "children": blades}, "voxelSize": 0.008},
        {"name": "sheet", "voxelSize": 0.008, "shape": at([1.0, 0.0, 0.0], json!({"op": "subtract",
            "base": {"op": "cone", "bottomRadius": 0.3, "topRadius": 0.3, "height": 0.6},
            "cuts": [{"op": "transform", "translate": [0, 0.05, 0], "child": {"op": "cone", "bottomRadius": 0.293, "topRadius": 0.293, "height": 0.6}}]}))}
    ]});
    let r = inspect(&doc);
    assert!(!warnings(&r, "tuft").contains("walls thinner"), "{}", warnings(&r, "tuft"));
    assert!(warnings(&r, "sheet").contains("walls thinner"), "{}", warnings(&r, "sheet"));
}

#[test]
fn parts_that_only_touch_but_both_sit_in_a_third_are_held() {
    // Two blocks meeting edge to edge (a line), both pierced by a post: held by
    // the post. Without the post they are said.
    let tiers = json!({"op": "union", "children": [
        at([-0.1, 1.0, 0.0], bx([0.2, 0.2, 0.4])),
        at([0.1, 1.2, 0.0], bx([0.2, 0.2, 0.4]))
    ]});
    let post = at([0.0, 1.0, 0.0], json!({"op": "cylinder", "radius": 0.03, "height": 1.0}));
    let held = json!({"op": "union", "children": [post, tiers.clone()]});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "pine", "shape": held},
        {"name": "loose", "shape": at([2.0, 0.0, 0.0], tiers)}
    ]});
    let r = inspect(&doc);
    assert!(!warnings(&r, "pine").contains("only touch along a line"), "{}", warnings(&r, "pine"));
    assert!(warnings(&r, "loose").contains("only touch along a line"), "{}", warnings(&r, "loose"));
}

#[test]
fn set_into_a_group_with_a_star_works_and_a_name_matching_nothing_is_an_error() {
    let deck = json!({"name": "deck_a", "children": [
        {"name": "planks", "shape": at([0.0, 0.5, 0.0], bx([2.0, 0.1, 2.0]))}
    ]});
    let hut = |into: &str| json!({"name": "hut", "shape": at([0.0, 0.8, 0.0], bx([0.6, 0.6, 0.6])), "setInto": [into]});
    let r = check(&json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [deck.clone(), hut("deck_a/*")]}));
    assert_eq!(r["overlaps"].as_array().unwrap().len(), 0, "{}", r["summary"]);
    assert_eq!(r["setInto"].as_array().unwrap().len(), 1, "{}", r["summary"]);
    let e = core::parse_scene(&json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [deck, hut("deck_b/*")]}).to_string()).map(|_| ()).unwrap_err();
    assert!(e.0.contains("setInto(\"deck_b\")") && e.0.contains("no object"), "{}", e.0);
}

#[test]
fn on_top_inside_a_group_means_the_nearest_sibling_and_a_negative_gap_is_meant() {
    // Two groups, each with a table and a lamp on "table": no "could mean".
    let room = |name: &str, x: f32| {
        json!({"name": name, "transform": {"translate": [x, 0, 0]}, "children": [
            {"name": "table", "shape": at([0.0, 0.5, 0.0], bx([1.0, 0.1, 1.0]))},
            {"name": "lamp", "shape": at([0.0, 1.0, 0.0], bx([0.1, 0.1, 0.1])), "place": [{"onTop": {"target": "table", "gap": -0.01}}]},
            {"name": "plant", "shape": at([0.3, 0.7, 0.0], bx([0.1, 0.1, 0.1])), "place": [{"against": {"target": "table", "dir": [0, -1, 0], "gap": -0.02}}]}
        ]})
    };
    let r = check(&json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [room("a", 0.0), room("b", 3.0)]}));
    // The lamps and plants are sunk into their own tables, on purpose.
    assert_eq!(r["overlaps"].as_array().unwrap().len(), 0, "{}", r["summary"]);
    let meant: Vec<String> = r["setInto"].as_array().unwrap().iter().map(|v| format!("{} {}", v["a"], v["b"])).collect();
    assert_eq!(meant.len(), 4, "{meant:?}");
    assert!(meant.iter().all(|m| m.contains("a/table") && m.contains("\"a/") || m.contains("b/table") && m.contains("\"b/")), "{meant:?}");
}

#[test]
fn a_paint_region_that_touches_nothing_and_a_slab_flat_on_a_face_are_said() {
    let g = json!({"op": "material", "material": "gravel", "child": at([0.0, 3.0, 0.0], bx([0.5, 0.5, 0.5]))});
    let away = json!({"op": "paint", "child": bx([1.0, 0.2, 1.0]), "region": g});
    // Joint slabs every 0.1 across a wall 2.4 wide; the end ones lie exactly
    // on its side faces at x = -1.2 and 1.2.
    let joints = json!({"op": "material", "material": "mortar", "child": {"op": "repeat", "spacing": [0.1, 0, 0], "count": [25, 1, 1], "child": bx([0.02, 2.0, 2.0])}});
    let wall = json!({"op": "paint", "child": bx([2.4, 1.0, 0.4]), "region": joints});
    let doc = json!({"version": 2, "materials": {"gravel": {"color": "#999999"}, "mortar": {"color": "#555555"}}, "settings": {"voxelSize": 0.02}, "objects": [
        {"name": "ramp", "transform": {"translate": [0, 0.2, 0]}, "shape": away},
        {"name": "wall", "transform": {"translate": [4, 0.6, 0]}, "shape": wall}
    ]});
    let r = inspect(&doc);
    assert!(warnings(&r, "ramp").contains("touches none of the surface"), "{}", warnings(&r, "ramp"));
    assert!(warnings(&r, "wall").contains("lies flat along a face"), "{}", warnings(&r, "wall"));
    // Joints that only cross faces are fine.
    let crossing = json!({"op": "material", "material": "mortar", "child": {"op": "repeat", "spacing": [0.1, 0, 0], "count": [24, 1, 1], "child": bx([0.02, 2.0, 2.0])}});
    let ok = json!({"op": "paint", "child": bx([2.4, 1.0, 0.4]), "region": crossing});
    let doc = json!({"version": 2, "materials": {"mortar": {"color": "#555555"}}, "settings": {"voxelSize": 0.02}, "objects": [
        {"name": "wall", "transform": {"translate": [0, 0.6, 0]}, "shape": ok}
    ]});
    let r = inspect(&doc);
    assert!(!warnings(&r, "wall").contains("paint region"), "{}", warnings(&r, "wall"));
}

#[test]
fn a_crossing_outline_is_found_before_any_placing() {
    // A post placed on a cloth-free floor, and a rack whose outline crosses
    // itself: the error comes from the first checks, naming the rack.
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [
        {"name": "floor", "shape": at([0.0, 0.05, 0.0], bx([4.0, 0.1, 4.0]))},
        {"name": "rack", "shape": {"op": "extrude", "points": [[0, 0], [2, 2], [2, 0], [0, 1]], "depth": 0.1}}
    ]});
    let e = core::parse_scene(&doc.to_string()).map(|_| ()).unwrap_err();
    assert!(e.0.contains("rack") && e.0.contains("crosses itself"), "{}", e.0);
}

#[test]
fn voxel_size_is_in_world_meters_after_scaling_and_is_said_so() {
    // A shape 1 unit tall scaled 8x, with cells meant in its own units.
    let tree = json!({"op": "transform", "scale": [8, 8, 8], "child": json!({"op": "cylinder", "radius": 0.3, "height": 1.0})});
    let doc = json!({"version": 2, "objects": [{"name": "tree", "shape": tree, "voxelSize": 0.008}]});
    let r = inspect(&doc);
    assert!(warnings(&r, "tree").contains("in world meters, after scaling"), "{}", warnings(&r, "tree"));
}

#[test]
fn overlaps_that_look_built_in_come_after_real_problems() {
    // A beam through a wall (built in), a sack sunk 2 cm into the floor (may be
    // a mistake), and a lamp floating: the lamp first.
    let b = |name: &str, size: [f32; 3], t: [f32; 3]| json!({"name": name, "shape": at(t, bx(size))});
    let r = check(&json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        b("floor", [4.0, 0.1, 4.0], [0.0, 0.05, 0.0]),
        b("wall", [0.1, 2.0, 3.0], [0.0, 1.1, 0.0]),
        b("beam", [1.0, 0.1, 0.1], [0.0, 1.5, 0.0]),
        b("sack", [0.3, 0.4, 0.3], [1.2, 0.28, 0.0]),
        b("lamp", [0.1, 0.1, 0.1], [-1.2, 1.5, 1.0])
    ]}));
    let summary: Vec<&str> = r["summary"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    let pos = |t: &str| summary.iter().position(|l| l.starts_with(t)).unwrap_or_else(|| panic!("no {t}: {summary:#?}"));
    assert!(pos("floating:") < pos("overlaps:"), "{summary:#?}");
    assert!(pos("overlaps:") < pos("overlaps that look built in"), "{summary:#?}");
    let built: Vec<&Value> = r["overlaps"].as_array().unwrap().iter().filter(|o| o["builtIn"] == true).collect();
    assert_eq!(built.len(), 1, "{summary:#?}");
    assert!(built[0]["a"] == "wall" || built[0]["b"] == "wall", "{built:?}");
    assert!(summary[0].contains("(1 may be mistakes, 1 look built in)") || summary[0].contains("may be mistakes"), "{}", summary[0]);
}
