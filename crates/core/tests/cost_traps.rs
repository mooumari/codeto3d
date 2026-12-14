//! Shapes that cost far more triangles or time than they look (model rounds,
//! round 7): copies of flat boxes, thin roundings, flattened ripples, thin
//! strings.

use codeto3d_core as core;
use core::BuiltObject;
use glam::Vec3;
use serde_json::json;

fn build(scene: serde_json::Value) -> Vec<BuiltObject> {
    let scene = core::parse_scene(&scene.to_string()).unwrap();
    let mats = core::Materials::from_scene(&scene).unwrap();
    core::build_objects(&scene, &mats).unwrap()
}

fn one(shape: serde_json::Value, voxel: f32) -> BuiltObject {
    build(json!({ "version": 2, "objects": [{ "name": "x", "voxelSize": voxel, "shape": shape }] })).remove(0)
}

fn extent(o: &BuiltObject) -> (Vec3, Vec3) {
    o.mesh.positions.iter().map(|p| Vec3::from(*p)).fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)))
}

fn boxed(size: [f32; 3], at: [f32; 3]) -> serde_json::Value {
    json!({ "op": "transform", "translate": at, "child": { "op": "box", "size": size } })
}

#[test]
fn repeated_and_mirrored_boxes_are_made_exactly_like_separate_ones() {
    // A row of ribs and four corner posts on a slab, written as copies...
    let copies = json!({ "op": "union", "children": [
        { "op": "box", "size": [5.0, 2.0, 2.0] },
        { "op": "repeat", "spacing": [0.3, 0, 0], "count": [12, 1, 1], "child": { "op": "box", "size": [0.12, 1.9, 2.1] } },
        { "op": "mirror", "axes": "xz", "child": boxed([0.16, 2.2, 0.16], [2.42, 0.0, 0.92]) },
    ]});
    // ...and as separate boxes.
    let mut parts = vec![json!({ "op": "box", "size": [5.0, 2.0, 2.0] })];
    for i in 0..12 {
        parts.push(boxed([0.12, 1.9, 2.1], [-1.65 + 0.3 * i as f32, 0.0, 0.0]));
    }
    for sx in [-1.0f32, 1.0] {
        for sz in [-1.0f32, 1.0] {
            parts.push(boxed([0.16, 2.2, 0.16], [sx * 2.42, 0.0, sz * 0.92]));
        }
    }
    let separate = json!({ "op": "union", "children": parts });
    let a = one(copies, 0.06);
    let b = one(separate, 0.06);
    // (Made on the grid it was thousands of triangles.)
    assert_eq!(a.mesh.triangle_count(), b.mesh.triangle_count());
    assert!(a.mesh.triangle_count() < 1000, "{}", a.mesh.triangle_count());
    let (ea, eb) = (extent(&a), extent(&b));
    assert!((ea.0 - eb.0).abs().max_element() < 1e-4 && (ea.1 - eb.1).abs().max_element() < 1e-4, "{ea:?} {eb:?}");
}

#[test]
fn a_mirrored_box_across_the_plane_keeps_only_its_plus_side() {
    // From x = -0.2 to 0.4: the mirror keeps 0..0.4 and copies it, -0.4..0.4.
    let o = one(json!({ "op": "mirror", "axes": "x", "child": boxed([0.6, 0.3, 0.3], [0.1, 0.0, 0.0]) }), 0.02);
    let (lo, hi) = extent(&o);
    assert!((lo.x + 0.4).abs() < 1e-4 && (hi.x - 0.4).abs() < 1e-4, "{lo} {hi}");
    assert!(o.mesh.triangle_count() <= 24, "{}", o.mesh.triangle_count());
}

#[test]
fn a_ring_of_boxes_is_made_exactly() {
    let o = one(json!({ "op": "radialRepeat", "count": 8, "child": boxed([0.1, 0.2, 0.1], [0.5, 0.0, 0.0]) }), 0.02);
    // 8 boxes of 12 triangles, apart.
    assert_eq!(o.mesh.triangle_count(), 96);
    let (lo, hi) = extent(&o);
    assert!((hi.x - 0.55).abs() < 1e-4 && (lo.x + 0.55).abs() < 1e-4, "{lo} {hi}");
}

