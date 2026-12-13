//! Warnings, checks and errors found noisy, wrong or missing in round 10.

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

fn object<'a>(r: &'a Value, path: &str) -> &'a Value {
    r["objects"].as_array().unwrap().iter().find(|o| o["path"] == path).unwrap_or_else(|| panic!("no {path} in {r}"))
}

fn warnings(r: &Value, path: &str) -> String {
    object(r, path)["warnings"].to_string()
}

fn all_warnings(r: &Value) -> String {
    r["objects"].as_array().unwrap().iter().map(|o| o["warnings"].to_string()).collect::<Vec<_>>().join("\n")
}

fn at(t: [f32; 3], child: Value) -> Value {
    json!({"op": "transform", "translate": t, "child": child})
}

fn bx(size: [f32; 3]) -> Value {
    json!({"op": "box", "size": size})
}

/// A wheel set: a disc on each end of an axle (not one plain primitive).
fn wheelset() -> Value {
    let disc = json!({"op": "transform", "rotate": [0, 0, 90], "child": {"op": "cylinder", "radius": 0.3, "height": 0.05}});
    json!({"op": "union", "children": [
        at([0.3, 0.0, 0.0], disc.clone()),
        at([-0.3, 0.0, 0.0], disc),
        {"op": "transform", "rotate": [0, 0, 90], "child": {"op": "cylinder", "radius": 0.04, "height": 0.6}}
    ]})
}

/// A frame with three axle bones, its wheel sets attached one to each.
fn chassis(blend: f32) -> Value {
    let wheel = |k: usize, z: f32| json!({"name": format!("driver_{k}"), "attach": format!("axle_{k}"), "voxelSize": 0.02,
        "transform": {"translate": [0, 0.3, z]}, "shape": wheelset()});
    json!({"version": 2, "objects": [{
        "name": "chassis", "voxelSize": 0.02,
        "shape": at([0.0, 0.6, 0.0], json!({"op": "box", "size": [0.5, 0.1, 2.0], "name": "frames"})),
        "skeleton": {"blend": blend, "bones": [
            {"name": "frame", "head": [0, 0.6, -1], "tail": [0, 0.6, 1], "parts": ["frames"]},
            {"name": "axle_1", "parent": "frame", "head": [0, 0.3, 0.7], "tail": [0.5, 0.3, 0.7]},
            {"name": "axle_2", "parent": "frame", "head": [0, 0.3, 0.0], "tail": [0.5, 0.3, 0.0]},
            {"name": "axle_3", "parent": "frame", "head": [0, 0.3, -0.7], "tail": [0.5, 0.3, -0.7]}
        ]},
        "children": [wheel(1, 0.7), wheel(2, 0.0), wheel(3, -0.7)]
    }]})
}

#[test]
fn copies_attached_to_different_bones_share_one_mesh() {
    let r = inspect(&chassis(0.005));
    assert_eq!(object(&r, "chassis/driver_2")["sameMeshAs"], "chassis/driver_1", "{}", object(&r, "chassis/driver_2"));
    assert_eq!(object(&r, "chassis/driver_3")["sameMeshAs"], "chassis/driver_1");
    assert!(!all_warnings(&r).contains("made and meshed on its own"), "{}", all_warnings(&r));
}

#[test]
fn a_small_blend_on_stiff_machine_parts_is_not_warned() {
    // README: machines want `skeleton(...).blend(0.005)`; the frame's surface
    // belongs to its bone alone, so nothing snaps.
    let r = inspect(&chassis(0.005));
    assert!(!warnings(&r, "chassis").contains("under one voxel"), "{}", warnings(&r, "chassis"));
}