#[test]
fn ripples_flattened_by_simplifying_warn_and_kept_ones_do_not() {
    let water = |tol: Option<f32>| {
        let mut o = json!({ "name": "water", "voxelSize": 0.2,
            "shape": { "op": "displace", "amplitude": 0.07, "frequency": 0.55, "seed": 3,
                "child": { "op": "box", "size": [24, 3, 12] } } });
        if let Some(t) = tol {
            o["tolerance"] = json!(t);
        }
        build(json!({ "version": 2, "objects": [o] })).remove(0)
    };
    let flat = water(None);
    assert!(flat.thin.iter().any(|w| w.contains("mostly flattened") && w.contains(".tolerance(0.014)")), "{:?}", flat.thin);
    let kept = water(Some(0.014));
    assert!(kept.thin.iter().all(|w| !w.contains("flattened")), "{:?}", kept.thin);
    assert!(kept.mesh.triangle_count() > flat.mesh.triangle_count());
}

#[test]
fn a_thin_round_says_about_how_many_triangles_it_costs() {
    // (Cut by a big box, so the grid makes it: a rounded box alone is made
    // from its shape, with no strips.)
    let o = one(json!({ "op": "intersect", "children": [{ "op": "box", "size": [6.3, 0.6, 10.6], "round": 0.03 }, { "op": "box", "size": [50, 50, 50] }] }), 0.06);
    let w = o.thin.iter().find(|w| w.contains("rounded edge")).expect("warned");
    // Edges 69.3 long in all: about 4,600 triangles (it makes 4,268).
    assert!(w.contains("about 4600 extra triangles"), "{w}");
    assert!(o.mesh.triangle_count() > 2000 && o.mesh.triangle_count() < 9000, "{}", o.mesh.triangle_count());
}

/// A string 3.5 mm thick sagging over 4.5 m, as `tube` makes it (one capsule
/// per step of the smoothed path).
fn string_pieces(z: f32) -> Vec<serde_json::Value> {
    let n = 16;
    let p = |i: usize| {
        let t = i as f32 / n as f32;
        let x = -2.25 + 4.5 * t;
        [x, 1.2 - 0.012 * (1.0 - (2.0 * t - 1.0).powi(2)), z]
    };
    (0..n).map(|i| json!({ "op": "capsule", "from": p(i), "to": p(i + 1), "radius": 0.0035 })).collect()
}

fn closed(o: &BuiltObject) -> bool {
    let mut edges = std::collections::HashMap::new();
    for t in o.mesh.indices.chunks_exact(3) {
        for k in 0..3 {
            *edges.entry((t[k], t[(k + 1) % 3])).or_insert(0) += 1;
        }
    }
    edges.iter().all(|(&(a, b), &n)| n == 1 && edges.get(&(b, a)) == Some(&1))
}

#[test]
fn thin_strings_are_swept_round_their_path() {
    let o = one(json!({ "op": "union", "children": string_pieces(0.0) }), 0.0025);
    // On the grid: about 1,600 triangles and a second of work per string.
    assert!(o.mesh.triangle_count() < 600, "{}", o.mesh.triangle_count());
    assert!(closed(&o), "not closed");
    // Within the tolerance (a quarter cell) of the true string, corners and
    // the middles of the sides.
    let tol = 0.0025 * 0.25;
    let p = |i: u32| Vec3::from(o.mesh.positions[i as usize]);
    let pts: Vec<Vec3> = o.mesh.indices.chunks_exact(3).flat_map(|t| [p(t[0]), (p(t[0]) + p(t[1]) + p(t[2])) / 3.0]).collect();
    let mut d = vec![0.0f32; pts.len()];
    o.field.eval_whole(&pts, &mut d);
    let worst = d.iter().fold(0.0f32, |w, x| w.max(x.abs()));
    assert!(worst < tol, "{worst}");
    let (lo, hi) = extent(&o);
    assert!((lo.x + 2.2535).abs() < 1e-4 && (hi.x - 2.2535).abs() < 1e-4, "{lo} {hi}");
}

#[test]
fn a_knot_round_a_string_is_one_piece_with_it() {
    let mut parts = string_pieces(0.0);
    parts.push(json!({ "op": "transform", "translate": [2.2, 1.2, 0.0], "child": { "op": "torus", "majorRadius": 0.024, "minorRadius": 0.005 } }));
    // Another string 5 cm away: a piece of its own.
    parts.extend(string_pieces(0.05));
    let scene = json!({ "version": 2, "objects": [{ "name": "x", "voxelSize": 0.0025, "shape": { "op": "union", "children": parts } }] });
    let o = build(scene.clone()).remove(0);
    assert!(o.mesh.triangle_count() < 1500, "{}", o.mesh.triangle_count());
    assert!(closed(&o));
    let r: serde_json::Value = serde_json::from_str(&core::inspect_json(&core::parse_scene(&scene.to_string()).unwrap()).unwrap()).unwrap();
    let text = r.to_string();
    assert!(text.contains("2 separate pieces"), "{text}");
}

#[test]
fn a_row_of_tilted_boxes_is_exact_with_a_triangle_budget_too() {
    // 25 books 1.5 mm apart, each turned a little, on 4 mm cells.
    let books: Vec<serde_json::Value> = (0..25)
        .map(|i| {
            let t = 0.03 + 0.01 * ((i * 7) % 3) as f32;
            json!({ "op": "transform", "translate": [0.0, 0.13, i as f32 * 0.0515], "rotate": [((i * 5) % 7) as f32 * 0.4 - 1.2, 0, 0],
                "child": { "op": "box", "size": [0.2, 0.26, t.min(0.045)] } })
        })
        .collect();
    let row = json!({ "op": "union", "children": books });
    for budget in [None, Some(14000)] {
        let mut o = json!({ "name": "row", "voxelSize": 0.004, "shape": row });
        if let Some(n) = budget {
            o["maxTriangles"] = json!(n);
        }
        let b = build(json!({ "version": 2, "objects": [o] })).remove(0);
        // 12 each, made from the corners (on the grid: thousands).
        assert_eq!(b.mesh.triangle_count(), 300, "budget {budget:?}");
    }
}

#[test]
fn a_grouped_warning_gives_the_range_of_its_numbers() {
    let scene = json!({ "version": 2, "objects": [
        // (Cut by a big box, so the grid makes them.)
        { "name": "sill", "voxelSize": 0.01, "shape": { "op": "intersect", "children": [{ "op": "box", "size": [1.0, 0.06, 0.3], "round": 0.01 }, { "op": "box", "size": [50, 50, 50] }] } },
        { "name": "book", "voxelSize": 0.004, "shape": { "op": "intersect", "children": [{ "op": "box", "size": [0.2, 0.26, 0.04], "round": 0.003 }, { "op": "box", "size": [50, 50, 50] }] } },
    ]});
    let r: serde_json::Value = serde_json::from_str(&core::inspect_json(&core::parse_scene(&scene.to_string()).unwrap()).unwrap()).unwrap();
    let says: Vec<&str> = r["repeated"].as_array().into_iter().flatten().filter_map(|x| x["says"].as_str()).collect();
    let round = says.iter().find(|s| s.contains("rounded edge")).unwrap_or_else(|| panic!("{says:?}"));
    assert!(round.contains("about 0.003 to 0.01"), "{round}");
}