#[test]
fn a_small_blend_where_two_bones_share_a_surface_is_warned() {
    // One bar, half on each bone: the skin snaps from one to the other.
    let doc = json!({"version": 2, "objects": [{
        "name": "arm", "voxelSize": 0.02,
        "shape": {"op": "union", "children": [
            at([0.25, 0.0, 0.0], json!({"op": "box", "size": [0.5, 0.1, 0.1], "name": "upper"})),
            at([-0.25, 0.0, 0.0], json!({"op": "box", "size": [0.5, 0.1, 0.1], "name": "lower"}))
        ]},
        "skeleton": {"blend": 0.005, "bones": [
            {"name": "up", "head": [0.5, 0, 0], "tail": [0, 0, 0], "parts": ["upper"]},
            {"name": "low", "parent": "up", "head": [0, 0, 0], "tail": [-0.5, 0, 0], "parts": ["lower"]}
        ]}
    }]});
    let w = warnings(&inspect(&doc), "arm");
    assert!(w.contains("under one voxel") && w.contains("snaps"), "{w}");
}

#[test]
fn shapes_written_under_other_def_names_say_so() {
    // Two defs alike in all but their names: the reason given is that, not
    // the parents' settings.
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02},
        "defs": {"shape0": wheelset(), "shape1": wheelset()},
        "objects": [
            {"name": "a", "shape": {"op": "ref", "def": "shape0"}},
            {"name": "b", "transform": {"translate": [2, 0, 0]}, "shape": {"op": "ref", "def": "shape1"}}
        ]});
    let w = all_warnings(&inspect(&doc));
    assert!(w.contains("written differently"), "{w}");
    assert!(!w.contains("parent groups"), "{w}");
}

#[test]
fn left_and_right_parts_on_different_bones_are_not_compared() {
    // Rods on cranks set 90 degrees apart: one further forward at rest.
    let mut doc = chassis(0.02);
    let rod = |s: &str, z: f32, bone: &str| json!({"name": format!("rod_{s}"), "attach": bone, "voxelSize": 0.02,
        "transform": {"translate": [if s == "l" { 0.4 } else { -0.4 }, 0.3, z]}, "shape": bx([0.05, 0.05, 1.2])});
    let kids = doc["objects"][0]["children"].as_array_mut().unwrap();
    kids.push(rod("l", 0.1, "axle_1"));
    kids.push(rod("r", -0.1, "axle_2"));
    let r = inspect(&doc);
    assert!(!all_warnings(&r).contains("symmetry: rod_l"), "{}", all_warnings(&r));
    // On one bone, the same pair is still compared.
    let kids = doc["objects"][0]["children"].as_array_mut().unwrap();
    kids.retain(|k| !k["name"].as_str().unwrap().starts_with("rod_"));
    kids.push(rod("l", 0.1, "axle_1"));
    kids.push(rod("r", -0.1, "axle_1"));
    assert!(all_warnings(&inspect(&doc)).contains("symmetry: rod_l"));
}

fn painted(region: Value, cover: bool) -> Value {
    json!({"version": 2, "settings": {"voxelSize": 0.006}, "materials": {"ink": {"color": "#111111"}}, "objects": [{
        "name": "fish",
        "shape": {"op": "paint", "cover": cover, "child": {"op": "box", "size": [0.4, 0.2, 0.2], "round": 0.02},
            "region": {"op": "material", "material": "ink", "child": region}}
    }]})
}

#[test]
fn a_round_spot_is_not_a_slab_lying_on_a_face() {
    // Balls painted onto a body (a koi's spots), their middles on its top.
    let spots = json!({"op": "union", "children": [
        at([0.05, 0.1, 0.0], json!({"op": "sphere", "radius": 0.07})),
        at([-0.1, 0.1, 0.03], json!({"op": "sphere", "radius": 0.05}))
    ]});
    let w = warnings(&inspect(&painted(spots, false)), "fish");
    assert!(!w.contains("lies flat along a face"), "{w}");
}

#[test]
fn tape_meant_to_cover_a_face_can_say_so() {
    // Stripes every 0.1 across a panel 2.4 wide; the end ones lie on its
    // side faces. Warned, unless the paint says it is meant to cover faces.
    let doc = |cover: bool| json!({"version": 2, "materials": {"tape": {"color": "#f0c010"}}, "settings": {"voxelSize": 0.02}, "objects": [{
        "name": "panel",
        "shape": {"op": "paint", "cover": cover, "child": bx([2.4, 1.0, 0.4]),
            "region": {"op": "material", "material": "tape", "child": {"op": "repeat", "spacing": [0.1, 0, 0], "count": [25, 1, 1], "child": bx([0.02, 2.0, 2.0])}}}
    }]});
    let w = warnings(&inspect(&doc(false)), "panel");
    assert!(w.contains("lies flat along a face") && w.contains("cover: true"), "{w}");
    let w = warnings(&inspect(&doc(true)), "panel");
    assert!(!w.contains("lies flat along a face"), "{w}");
}

#[test]
fn a_small_paint_region_on_a_big_object_is_found() {
    // Gauge ticks 4 mm wide on a 2 m plate: the spread spots missed them.
    let ticks = json!({"op": "union", "children": (0..9).map(|k| at([-0.1 + k as f32 * 0.025, 0.0, 0.004], bx([0.004, 0.02, 0.02]))).collect::<Vec<_>>()});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.005}, "materials": {"ink": {"color": "#111111"}}, "objects": [{
        "name": "backhead",
        "shape": {"op": "paint", "child": bx([2.0, 1.4, 0.02]), "region": {"op": "material", "material": "ink", "child": ticks}}
    }]});
    let w = warnings(&inspect(&doc), "backhead");
    assert!(!w.contains("touches none of the surface"), "{w}");
}

#[test]
fn a_thin_drawing_as_a_paint_region_is_not_said_to_mesh_ragged() {
    let drawing = json!({"op": "transform", "rotate": [90, 0, 0], "child": {"op": "drawing", "depth": 0.02, "lines": [[[-0.3, 0, 0.03], [0.3, 0, 0.03]]]}});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.03}, "materials": {"tape": {"color": "#f0c010"}}, "objects": [{
        "name": "floor",
        "shape": {"op": "paint", "child": bx([2.0, 0.1, 2.0]), "region": {"op": "material", "material": "tape", "child": at([0.0, 0.05, 0.0], drawing)}}
    }]});
    let w = warnings(&inspect(&doc), "floor");
    assert!(!w.contains("drawing"), "{w}");
}

#[test]
fn a_size_just_past_the_usual_is_no_news() {
    assert!(core::sanity::size_warning("coin", 0.0455).is_none());
    assert!(core::sanity::size_warning("coin", 0.09).is_some());
}

#[test]
fn a_name_in_the_plural_is_many_pieces_on_purpose() {
    let balls = json!({"op": "union", "children": [
        {"op": "sphere", "radius": 0.05},
        at([0.3, 0.0, 0.0], json!({"op": "sphere", "radius": 0.05})),
        at([0.0, 0.3, 0.0], json!({"op": "sphere", "radius": 0.05}))
    ]});
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "sparks", "shape": balls.clone()},
        {"name": "lump", "transform": {"translate": [3, 0, 0]}, "shape": balls}
    ]});
    let r = inspect(&doc);
    assert!(!warnings(&r, "sparks").contains("separate pieces"), "{}", warnings(&r, "sparks"));
    assert!(warnings(&r, "lump").contains("separate pieces"));
    assert!(core::sanity::plural_name("roof_planks") && core::sanity::plural_name("coals_glow") && core::sanity::plural_name("chimneys"));
    assert!(!core::sanity::plural_name("glass") && !core::sanity::plural_name("lens") && !core::sanity::plural_name("chassis"));
}