#[test]
fn turned_copies_under_other_parents_share_one_mesh_and_inspect_says_so() {
    let row = json!({ "op": "union", "children": [
        boxed([0.2, 0.26, 0.03], [0.0, 0.13, 0.0]), boxed([0.2, 0.22, 0.04], [0.0, 0.11, 0.05]) ] });
    let case = |name: &str, x: f32| json!({ "name": name, "transform": { "translate": [x, 0, 0] }, "shape": { "op": "box", "size": [0.4, 0.02, 0.6] },
        "children": [
            { "name": format!("{name}_row_a"), "transform": { "translate": [0, 0.01, 0], "rotate": [0, 15, 0] }, "shape": row },
            { "name": format!("{name}_row_b"), "transform": { "translate": [0, 0.3, 0], "rotate": [0, -15, 0] }, "shape": row },
        ] });
    let scene = json!({ "version": 2, "settings": { "voxelSize": 0.01 }, "objects": [case("left", -1.0), case("right", 1.0)] });
    let s = core::parse_scene(&scene.to_string()).unwrap();
    let glb = core::build_glb(&s).unwrap();
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + len]).unwrap();
    let nodes = doc["nodes"].as_array().unwrap();
    let mesh_of = |n: &str| nodes.iter().find(|x| x["name"] == n).unwrap()["mesh"].as_u64().unwrap();
    for n in ["left_row_b", "right_row_a", "right_row_b"] {
        assert_eq!(mesh_of(n), mesh_of("left_row_a"), "{n}");
    }
    let r: serde_json::Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let obj = r["objects"].as_array().unwrap().iter().find(|o| o["path"] == "right/right_row_a").unwrap();
    assert_eq!(obj["sameMeshAs"], "left/left_row_a", "{obj}");
}

#[test]
fn a_repeat_of_a_round_part_is_one_copy_made_and_placed() {
    let knob = json!({ "op": "union", "children": [
        { "op": "sphere", "radius": 0.01 },
        { "op": "transform", "translate": [0, -0.012, 0], "child": { "op": "cylinder", "radius": 0.004, "height": 0.012 } } ] });
    let one_knob = one(knob.clone(), 0.0015);
    let row = one(json!({ "op": "transform", "translate": [0.1, 0.2, 0], "child":
        { "op": "repeat", "spacing": [0.05, 0.06, 0], "count": [6, 5, 1], "child": knob } }), 0.0015);
    // One copy made (where it sits on the grid may move a triangle or two) and placed 30 times.
    let (n, one) = (row.mesh.triangle_count(), one_knob.mesh.triangle_count());
    assert_eq!(n % 30, 0, "{n}");
    assert!((n / 30).abs_diff(one) * 20 <= one, "{} per copy, {one} alone", n / 30);
    assert!(closed(&row));
    // Each copy where the field has it: every corner on the surface.
    let pts: Vec<Vec3> = row.mesh.positions.iter().map(|p| Vec3::from(*p)).collect();
    let mut d = vec![0.0f32; pts.len()];
    row.field.eval_whole(&pts, &mut d);
    assert!(d.iter().all(|x| x.abs() < 0.0015 * 0.3), "{:?}", d.iter().fold(0.0f32, |a, x| a.max(x.abs())));
    let (lo, hi) = extent(&row);
    assert!((lo.x - (0.1 - 0.125 - 0.01)).abs() < 1e-3 && (hi.y - (0.2 + 0.12 + 0.01)).abs() < 1e-3, "{lo} {hi}");
}

/// A big export names the objects that cost the most; a small one says nothing.
#[test]
fn a_big_export_says_which_objects_cost_the_most() {
    use codeto3d_core::gltf::{big_export_note, BIG_EXPORT};
    let mb = 1 << 20;
    let costs = vec![
        ("shelf".to_string(), mb, 0),
        ("jar".to_string(), mb / 2, 12 * mb),
        ("book".to_string(), 2 * mb, 9 * mb),
    ];
    assert!(big_export_note(BIG_EXPORT - 1, &costs).is_none());
    let note = big_export_note(25 * mb, &costs).expect("a note for a 25 MB file");
    assert!(note.contains("25.0 MB"), "{note}");
    let (jar, book, shelf) = (note.find("jar").unwrap(), note.find("book").unwrap(), note.find("shelf").unwrap());
    assert!(jar < book && book < shelf, "costliest first: {note}");
    assert!(note.contains("pictures"), "{note}");
}