#[test]
fn radial_repeat_of_a_shape_on_its_axis_is_warned() {
    // A spoke moved along the copy axis (Y) instead of out along X.
    let doc = |t: [f32; 3]| json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [{
        "name": "hub", "shape": {"op": "radialRepeat", "count": 8, "child": at(t, bx([0.4, 0.02, 0.03]))}
    }]});
    let w = all_warnings(&inspect(&doc([0.0, 0.1, 0.0])));
    assert!(w.contains("sits on that axis") && w.contains("move the shape out"), "{w}");
    let w = all_warnings(&inspect(&doc([0.25, 0.0, 0.0])));
    assert!(!w.contains("sits on that axis"), "{w}");
    // A round hub on the axis is the same in every copy: nothing said.
    let hub = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [{
        "name": "hub", "shape": {"op": "radialRepeat", "count": 8, "child": {"op": "cylinder", "radius": 0.1, "height": 0.1}}
    }]});
    assert!(!all_warnings(&inspect(&hub)).contains("sits on that axis"));
}

#[test]
fn a_sealed_hollow_names_the_cut_that_stops_short() {
    // A shelled box opened by a cut that does not reach through its floor.
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [{
        "name": "hood", "shape": {"op": "subtract",
            "base": {"op": "shell", "thickness": 0.06, "child": bx([1.0, 0.8, 0.8])},
            "cuts": [at([0.0, -0.33, 0.0], bx([0.6, 0.04, 0.6]))]}
    }]});
    let w = warnings(&inspect(&doc), "hood");
    assert!(w.contains("hollow space") && w.contains("the cut (box)") && w.contains("does not open it"), "{w}");
}

#[test]
fn check_suggests_layered_for_many_overlaps_inside_one_rigged_object() {
    let part = |n: &str, x: f32| json!({"name": n, "attach": "root", "voxelSize": 0.02, "transform": {"translate": [x, 0.5, 0]}, "shape": bx([0.3, 0.2, 0.2])});
    let doc = json!({"version": 2, "objects": [{
        "name": "dog", "voxelSize": 0.02,
        "shape": at([0.0, 1.5, 0.0], json!({"op": "box", "size": [0.4, 0.2, 0.2], "name": "body"})),
        "skeleton": {"bones": [{"name": "root", "head": [0, 1.5, 0], "tail": [0, 1.8, 0], "parts": ["body"]}]},
        "children": [part("hip", 0.0), part("thigh", 0.2), part("shin", 0.4), part("foot", 0.6)]
    }]});
    let r = check(&doc);
    let s = r["summary"].to_string();
    assert!(s.contains(".layered()") && s.contains("parts of dog"), "{s}");
    let mut layered = doc.clone();
    layered["objects"][0]["layered"] = json!(true);
    let s = check(&layered)["summary"].to_string();
    assert!(!s.contains("parts of dog"), "{s}");
}

#[test]
fn on_top_of_an_object_is_its_own_shape_and_slash_star_takes_its_children() {
    // A hull with a cabin (its child) standing on it; a crate dropped onto
    // "hull" lands on the hull's deck, onto "hull/*" on the cabin's roof.
    let doc = |target: &str| json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "hull", "shape": at([0.0, 0.5, 0.0], bx([2.0, 1.0, 1.0])),
         "children": [{"name": "cabin", "shape": at([0.0, 1.25, 0.0], bx([0.8, 0.5, 0.8]))}]},
        {"name": "crate", "transform": {"translate": [0, 3, 0]}, "shape": bx([0.2, 0.2, 0.2]), "place": [{"onTop": {"target": target}}]}
    ]});
    let y = |s: &core::ir::Scene| s.objects.iter().find(|o| o.name == "crate").unwrap().transform.translate[1];
    let own = y(&scene(&doc("hull")));
    let all = y(&scene(&doc("hull/*")));
    // Only the hull counts for onTop("hull"): the crate comes down through
    // the cabin onto the deck (y = 1.1).
    assert!((own - 1.1).abs() < 0.01, "on the deck: {own}");
    assert!((all - 1.6).abs() < 0.01, "on the cabin roof: {all}");
    assert!(own < all, "{own} vs {all}");
}
