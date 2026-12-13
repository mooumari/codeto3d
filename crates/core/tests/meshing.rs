//! Meshing guarantees: sharp features, simplification bounded by the
//! tolerance, triangle budgets, and clean (closed, manifold) output.

use codeto3d_core as core;
use core::BuiltObject;
use glam::Vec3;

fn build(json: &str) -> Vec<BuiltObject> {
    let scene = core::parse_scene(json).unwrap();
    let mats = core::Materials::from_scene(&scene).unwrap();
    core::build_objects(&scene, &mats).unwrap()
}

fn report(json: &str) -> serde_json::Value {
    serde_json::from_str(&core::inspect_json(&core::parse_scene(json).unwrap()).unwrap()).unwrap()
}

fn positions(o: &BuiltObject) -> Vec<Vec3> {
    o.mesh.positions.iter().map(|p| Vec3::from(*p)).collect()
}

#[test]
fn box_corners_stay_sharp() {
    // Off-grid on purpose, so no face lines up with the voxel grid.
    let objs = build(
        r#"{"settings":{"voxelSize":0.05},"objects":[{"name":"b","shape":{"op":"transform","translate":[0.013,0.021,-0.007],
            "child":{"op":"box","size":[1,0.6,0.4]}}}]}"#,
    );
    let p = positions(&objs[0]);
    let (min, max) = p.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(a, b), &v| (a.min(v), b.max(v)));
    let half = Vec3::new(0.5, 0.3, 0.2);
    let c = Vec3::new(0.013, 0.021, -0.007);
    assert!((min - (c - half)).abs().max_element() < 1e-3, "min {min}");
    assert!((max - (c + half)).abs().max_element() < 1e-3, "max {max}");
    // All 8 corners are present as vertices.
    for sx in [-1.0, 1.0] {
        for sy in [-1.0, 1.0] {
            for sz in [-1.0, 1.0] {
                let corner = c + half * Vec3::new(sx, sy, sz);
                let d = p.iter().map(|v| v.distance(corner)).fold(f32::INFINITY, f32::min);
                assert!(d < 2e-3, "corner {corner} missing (nearest {d})");
            }
        }
    }
    // A flat-sided box needs very few triangles.
    assert!(objs[0].mesh.triangle_count() <= 48, "{} triangles", objs[0].mesh.triangle_count());
}

#[test]
fn simplification_stays_within_tolerance() {
    let tol = 0.004;
    let objs = build(&format!(
        r#"{{"settings":{{"voxelSize":0.02,"tolerance":{tol}}},"objects":[{{"name":"s","shape":{{"op":"sphere","radius":1}}}}]}}"#
    ));
    let m = &objs[0].mesh;
    let p = positions(&objs[0]);
    let grid_err = 0.002; // the unsimplified surface itself is not exact
    for v in &p {
        assert!((v.length() - 1.0).abs() < tol + grid_err, "vertex off by {}", v.length() - 1.0);
    }
    for t in m.indices.chunks_exact(3) {
        let c = (p[t[0] as usize] + p[t[1] as usize] + p[t[2] as usize]) / 3.0;
        assert!((c.length() - 1.0).abs() < tol + grid_err, "triangle off by {}", c.length() - 1.0);
        // Points along the edges, not only the points the simplifier samples.
        for k in 0..3 {
            let (a, b) = (p[t[k] as usize], p[t[(k + 1) % 3] as usize]);
            for f in [0.25, 0.5, 0.75] {
                let e = a.lerp(b, f).length() - 1.0;
                assert!(e.abs() < tol + grid_err, "edge point off by {e}");
            }
        }
    }
    // ...while removing most of the grid's triangles.
    let full = build(r#"{"settings":{"voxelSize":0.02,"tolerance":0},"objects":[{"name":"s","shape":{"op":"sphere","radius":1}}]}"#);
    let (n, n_full) = (m.triangle_count(), full[0].mesh.triangle_count());
    assert!(n * 5 < n_full, "{n} vs {n_full}");
}

/// Worst distance from the true surface over vertices, centroids and edge points,
/// for an exact field: `dist(p)`.
fn worst_error(o: &core::BuiltObject, dist: impl Fn(Vec3) -> f32) -> f32 {
    let p = positions(o);
    let mut worst = 0.0f32;
    for t in o.mesh.indices.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (p[t[k] as usize], p[t[(k + 1) % 3] as usize]);
            for f in [0.0, 0.25, 0.5, 0.75] {
                worst = worst.max(dist(a.lerp(b, f)).abs());
            }
        }
        worst = worst.max(dist((p[t[0] as usize] + p[t[1] as usize] + p[t[2] as usize]) / 3.0).abs());
    }
    worst
}

#[test]
fn coarse_simplification_stays_near_tolerance() {
    // The defaults (tolerance a quarter voxel) on coarse grids, where long edges
    // can bow away from the surface between the points the simplifier checks.
    let sphere = build(r#"{"settings":{"voxelSize":0.05},"objects":[{"name":"s","shape":{"op":"sphere","radius":1}}]}"#);
    let e = worst_error(&sphere[0], |p| p.length() - 1.0);
    // Allowance: 10% for points between samples, plus the chord sag of grid-sized edges.
    assert!(e < 0.0125 * 1.1 + 0.0005, "sphere: {e}");
    let torus = build(r#"{"settings":{"voxelSize":0.03},"objects":[{"name":"t","shape":{"op":"torus","majorRadius":1,"minorRadius":0.3}}]}"#);
    let e = worst_error(&torus[0], |p| Vec3::new(p.x.hypot(p.z) - 1.0, p.y, 0.0).length() - 0.3);
    assert!(e < 0.0075 * 1.1 + 0.0005, "torus: {e}");
}

#[test]
fn triangle_budget_is_met() {
    let r = report(r#"{"objects":[{"name":"t","maxTriangles":300,"shape":{"op":"torus","majorRadius":1,"minorRadius":0.3}}]}"#);
    let o = &r["objects"][0];
    assert!(o["triangles"].as_u64().unwrap() <= 300, "{}", o["triangles"]);
    assert_eq!(o["openEdges"], 0);
    assert_eq!(o["nonManifoldEdges"], 0);
    assert_eq!(o["pieces"], 1);
}

#[test]
fn shapes_mesh_closed_and_manifold() {
    let shapes = [
        r#"{"op":"subtract","base":{"op":"box","size":[1,1,1]},"cuts":[{"op":"cylinder","radius":0.3,"height":2}]}"#,
        r#"{"op":"union","smooth":0.2,"children":[{"op":"sphere","radius":0.5},{"op":"transform","translate":[0.6,0,0],"child":{"op":"box","size":[0.6,0.6,0.6]}}]}"#,
        r#"{"op":"subtract","base":{"op":"shell","thickness":0.05,"child":{"op":"sphere","radius":0.6}},"cuts":[{"op":"transform","translate":[0,0.6,0],"child":{"op":"box","size":[2,0.8,2]}}]}"#,
        r#"{"op":"twist","degreesPerUnit":200,"child":{"op":"box","size":[0.6,1.5,0.2]}}"#,
        r#"{"op":"transform","rotate":[30,45,10],"child":{"op":"torus","majorRadius":0.5,"minorRadius":0.15}}"#,
        r#"{"op":"repeat","spacing":[0.5,0.5,0.5],"count":[3,1,3],"child":{"op":"cone","bottomRadius":0.2,"topRadius":0,"height":0.4}}"#,
        r#"{"op":"intersect","children":[{"op":"sphere","radius":0.6},{"op":"box","size":[0.9,0.9,0.9],"round":0.05}]}"#,
    ];
    for s in shapes {
        for tol in ["0", "null"] {
            let r = report(&format!(r#"{{"settings":{{"tolerance":{tol}}},"objects":[{{"name":"x","shape":{s}}}]}}"#));
            let o = &r["objects"][0];
            assert_eq!(o["openEdges"], 0, "holes in {s} (tolerance {tol})");
            assert_eq!(o["nonManifoldEdges"], 0, "non-manifold {s} (tolerance {tol})");
        }
    }
}

#[test]
fn large_meshes_simplify_in_chunks_without_seams() {
    // Big enough to be split into chunks and simplified in parallel.
    let r = report(
        r#"{"settings":{"resolution":400},"objects":[{"name":"blob","shape":{"op":"displace","amplitude":0.04,"frequency":3,
            "child":{"op":"union","smooth":0.3,"children":[{"op":"sphere","radius":0.7},
            {"op":"transform","translate":[0.8,0.3,0],"child":{"op":"sphere","radius":0.5}}]}}}]}"#,
    );
    let o = &r["objects"][0];
    assert_eq!(o["openEdges"], 0);
    assert_eq!(o["nonManifoldEdges"], 0);
    assert_eq!(o["pieces"], 1);
}

#[test]
fn glb_normals_are_split_at_sharp_edges_only() {
    let glb = core::build_glb(&core::parse_scene(r#"{"objects":[{"name":"b","shape":{"op":"box","size":[1,1,1]}}]}"#).unwrap()).unwrap();
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + len]).unwrap();
    let pos = doc["meshes"][0]["primitives"][0]["attributes"]["POSITION"].as_u64().unwrap() as usize;
    // 6 faces x 4 corners: every corner is split three ways.
    assert_eq!(doc["accessors"][pos]["count"], 24);
}

#[test]
fn material_borders_follow_the_true_shape() {
    // A gold disc inlaid in a black one: the border on the top face is a circle
    // of radius 0.3, not a staircase along the voxel grid.
    let s = core::parse_scene(
        r##"{"version":2,"settings":{"voxelSize":0.02},"materials":{"black":{"color":"#202020"},"gold":{"color":"#e0c060"}},
        "objects":[{"name":"x","shape":{"op":"union","children":[
            {"op":"material","material":"black","child":{"op":"cylinder","radius":0.5,"height":0.2}},
            {"op":"material","material":"gold","child":{"op":"cylinder","radius":0.3,"height":0.204}}]}}]}"##,
    )
    .unwrap();
    let mats = core::Materials::from_scene(&s).unwrap();
    let objs = core::build_objects(&s, &mats).unwrap();
    let m = &objs[0].mesh;
    let fm = m.triangle_materials();
    // Edges with different materials on their two sides.
    let mut sides: std::collections::HashMap<(u32, u32), Vec<u32>> = std::collections::HashMap::new();
    for (f, t) in m.indices.chunks_exact(3).enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            sides.entry((a.min(b), a.max(b))).or_default().push(fm[f]);
        }
    }
    let mut worst = 0.0f32;
    let mut n = 0;
    for ((a, b), ms) in &sides {
        if ms.len() == 2 && ms[0] != ms[1] {
            for v in [a, b] {
                let p = Vec3::from(m.positions[*v as usize]);
                if p.y > 0.09 {
                    worst = worst.max(((p.x * p.x + p.z * p.z).sqrt() - 0.3).abs());
                    n += 1;
                }
            }
        }
    }
    assert!(n > 20, "only {n} border vertices on top");
    // The old staircase strayed up to about a voxel (0.02).
    assert!(worst < 0.006, "border strays {worst} from the circle");
}

fn build_one(json: &str) -> core::BuiltObject {
    let s = core::parse_scene(json).unwrap();
    let mats = core::Materials::from_scene(&s).unwrap();
    core::build_objects(&s, &mats).unwrap().remove(0)
}

#[test]
fn the_scoreboard_sees_a_good_mesh_and_a_broken_one() {
    let o = build_one(
        r##"{"version":2,"settings":{"voxelSize":0.02},"objects":[{"name":"x","shape":
            {"op":"color","color":"#3070c0","child":{"op":"sphere","radius":0.4}}}]}"##,
    );
    let score = |o: &core::BuiltObject, k: &str| core::quality::object(o, glam::Mat4::IDENTITY, None).json()[k].as_f64().unwrap();
    // As built: on the shape, lit right, the right color.
    assert!(score(&o, "offBad") < 1.0, "{}", score(&o, "offBad"));
    assert!(score(&o, "lightMean") < 2.0, "{}", score(&o, "lightMean"));
    assert_eq!(score(&o, "colorWrong"), 0.0);
    assert_eq!(score(&o, "materialWrong"), 0.0);
    // Pushed out by three tolerances: all of it is off.
    let mut far = o.clone();
    for p in &mut far.mesh.positions {
        let v = glam::Vec3::from(*p);
        *p = (v + v.normalize() * o.tolerance * 3.0).into();
    }
    assert!(score(&far, "offBad") > 99.0);
    assert!(score(&far, "offMax") > 2.5);
    // Every normal tilted by 30°: the light is wrong almost everywhere.
    let mut flat = o.clone();
    flat.mesh.normals.iter_mut().for_each(|n| {
        let v = glam::Vec3::from(*n);
        let side = v.cross(if v.x.abs() < 0.9 { glam::Vec3::X } else { glam::Vec3::Z }).normalize();
        *n = (v + side * 30f32.to_radians().tan()).normalize().into();
    });
    assert!(score(&flat, "lightBad") > 80.0, "{}", score(&flat, "lightBad"));
    // Red corners on a blue ball.
    let mut red = o.clone();
    red.mesh.colors.iter_mut().for_each(|c| *c = [1.0, 0.0, 0.0]);
    assert!(score(&red, "colorWrong") > 99.0);
}

#[test]
fn paint_draws_crisp_round_borders_without_changing_the_shape() {
    // A red disc of radius 0.3 painted on a gray plate.
    let o = build_one(
        r##"{"version":2,"settings":{"voxelSize":0.02},"objects":[{"name":"x","shape":{"op":"paint",
            "child":{"op":"color","color":"#808080","child":{"op":"box","size":[1,0.2,1]}},
            "region":{"op":"color","color":"#ff0000","child":{"op":"cylinder","radius":0.3,"height":1}}}}]}"##,
    );
    let m = &o.mesh;
    let b = m.positions.iter().fold([0.0f32; 3], |acc, p| [acc[0].max(p[0].abs()), acc[1].max(p[1].abs()), acc[2].max(p[2].abs())]);
    assert!((b[0] - 0.5).abs() < 1e-3 && (b[1] - 0.1).abs() < 1e-3, "shape changed: {b:?}");
    let red = |c: [f32; 3]| c[0] > 0.9 && c[1] < 0.1;
    let gray = |c: [f32; 3]| (c[0] - c[1]).abs() < 0.01 && c[1] > 0.1;
    let mut worst = 0.0f32;
    for (p, c) in m.positions.iter().zip(&m.colors) {
        // Every vertex has one of the two colors: no smeared in-between band.
        assert!(red(*c) || gray(*c), "in-between color {c:?} at {p:?}");
        if p[1] > 0.09 {
            let r = (p[0] * p[0] + p[2] * p[2]).sqrt();
            // Red only inside the circle, gray only outside (up to the tolerance).
            let off = if red(*c) { r - 0.3 } else { 0.3 - r };
            worst = worst.max(off);
        }
    }
    assert!(worst < 0.006, "a vertex is {worst} on the wrong side of the border");
    assert!(m.triangle_count() < 1500, "{} triangles", m.triangle_count());
    // In the export each side has its own border vertices: no triangle mixes
    // the two colors (which would smear the border across it).
    let (e, _) = o.shaded();
    for t in e.indices.chunks_exact(3) {
        let c = [e.colors[t[0] as usize], e.colors[t[1] as usize], e.colors[t[2] as usize]];
        assert!(c.iter().all(|&c| red(c)) || c.iter().all(|&c| gray(c)), "mixed triangle {c:?}");
    }
    // The border stays round: every border edge's middle is close to the circle.
    // Border edges: the two triangles on them are in different color regions.
    assert_eq!(m.face_regions.len(), m.triangle_count());
    let mut sides: std::collections::HashMap<(u32, u32), Vec<u32>> = std::collections::HashMap::new();
    for (f, t) in m.indices.chunks_exact(3).enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            sides.entry((a.min(b), a.max(b))).or_default().push(m.face_regions[f]);
        }
    }
    let (mut far, mut n) = (0.0f32, 0);
    for ((a, b), rs) in &sides {
        let (p, q) = (m.positions[*a as usize], m.positions[*b as usize]);
        if rs.len() == 2 && rs[0] != rs[1] && p[1] > 0.09 && q[1] > 0.09 {
            let r = ((p[0] + q[0]).powi(2) + (p[2] + q[2]).powi(2)).sqrt() / 2.0;
            far = far.max((r - 0.3).abs());
            n += 1;
        }
    }
    assert!(n >= 12, "only {n} border edges");
    assert!(far < 0.006, "a border edge strays {far} from the circle");
}

#[test]
fn smooth_color_blends_simplify() {
    let o = build_one(
        r##"{"version":2,"settings":{"voxelSize":0.0125},"objects":[{"name":"x","shape":{"op":"paint","blend":0.1,
            "child":{"op":"color","color":"#e6e6e6","child":{"op":"box","size":[2,0.2,2]}},
            "region":{"op":"color","color":"#11aa33","child":{"op":"sphere","radius":0.5}}}}]}"##,
    );
    // Before blends could merge, every vertex in the fade stayed: about 20000.
    assert!(o.mesh.triangle_count() < 4000, "{} triangles", o.mesh.triangle_count());
}

#[test]
fn a_color_border_on_a_crease_stays_cheap() {
    // Two rings of different colors joined: the color border runs along the
    // crease where they meet. Samples right on the crease have no one normal, so
    // the shading check used to refuse almost every merge there (about 31000).
    let ring = |r: f32, t: f32, c: &str| format!(r#"{{"op":"color","color":"{c}","child":{{"op":"torus","majorRadius":{r},"minorRadius":{t}}}}}"#);
    let json = format!(
        r#"{{"version":2,"settings":{{"voxelSize":0.0015}},"objects":[{{"name":"x","shape":{{"op":"union","children":[{},{}]}}}}]}}"#,
        ring(0.318, 0.017, "#222222"),
        ring(0.298, 0.009, "#cccccc")
    );
    let o = build_one(&json);
    assert!(o.mesh.triangle_count() < 20000, "{} triangles", o.mesh.triangle_count());
}

#[test]
fn crumbs_smaller_than_two_voxels_are_removed() {
    let o = build_one(
        r#"{"version":2,"objects":[{"name":"x","voxelSize":0.01,"shape":{"op":"union","children":[
            {"op":"sphere","radius":0.3},
            {"op":"transform","translate":[0.5,0,0],"child":{"op":"sphere","radius":0.007}}]}}]}"#,
    );
    // (voxelSize on the object: automatic detail would keep the small ball.)
    let xmax = o.mesh.positions.iter().map(|p| p[0]).fold(f32::MIN, f32::max);
    assert!(xmax < 0.35, "the crumb at x = 0.5 is still there");
    assert_eq!(o.crumbs.len(), 1, "{:?}", o.crumbs);
    assert!((o.crumbs[0].x - 0.5).abs() < 0.02, "{:?}", o.crumbs);
}

#[test]
fn repeat_copies_that_reach_past_their_cell_warn() {
    let wide = build_one(
        r#"{"version":2,"objects":[{"name":"x","shape":{"op":"repeat","spacing":[0.1,0,0],"count":[5,1,1],
            "child":{"op":"box","size":[0.14,0.1,0.08]}}}]}"#,
    );
    assert!(wide.thin.iter().any(|w| w.contains("cut off along x")), "{:?}", wide.thin);
    let fine = build_one(
        r#"{"version":2,"objects":[{"name":"x","shape":{"op":"repeat","spacing":[0.1,0,0],"count":[5,1,1],
            "child":{"op":"box","size":[0.08,0.1,0.08]}}}]}"#,
    );
    assert!(fine.thin.iter().all(|w| !w.contains("cut off")), "{:?}", fine.thin);
    let fat = build_one(
        r#"{"version":2,"objects":[{"name":"x","shape":{"op":"radialRepeat","count":12,
            "child":{"op":"transform","translate":[0.5,0,0],"child":{"op":"box","size":[0.05,0.1,0.4]}}}}]}"#,
    );
    assert!(fat.thin.iter().any(|w| w.contains("radialRepeat copies may be cut off")), "{:?}", fat.thin);
}

#[test]
fn repeat_of_a_moved_shape_warns() {
    // .move(...).repeat(...): the shape sits outside its own cell, so almost
    // every copy is cut away.
    let moved = build_one(
        r#"{"version":2,"objects":[{"name":"x","shape":{"op":"repeat","spacing":[0.02,0,0.02],"count":[13,1,5],
            "child":{"op":"transform","translate":[0.3,0,0],"child":{"op":"box","size":[0.016,0.006,0.016]}}}}]}"#,
    );
    assert!(moved.thin.iter().any(|w| w.contains("cut away along x") && w.contains(".repeat(...).move(...)")), "{:?}", moved.thin);
    assert!(moved.thin.iter().all(|w| !w.contains("cut away along z")), "{:?}", moved.thin);
    let fine = build_one(
        r#"{"version":2,"objects":[{"name":"x","shape":{"op":"transform","translate":[0.3,0,0],"child":{"op":"repeat","spacing":[0.02,0,0.02],"count":[13,1,5],
            "child":{"op":"box","size":[0.016,0.006,0.016]}}}}]}"#,
    );
    assert!(fine.thin.iter().all(|w| !w.contains("cut")), "{:?}", fine.thin);
}

#[test]
fn spun_pattern_off_the_turning_axis_warns() {
    let scene = |axis: &str| {
        format!(
            r##"{{"version":2,"materials":{{"brass":{{"color":"#b08d57","pattern":{{"kind":"spun","axis":{axis}}}}}}},"objects":[{{"name":"lens","material":"brass","shape":
                {{"op":"transform","rotate":[90,0,0],"child":{{"op":"revolve","points":[[0,0],[0.03,0],[0.03,0.05],[0,0.05]]}}}}}}]}}"##
        )
    };
    let wrong = build_one(&scene("[0,0,1]"));
    assert!(wrong.thin.iter().any(|w| w.contains("spun pattern with axis \"z\"") && w.contains("revolve")), "{:?}", wrong.thin);
    let right = build_one(&scene("[0,1,0]"));
    assert!(right.thin.iter().all(|w| !w.contains("spun")), "{:?}", right.thin);
}

#[test]
fn pieces_that_each_touch_another_object_are_not_warned() {
    // Three rivets in one object, all sitting on a plate (another object).
    let rivets = r#"{"op":"union","children":[
        {"op":"transform","translate":[-0.3,0.05,0],"child":{"op":"sphere","radius":0.03}},
        {"op":"transform","translate":[0,0.05,0],"child":{"op":"sphere","radius":0.03}},
        {"op":"transform","translate":[0.3,0.05,0],"child":{"op":"sphere","radius":0.03}}]}"#;
    let on_plate = report(&format!(
        r#"{{"version":2,"settings":{{"voxelSize":0.01}},"objects":[{{"name":"plate","shape":{{"op":"box","size":[1,0.1,0.2]}}}},{{"name":"rivet_row","shape":{rivets}}}]}}"#
    ));
    let r = on_plate["objects"].as_array().unwrap().iter().find(|o| o["path"] == "rivet_row").unwrap();
    assert!(r["warnings"].as_array().unwrap().iter().all(|w| !w.as_str().unwrap().contains("separate pieces")), "{r}");
    assert_eq!(on_plate["piecesOnOthers"][0], "rivet_row", "{on_plate}");
    // Floating in the air: still warned.
    let alone = report(&format!(r#"{{"version":2,"settings":{{"voxelSize":0.01}},"objects":[{{"name":"rivet_row","shape":{rivets}}}]}}"#));
    assert!(alone["objects"][0]["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("separate pieces")), "{alone}");
    assert!(alone.get("piecesOnOthers").is_none());
}

#[test]
fn repeat_spacing_zero_is_one_spot() {
    // Spacing 0 on an axis with one copy is fine (that axis is not repeated).
    let one = build_one(
        r#"{"version":2,"objects":[{"name":"x","shape":{"op":"repeat","spacing":[0,0,0.02],"count":[1,1,3],
            "child":{"op":"box","size":[0.05,0.01,0.01]}}}]}"#,
    );
    let zs: Vec<f32> = one.mesh.positions.iter().map(|p| p[2]).collect();
    let (lo, hi) = (zs.iter().cloned().fold(f32::MAX, f32::min), zs.iter().cloned().fold(f32::MIN, f32::max));
    assert!((lo + 0.025).abs() < 0.002 && (hi - 0.025).abs() < 0.002, "{lo} {hi}");
    // Many copies at spacing 0 would all sit in one spot: an error, not a quiet mess.
    let e = codeto3d_core::parse_scene(
        r#"{"version":2,"objects":[{"name":"x","shape":{"op":"repeat","spacing":[0,0,0],"count":[1,1,9],
            "child":{"op":"box","size":[0.05,0.01,0.01]}}}]}"#,
    )
    .and_then(|s| codeto3d_core::build_glb(&s))
    .err()
    .expect("spacing 0 with 9 copies is an error")
    .to_string();
    assert!(e.contains("spacing along z is 0 with 9 copies"), "{e}");
}

#[test]
fn bends_that_fold_over_warn() {
    // The bend radius for 600 degrees per meter is 57.3 / 600 = 9.5 cm. A slab
    // reaching 11 cm above the axis folds over and grows wings; one built around
    // the axis does not.
    let slab = |y: f32, deg: f32| {
        build_one(&format!(
            r#"{{"version":2,"objects":[{{"name":"x","shape":{{"op":"bend","degreesPerUnit":{deg},
            "child":{{"op":"transform","translate":[0,{y},0],"child":{{"op":"box","size":[0.2,0.09,0.05]}}}}}}}}]}}"#
        ))
    };
    let high = slab(0.065, 600.0);
    assert!(high.thin.iter().any(|w| w.contains("folds the shape over")), "{:?}", high.thin);
    // Curling the other way, the same slab is on the safe side.
    assert!(slab(0.065, -600.0).thin.iter().all(|w| !w.contains("bend(")), "a U bend of a raised slab is fine");
    assert!(slab(0.0, 600.0).thin.iter().all(|w| !w.contains("bend(")), "a centered slab is fine");
    // More than half a turn wraps round.
    let long = slab(0.0, 2400.0);
    assert!(long.thin.iter().any(|w| w.contains("bend(") ), "{:?}", long.thin);
}

#[test]
fn a_fold_cut_away_by_an_intersect_does_not_warn() {
    // The raised slab is the same all along X; folded over, it lands on itself.
    // Only its ends (at x = +-0.1) make wings: cut to the middle 6 cm (a shoe's
    // side profile bent into a dome, cut to the foot's outline), nothing shows.
    let cut = |shape: &str, half: f32| {
        build_one(&format!(
            r#"{{"version":2,"settings":{{"voxelSize":0.002}},"objects":[{{"name":"x","shape":{{"op":"intersect","children":[
            {{"op":"bend","degreesPerUnit":600,"child":{{"op":"transform","translate":[0,0.065,0],"child":{shape}}}}},
            {{"op":"box","size":[{},0.4,0.4]}}]}}}}]}}"#,
            half * 2.0
        ))
    };
    let slab = r#"{"op":"box","size":[0.2,0.09,0.05]}"#;
    let middle = cut(slab, 0.03);
    assert!(middle.thin.iter().all(|w| !w.contains("folds the shape over")), "{:?}", middle.thin);
    // And truly no wings: one piece, within the cut, no higher than the slab.
    let (lo, hi) = middle.mesh.positions.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), p| {
        ([lo[0].min(p[0]), lo[1].min(p[1]), lo[2].min(p[2])], [hi[0].max(p[0]), hi[1].max(p[1]), hi[2].max(p[2])])
    });
    assert!(lo[0] > -0.032 && hi[0] < 0.032 && hi[1] < 0.112, "{lo:?} {hi:?}");
    // Cut wide enough to reach the ends: the wings show, and it warns.
    let wide = cut(slab, 0.12);
    assert!(wide.thin.iter().any(|w| w.contains("folds the shape over")), "{:?}", wide.thin);
    // A shape that is not the same along X (a ball) folds into view: it warns.
    let ball = cut(r#"{"op":"sphere","radius":0.045}"#, 0.03);
    assert!(ball.thin.iter().any(|w| w.contains("folds the shape over")), "{:?}", ball.thin);
}

#[test]
fn painted_pixels_touching_at_corners_stay_crisp() {
    // Three dark squares touching corner to corner (a pixel-font "S" middle):
    // the simplifier used to stretch one square's triangles across the light
    // gap between them, smearing gray over both.
    let px = |x: f32, z: f32| format!(r#"{{"op":"transform","translate":[{x},0.005,{z}],"child":{{"op":"box","size":[0.0011,0.004,0.0011]}}}}"#);
    let json = format!(
        r##"{{"version":2,"settings":{{"voxelSize":0.0004}},"objects":[{{"name":"x","shape":{{"op":"paint",
            "child":{{"op":"color","color":"#e9e3d5","child":{{"op":"box","size":[0.016,0.01,0.016]}}}},
            "region":{{"op":"color","color":"#111111","child":{{"op":"union","children":[{},{},{}]}}}}}}}}]}}"##,
        px(-0.0011, -0.0011),
        px(0.0, 0.0),
        px(0.0011, 0.0011)
    );
    let o = build_one(&json);
    let (e, _) = o.shaded();
    let dark = |c: [f32; 3]| c[0] < 0.05;
    let light = |c: [f32; 3]| c[0] > 0.7;
    for t in e.indices.chunks_exact(3) {
        for &i in t {
            let c = e.colors[i as usize];
            assert!(dark(c) || light(c), "in-between color {c:?}");
        }
    }
}

#[test]
fn subtle_painted_stripes_stay_crisp() {
    // Dark wood grain on wood: a small color step, but a sudden one.
    let o = build_one(
        r##"{"version":2,"settings":{"voxelSize":0.004},"objects":[{"name":"x","shape":{"op":"paint",
            "child":{"op":"color","color":"#6b3a1f","child":{"op":"box","size":[0.36,0.22,0.18]}},
            "region":{"op":"color","color":"#552e17","child":{"op":"repeat","spacing":[0,0.04,0],"count":[1,5,1],
                "child":{"op":"box","size":[0.4,0.01,0.2]}}}}}]}"##,
    );
    assert!(!o.mesh.face_regions.is_empty(), "the stripes are not borders");
    let (e, _) = o.shaded();
    let (base, stripe) = (0.147f32, 0.091f32);
    for c in &e.colors {
        assert!((c[0] - base).abs() < 0.01 || (c[0] - stripe).abs() < 0.01, "in-between color {c:?}");
    }
}

#[test]
fn a_looser_tolerance_never_costs_more_with_thin_painted_lines() {
    // Painted lines thinner than the tolerance once blocked every border merge,
    // so a looser tolerance made 12x more triangles.
    let count = |tol: f32| {
        let objs = build(&format!(
            r##"{{"settings":{{"voxelSize":0.08,"tolerance":{tol}}},"objects":[{{"name":"wall","shape":{{"op":"paint",
                "child":{{"op":"color","color":"#cccccc","child":{{"op":"box","size":[4,2,0.6]}}}},
                "region":{{"op":"color","color":"#555555","child":{{"op":"repeat","child":{{"op":"box","size":[0.05,3,3]}},
                    "spacing":[0.5,4,4],"count":[9,1,1]}}}}}}}}]}}"##
        ));
        objs[0].mesh.triangle_count()
    };
    let (tight, loose) = (count(0.02), count(0.1));
    // (20%: the flat-side cleanup after simplifying finds more to merge at the
    // tight tolerance here, 236 to 208 triangles; the loose one stays at 234.)
    assert!(loose <= tight * 12 / 10, "tolerance 0.02: {tight} triangles, 0.1: {loose}");
}

#[test]
fn a_material_border_does_not_shatter_color_regions() {
    // A ball of one material with a band of another and a painted color stripe.
    // Slivers along the material border once mixed both sides' colors and each
    // became its own tiny color region, copying their corners in the export.
    let objs = build(
        r##"{"settings":{"voxelSize":0.02},"materials":{"a":{"color":"#dddddd"},"b":{"color":"#333333"}},
            "objects":[{"name":"x","shape":{"op":"paint",
            "child":{"op":"paint","child":{"op":"material","material":"a","child":{"op":"sphere","radius":0.5}},
                "region":{"op":"material","material":"b","child":{"op":"box","size":[2,0.2,2]}}},
            "region":{"op":"color","color":"#ff0000","child":{"op":"box","size":[0.2,2,2]}}}}]}"##,
    );
    let m = &objs[0].mesh;
    let mut sizes = std::collections::HashMap::<u32, usize>::new();
    for &r in &m.face_regions {
        *sizes.entry(r).or_default() += 1;
    }
    let tiny = sizes.values().filter(|&&n| n < 4).count();
    assert!(tiny == 0, "{tiny} tiny color regions of {}", sizes.len());
    let (shaded, _) = objs[0].shaded();
    let ratio = shaded.positions.len() as f32 / m.positions.len() as f32;
    assert!(ratio < 1.7, "export has {ratio:.2} copies per vertex");
}

#[test]
fn painted_ink_keeps_its_area_when_simplified() {
    // A watch dial (from a model round): Roman numerals, ticks and rings painted
    // in ink. Slivers along the border once hid it from the simplifier, and ink
    // spread over the enamel in wedges (2.5% too much ink).
    let json = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/watch-dial.json")).unwrap();
    let objs = build(&json);
    let m = &objs[0].mesh;
    let tm = m.triangle_materials();
    let ink = *tm.iter().max().unwrap();
    let p = |i: u32| Vec3::from(m.positions[i as usize]);
    // Ink seen from above, in mm2. The full grid mesh (tolerance 0) has 128.04.
    let area: f32 = (0..m.triangle_count())
        .filter(|&f| tm[f] == ink)
        .map(|f| {
            let t = &m.indices[f * 3..f * 3 + 3];
            let n = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            if n.y > 0.0 { 0.5 * n.length() * 1e6 } else { 0.0 }
        })
        .sum();
    assert!((area - 128.04).abs() < 128.04 * 0.008, "ink area {area} mm2, the full mesh has 128.04");
}

#[test]
fn a_turned_box_stays_cheap() {
    // Off the grid, a box's edges are slanted. Tiny triangles along them lean a
    // little off their face, and the simplifier once judged the shading by that
    // lean (the export uses the whole side): 5,400 triangles for a cube.
    let objs = build(
        r#"{"settings":{"voxelSize":0.01},"objects":[{"name":"b","shape":{"op":"transform","rotate":[20,30,10],
            "child":{"op":"box","size":[1,1,1]}}}]}"#,
    );
    let n = objs[0].mesh.triangle_count();
    assert!(n < 4600, "{n} triangles");
}

#[test]
fn turned_boxes_come_out_as_twelve_triangles() {
    // A box turned inside its object does not line up with the grid: the
    // simplifier alone left fans and a jagged band along each edge (534 and
    // 2 842 triangles). The flat sides are cleaned up after it.
    for (settings, rotate) in [(r#"{"voxelSize":0.02}"#, "[20,35,10]"), (r#"{"voxelSize":0.02}"#, "[0,35,0]"), ("{}", "[20,35,10]"), (r#"{"voxelSize":0.01}"#, "[20,30,10]")] {
        let objs = build(&format!(
            r#"{{"settings":{settings},"objects":[{{"name":"b","shape":{{"op":"transform","rotate":{rotate},
                "child":{{"op":"box","size":[0.4,0.3,0.3]}}}}}}]}}"#
        ));
        let m = &objs[0].mesh;
        assert!(m.triangle_count() <= 16, "{settings} {rotate}: {} triangles", m.triangle_count());
        // Still the same box: no vertex outside it, and its volume.
        let half = Vec3::new(0.2, 0.15, 0.15);
        for p in positions(&objs[0]) {
            assert!(p.length() <= half.length() + 1e-3, "{settings} {rotate}: vertex {p} outside the box");
        }
        let p = positions(&objs[0]);
        let vol: f32 = m.indices.chunks_exact(3).map(|t| p[t[0] as usize].dot(p[t[1] as usize].cross(p[t[2] as usize])) / 6.0).sum();
        assert!((vol - 0.036).abs() < 0.036 * 0.01, "{settings} {rotate}: volume {vol}");
    }
}

#[test]
fn a_thin_wedge_keeps_a_straight_sharp_edge() {
    // A 20 degree wedge turned off the grid: within about 3 cells of its tip
    // it is thinner than a cell, so the grid misses parts of it and the edge
    // came out as a sawtooth (102 triangles). Its ragged end now goes onto the
    // line where its two sides meet.
    let objs = build(
        r#"{"objects":[{"name":"w","voxelSize":0.008,"shape":{"op":"transform","rotate":[15,40,5],
            "child":{"op":"extrude","points":[[-0.2,0],[0.2,0],[0.2,0.15]],"depth":0.2}}}]}"#,
    );
    let m = &objs[0].mesh;
    assert!(m.triangle_count() <= 16, "{} triangles", m.triangle_count());
    // The same wedge: its volume (0.4 x 0.15 / 2 x 0.2).
    let p = positions(&objs[0]);
    let vol: f32 = m.indices.chunks_exact(3).map(|t| p[t[0] as usize].dot(p[t[1] as usize].cross(p[t[2] as usize])) / 6.0).sum();
    assert!((vol - 0.006).abs() < 0.006 * 0.01, "volume {vol}");
    // The bits of its tip the grid caught alone are inside the finished edge:
    // nothing lost, no warning.
    assert!(objs[0].crumbs.is_empty(), "{:?}", objs[0].crumbs);
}

#[test]
fn a_roof_and_a_thin_wedge_turned_off_the_grid_come_out_as_their_sides() {
    // A roof with 20 degree eaves and an 8 degree wedge, turned at odd angles:
    // vertices moved one by one onto the eaves passed each other, leaving
    // fans of slivers (1 058 and 1 010 triangles). Both bulge everywhere, so
    // they are made again from their sides: 8 triangles each, the 8 degree
    // tip whole (the grid missed it) and the volume exact.
    for (doc, vol) in [
        (r#"{"objects":[{"name":"r","voxelSize":0.008,"shape":{"op":"transform","rotate":[7,-33,4],
            "child":{"op":"extrude","points":[[-0.6,0],[0.6,0],[0,0.2183821405597214]],"depth":1}}}]}"#, 1.2 * 0.2183821405597214 / 2.0),
        (r#"{"objects":[{"name":"w","voxelSize":0.006,"shape":{"op":"transform","rotate":[7,-33,4],
            "child":{"op":"extrude","points":[[0,0],[0.8,0],[0,0.11243266776191317]],"depth":0.4}}}]}"#, 0.8 * 0.11243266776191317 / 2.0 * 0.4),
    ] {
        let objs = build(doc);
        let m = &objs[0].mesh;
        assert_eq!(m.triangle_count(), 8);
        let p = positions(&objs[0]);
        let v: f32 = m.indices.chunks_exact(3).map(|t| p[t[0] as usize].dot(p[t[1] as usize].cross(p[t[2] as usize])) / 6.0).sum();
        assert!((v - vol as f32).abs() < vol as f32 * 0.01, "volume {v} of {vol}");
    }
}

#[test]
fn two_thin_wedges_in_one_object_with_automatic_detail_come_out_as_their_sides() {
    // 5 degree wedges with no voxelSize: automatic detail makes them with
    // small cells, the mesh is big (thousands of triangles, hundreds of crumbs
    // at the tips). Each piece is made again from its own sides, and the
    // crumbs lie inside the finished tips: no warning about them.
    let w = |x: f32| format!(r#"{{"op":"transform","translate":[{x},0,0],"rotate":[23,41,-12],"child":{{"op":"extrude","points":[[0,0],[0.6,0],[0,0.052493198115554404]],"depth":0.3}}}}"#);
    let objs = build(&format!(r#"{{"version":2,"objects":[{{"name":"w","shape":{{"op":"union","children":[{},{}]}}}}]}}"#, w(0.0), w(1.2)));
    assert_eq!(objs[0].mesh.triangle_count(), 16);
    assert!(objs[0].crumbs.is_empty(), "{:?}", objs[0].crumbs.len());
}

#[test]
fn an_extruded_outline_is_made_exactly() {
    // A five-pointed star (dents between its points, thin tips) turned off
    // the grid: toothed and in fans (144 triangles). An extruded outline is
    // made from its corners: 2 x 8 on the caps, 2 per edge.
    let mut pts = Vec::new();
    for i in 0..10 {
        let a = std::f32::consts::PI * 2.0 * i as f32 / 10.0;
        let r = if i % 2 == 0 { 0.3 } else { 0.1 };
        pts.push(format!("[{},{}]", r * a.cos(), r * a.sin()));
    }
    let doc = format!(r#"{{"objects":[{{"name":"s","voxelSize":0.01,"shape":{{"op":"transform","rotate":[17,-29,8],"scale":[1,1,-1],"child":{{"op":"extrude","points":[{}],"depth":0.1}}}}}}]}}"#, pts.join(","));
    let objs = build(&doc);
    let m = &objs[0].mesh;
    assert_eq!(m.triangle_count(), 36);
    let p = positions(&objs[0]);
    let v: f32 = m.indices.chunks_exact(3).map(|t| p[t[0] as usize].dot(p[t[1] as usize].cross(p[t[2] as usize])) / 6.0).sum();
    // The star's area: 10 triangles of 0.3 x 0.1 x sin 36 / 2, times the depth.
    let area = 10.0 * 0.5 * 0.3 * 0.1 * (std::f32::consts::PI / 5.0).sin();
    assert!((v - area * 0.1).abs() < area * 0.1 * 1e-3, "volume {v} (mirrored: still outward)");
}

#[test]
fn a_thin_arrow_turned_off_the_grid_is_made_exactly_and_quickly() {
    // Three of its corners on one line (the arrowhead's base): no flat
    // triangle across them. Its thin tips made the cells finer only to be
    // thrown away (10 s); now the corners are used first.
    let t = std::time::Instant::now();
    let objs = build(r#"{"objects":[{"name":"a","shape":{"op":"transform","rotate":[45,45,45],"scale":[1,1.5,1],"child":{"op":"extrude","points":[[0,0.1],[0.06,0.04],[0.02,0.04],[0.02,-0.1],[-0.02,-0.1],[-0.02,0.04],[-0.06,0.04]],"depth":0.025}}}]}"#);
    let m = &objs[0].mesh;
    assert_eq!(m.triangle_count(), 24);
    let p = positions(&objs[0]);
    for t in m.indices.chunks_exact(3) {
        let (a, b, c) = (p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]);
        assert!((b - a).cross(c - a).length() > 1e-6, "a flat triangle {a} {b} {c}");
    }
    // Not made again with finer cells (that took 10 s).
    assert!(objs[0].auto_detail.is_none(), "{:?}", t.elapsed());
}

#[test]
fn flat_sided_pieces_joined_and_overlapped_are_made_exactly() {
    // An arrowhead (an outline overlapped with a thin diamond pushed the
    // other way) and a paper plane (three thin wedges joined): their thin
    // edges came out toothed, the arrowhead in two pieces (170 and 1060
    // triangles). Their faces cut against each other are exact.
    let objs = build(r#"{"objects":[
        {"name":"arrowhead","voxelSize":0.005,"shape":{"op":"transform","rotate":[0,90,15],"child":{"op":"intersect","children":[
            {"op":"extrude","points":[[-0.1,0],[0,0.3],[0.1,0],[0.03,0.04],[-0.03,0.04]],"depth":0.04},
            {"op":"transform","rotate":[90,0,0],"child":{"op":"extrude","points":[[-0.1,0],[0,0.016],[0.1,0],[0,-0.016]],"depth":0.8}}]}}},
        {"name":"plane","voxelSize":0.005,"shape":{"op":"transform","rotate":[15,-40,10],"child":{"op":"union","children":[
            {"op":"extrude","points":[[0,0],[0.5,0],[0,0.06]],"depth":0.016},
            {"op":"transform","translate":[0,0.055,0],"child":{"op":"transform","rotate":[-80,0,0],"child":{"op":"extrude","points":[[0,0],[0.5,0],[0,0.18]],"depth":0.016}}},
            {"op":"transform","translate":[0,0.055,0],"child":{"op":"transform","rotate":[-100,0,0],"child":{"op":"extrude","points":[[0,0],[0.5,0],[0,0.18]],"depth":0.016}}}]}}}]}"#);
    for (o, most) in objs.iter().zip([24, 100]) {
        let m = &o.mesh;
        assert!(m.triangle_count() <= most, "{} {}", o.name, m.triangle_count());
        // Closed: every edge once each way.
        let mut e = std::collections::HashMap::new();
        for t in m.indices.chunks_exact(3) {
            for i in 0..3 {
                *e.entry((t[i], t[(i + 1) % 3])).or_insert(0) += 1;
            }
        }
        assert!(e.iter().all(|(&(a, b), &c)| c == 1 && e.get(&(b, a)) == Some(&1)), "{} not closed", o.name);
    }
    // The arrowhead's volume: the outline's area times the diamond's mean
    // thickness over it, worked out by summing thin strips.
    let p = positions(&objs[0]);
    let v: f32 = objs[0].mesh.indices.chunks_exact(3).map(|t| p[t[0] as usize].dot(p[t[1] as usize].cross(p[t[2] as usize])) / 6.0).sum();
    let mut want = 0.0f64;
    let n = 20000;
    for i in 0..n {
        let x = -0.1 + 0.2 * (i as f64 + 0.5) / n as f64;
        let top = 0.3 * (1.0 - x.abs() / 0.1);
        let bottom = if x.abs() < 0.03 { 0.04 } else { 0.04 * (0.1 - x.abs()) / 0.07 };
        let thick = 0.032 * (1.0 - x.abs() / 0.1);
        want += (top - bottom) * thick.min(0.04) * 0.2 / n as f64;
    }
    assert!(((v as f64) - want).abs() < want * 1e-3, "volume {v}, want {want}");
}

#[test]
fn joined_pieces_come_out_as_their_sides() {
    // 20 boxes overlapping in a row, turned: one bar, 12 triangles (the
    // pieces of each side the cutting left are joined again; 316). An L and
    // its mirror image side by side: exact (a cut-down tape measured its top
    // 3 cm inside, and it went back to the grid's 1040 triangles).
    let boxes: Vec<String> = (0..20).map(|i| format!(r#"{{"op":"transform","translate":[{},0,0],"child":{{"op":"box","size":[0.1,0.05,0.05]}}}}"#, i as f32 * 0.08)).collect();
    let l = r#"{"op":"extrude","points":[[0,0],[0.3,0],[0.3,0.05],[0.05,0.05],[0.05,0.2],[0,0.2]],"depth":0.1}"#;
    let doc = format!(
        r#"{{"objects":[{{"name":"bar","shape":{{"op":"transform","rotate":[3,29,-17],"child":{{"op":"union","children":[{}]}}}}}},
        {{"name":"ls","shape":{{"op":"transform","rotate":[33,-21,8],"child":{{"op":"union","children":[{l},{{"op":"transform","scale":[-1,1,1],"child":{l}}}]}}}}}}]}}"#,
        boxes.join(",")
    );
    let objs = build(&doc);
    assert_eq!(objs[0].mesh.triangle_count(), 12);
    let p = positions(&objs[1]);
    let v: f32 = objs[1].mesh.indices.chunks_exact(3).map(|t| p[t[0] as usize].dot(p[t[1] as usize].cross(p[t[2] as usize])) / 6.0).sum();
    let want = 2.0 * (0.3 * 0.05 + 0.05 * 0.15) * 0.1;
    assert!((v - want).abs() < want * 1e-4, "volume {v}, want {want}, {} triangles", objs[1].mesh.triangle_count());
    assert!(objs[1].mesh.triangle_count() < 100, "{}", objs[1].mesh.triangle_count());
}

#[test]
fn flat_pieces_in_two_colors_are_made_exactly_with_a_clean_border() {
    // A red and a blue box joined (1008 triangles, the border along the
    // grid), and a blue box painted yellow on its top half: each side of
    // the border its own color region, the border on the true line.
    let objs = build(r##"{"objects":[
        {"name":"two","shape":{"op":"transform","rotate":[5,40,-20],"child":{"op":"union","children":[
            {"op":"color","color":"#ff0000","child":{"op":"box","size":[0.2,0.2,0.2]}},
            {"op":"color","color":"#0000ff","child":{"op":"transform","translate":[0.15,0.05,0],"child":{"op":"box","size":[0.2,0.2,0.2]}}}]}}},
        {"name":"halves","shape":{"op":"transform","rotate":[20,40,10],"child":{"op":"paint",
            "child":{"op":"color","color":"#3050d0","child":{"op":"box","size":[0.2,0.2,0.2]}},
            "region":{"op":"color","color":"#e0c020","child":{"op":"transform","translate":[0,0.1,0],"child":{"op":"box","size":[0.3,0.2,0.3]}}}}}}]}"##);
    for (o, most) in objs.iter().zip([40, 24]) {
        let m = &o.mesh;
        assert!(m.triangle_count() <= most, "{} {}", o.name, m.triangle_count());
        let mut r = m.face_regions.clone();
        r.sort();
        r.dedup();
        assert_eq!(r.len(), 2, "{}: two color regions", o.name);
    }
}

#[test]
fn a_wedge_with_a_post_keeps_its_sharp_tip_and_a_round_post() {
    // A thin wedge with a round post through it: the grid gave 1256
    // triangles and a saw-toothed tip. The post is made as a prism of many
    // sides, as close to round as the check allows, and the rest exactly.
    let objs = build(r##"{"objects":[{"name":"w","shape":{"op":"union","children":[
        {"op":"extrude","points":[[0,0],[0.6,0],[0,0.1275]],"depth":0.3},
        {"op":"transform","translate":[0.1,0.1,0],"child":{"op":"cylinder","radius":0.05,"height":0.3}}]}}]}"##);
    let m = &objs[0].mesh;
    assert!(m.triangle_count() < 500, "{} triangles", m.triangle_count());
    let p = positions(&objs[0]);
    // The tip's corners, exactly.
    for z in [-0.15f32, 0.15] {
        assert!(p.iter().any(|q| (*q - Vec3::new(0.6, 0.0, z)).length() < 1e-5), "tip corner at z {z}");
    }
    // The post's top: round, within a hair.
    let top: Vec<_> = p.iter().filter(|q| q.y > 0.2).collect();
    assert!(top.len() >= 16, "{} corners on the post", top.len());
    for q in top {
        let r = glam::Vec2::new(q.x - 0.1, q.z).length();
        assert!((r - 0.05).abs() < 0.0005, "post corner {q} at radius {r}");
    }
}

#[test]
fn a_round_log_lying_on_a_box_is_made_exactly_and_said_to_touch_along_a_line() {
    // A cylinder whose side touches a box's top along a line (no overlap):
    // in the crack beside that line a point a step out from a face was in
    // the other part, so the check fell back to the grid (2364 triangles,
    // crumbs). Made exactly, and said to touch only along a line.
    let json = r##"{"objects":[{"name":"log","shape":{"op":"union","children":[
        {"op":"box","size":[0.3,0.1,0.1]},
        {"op":"transform","translate":[0,0.1,0],"rotate":[0,0,90],"child":{"op":"cylinder","radius":0.05,"height":0.3}}]}}]}"##;
    let objs = build(json);
    assert!(objs[0].mesh.triangle_count() < 600, "{} triangles", objs[0].mesh.triangle_count());
    let r = report(json);
    let w = r["objects"][0]["warnings"].to_string();
    assert!(w.contains("touch only along a line"), "{w}");
    assert!(!w.contains("crumb"), "{w}");
}

#[test]
fn parts_touching_only_along_a_line_or_at_a_point_are_said_to_whichever_way_they_are_turned() {
    // The same log on a box came out one piece or two depending on how it was
    // turned (its many-sided prism dips a hair into the box, or stops a hair
    // short), and only the two-piece one was warned about. Now the true round
    // shapes are checked: a log on a box, a squashed log, a post standing on a
    // box's corner, and a log on a box's edge are all said to only touch.
    let warns = |shape: &str| {
        let r = report(&format!(r#"{{"objects":[{{"name":"o","shape":{shape}}}]}}"#));
        r["objects"][0]["warnings"].to_string()
    };
    let log = r#"{"op":"union","children":[{"op":"box","size":[1,0.4,0.6]},
        {"op":"transform","translate":[0,0.3,0],"rotate":[0,0,90],"child":{"op":"cylinder","radius":0.1,"height":0.8}}]}"#;
    for (what, shape) in [
        ("log", log.to_string()),
        ("turned log", format!(r#"{{"op":"transform","rotate":[17,33,-12],"child":{log}}}"#)),
        ("squashed log", format!(r#"{{"op":"transform","scale":[2,0.5,1.5],"child":{log}}}"#)),
        ("post on a corner", r#"{"op":"union","children":[{"op":"box","size":[0.4,0.4,0.4]},
            {"op":"transform","translate":[0.2707106781186548,0.35,0.2707106781186548],"child":{"op":"cylinder","radius":0.1,"height":0.3}}]}"#.to_string()),
        ("log on an edge", r#"{"op":"union","children":[{"op":"extrude","points":[[0,0],[0.6,0],[0.6,0.3],[0,0.3]],"depth":0.4},
            {"op":"transform","translate":[0.3,0.35,0.2],"rotate":[0,90,90],"child":{"op":"cylinder","radius":0.05,"height":0.5}}]}"#.to_string()),
    ] {
        let w = warns(&shape);
        assert!(w.contains("along a line or at a point"), "{what}: {w}");
    }
    // Parts that hold: legs ending flat on a top, coins stacked face to face, a
    // tube snug in a tube, a pin let half a millimetre into a 1 mm plate, and a
    // brow touching the hair at a point while both sit in the head.
    let mut legs = String::new();
    for (x, z) in [(0.5, 0.3), (-0.5, 0.3), (0.5, -0.3), (-0.5, -0.3)] {
        legs += &format!(r#",{{"op":"transform","translate":[{x},0.35,{z}],"child":{{"op":"cylinder","radius":0.03,"height":0.7}}}}"#);
    }
    let mut coins = String::new();
    for i in 0..4 {
        coins += &format!(r#"{}{{"op":"transform","translate":[{},{},0],"child":{{"op":"cylinder","radius":0.012,"height":0.002}}}}"#,
            if i > 0 { "," } else { "" }, i as f32 * 0.003, 0.001 + i as f32 * 0.002);
    }
    for (what, shape) in [
        ("table", format!(r#"{{"op":"union","children":[{{"op":"transform","translate":[0,0.72,0],"child":{{"op":"box","size":[1.2,0.04,0.8]}}}}{legs}]}}"#)),
        ("coins", format!(r#"{{"op":"union","children":[{coins}]}}"#)),
        ("tubes", r#"{"op":"union","children":[
            {"op":"subtract","base":{"op":"cylinder","radius":0.05,"height":0.1},"cuts":[{"op":"cylinder","radius":0.04,"height":0.2}]},
            {"op":"subtract","base":{"op":"cylinder","radius":0.04,"height":0.2},"cuts":[{"op":"cylinder","radius":0.03,"height":0.3}]}]}"#.to_string()),
        ("pin", r#"{"op":"union","children":[{"op":"box","size":[0.4,0.001,0.2]},
            {"op":"transform","translate":[0.15,0.015,0.08],"child":{"op":"cylinder","radius":0.004,"height":0.03}}]}"#.to_string()),
        ("head", r#"{"op":"union","children":[{"op":"sphere","radius":0.1},
            {"op":"transform","translate":[0,0,0.09],"child":{"op":"sphere","radius":0.02}},
            {"op":"subtract","base":{"op":"transform","translate":[0,0.03,-0.01],"child":{"op":"ellipsoid","radii":[0.11,0.1,0.11]}},
             "cuts":[{"op":"transform","translate":[0,-0.02,0.1],"child":{"op":"box","size":[0.3,0.08,0.2]}}]}]}"#.to_string()),
    ] {
        let w = warns(&shape);
        assert!(!w.contains("along a line or at a point"), "{what}: {w}");
    }
}

#[test]
fn a_log_in_the_corner_of_two_boxes_is_made_exactly() {
    // Touching a box's top and a wall along two lines: next to them a face
    // of the log's prism, a hair inside the round, stayed in at every step
    // of the check (2716 triangles from the grid).
    let objs = build(r##"{"objects":[{"name":"c","shape":{"op":"union","children":[
        {"op":"transform","translate":[0,0.1,0],"child":{"op":"box","size":[0.6,0.2,0.6]}},
        {"op":"transform","translate":[0,0.3,-0.4],"child":{"op":"box","size":[0.6,0.6,0.2]}},
        {"op":"transform","translate":[0,0.3,-0.2],"rotate":[0,0,90],"child":{"op":"cylinder","radius":0.1,"height":0.6}}]}}]}"##);
    assert!(objs[0].mesh.triangle_count() < 600, "{} triangles", objs[0].mesh.triangle_count());
}

#[test]
fn a_round_stool_and_a_log_sunk_in_a_groove_are_made_exactly() {
    // A round seat on four round legs (nothing flat): the grid's legs were
    // lumpy and the seat's edge a zigzag. Its volume exact (legs end at the
    // seat's bottom).
    let mut legs = String::new();
    for (x, z) in [(0.085, 0.085), (-0.085, 0.085), (-0.085, -0.085), (0.085, -0.085)] {
        legs += &format!(r#",{{"op":"transform","translate":[{x},0.225,{z}],"child":{{"op":"cylinder","radius":0.015,"height":0.45}}}}"#);
    }
    let stool = format!(r#"{{"objects":[{{"name":"s","shape":{{"op":"union","children":[
        {{"op":"transform","translate":[0,0.465,0],"child":{{"op":"cylinder","radius":0.17,"height":0.03}}}}{legs}]}}}}]}}"#);
    let objs = build(&stool);
    let r = report(&stool);
    let v = r["objects"][0]["volume"].as_f64().unwrap();
    let want = std::f64::consts::PI * (0.17f64.powi(2) * 0.03 + 4.0 * 0.015f64.powi(2) * 0.45);
    assert!((v - want).abs() < want * 0.002, "volume {v} want {want}");
    assert!(objs[0].mesh.triangle_count() < 1500, "{} triangles", objs[0].mesh.triangle_count());
    // A log 2 mm into a V groove: a face of its prism in the thin crack
    // beside the groove's wall, a hair outside the round, had the shape
    // nearer out than at the face (2076 triangles from the grid).
    let objs = build(r##"{"objects":[{"name":"g","shape":{"op":"union","children":[
        {"op":"extrude","points":[[0,0],[0.6,0],[0.6,0.2],[0.35,0.2],[0.3,0.15],[0.25,0.2],[0,0.2]],"depth":0.5},
        {"op":"transform","translate":[0.3,0.21871067811865474,0],"rotate":[90,0,0],"child":{"op":"cylinder","radius":0.05,"height":0.5}}]}}]}"##);
    assert!(objs[0].mesh.triangle_count() < 600, "{} triangles", objs[0].mesh.triangle_count());
}

#[test]
fn posts_in_rows_and_a_scaled_table_are_made_exactly() {
    // Ten posts between two slabs, a tenth the size (the cuts joining the
    // posts' holes to the slab's outline ran along an edge or through the
    // next hole's corner: the grid's 1200 triangles, posts not round), and
    // a table with round legs scaled 2x (the legs' sides came out deeper
    // than the check allows). Each post as much inside as the round.
    let posts: Vec<String> = (0..10)
        .map(|i| format!(r#"{{"op":"transform","translate":[{},1.65,{}],"child":{{"op":"cylinder","radius":0.25,"height":3}}}}"#, -4 + 2 * (i / 2), if i % 2 == 0 { -2.5 } else { 2.5 }))
        .collect();
    let legs: Vec<String> = [(-0.55, -0.35), (-0.55, 0.35), (0.55, -0.35), (0.55, 0.35)]
        .iter()
        .map(|(x, z)| format!(r#"{{"op":"transform","translate":[{x},0.355,{z}],"child":{{"op":"cylinder","radius":0.03,"height":0.71}}}}"#))
        .collect();
    let doc = format!(
        r#"{{"objects":[{{"name":"hall","shape":{{"op":"transform","scale":[0.1,0.1,0.1],"child":{{"op":"union","children":[
            {{"op":"box","size":[10,0.3,6]}},{{"op":"transform","translate":[0,3.3,0],"child":{{"op":"box","size":[10,0.3,6]}}}},{}]}}}}}},
        {{"name":"table","shape":{{"op":"transform","scale":[2,2,2],"child":{{"op":"union","children":[
            {{"op":"transform","translate":[0,0.73,0],"child":{{"op":"box","size":[1.2,0.04,0.8]}}}},{}]}}}}}}]}}"#,
        posts.join(","),
        legs.join(",")
    );
    let objs = build(&doc);
    let pi = std::f32::consts::PI;
    for (o, want, most) in [
        (&objs[0], 2.0 * 0.018 + 10.0 * pi * 0.025f32.powi(2) * 0.3, 1500),
        (&objs[1], 8.0 * (1.2 * 0.04 * 0.8 + 4.0 * pi * 0.03f32.powi(2) * 0.71), 700),
    ] {
        let p = positions(o);
        let v: f32 = o.mesh.indices.chunks_exact(3).map(|t| p[t[0] as usize].dot(p[t[1] as usize].cross(p[t[2] as usize])) / 6.0).sum();
        assert!((v - want).abs() < want * 5e-4, "{}: volume {v}, want {want}", o.name);
        assert!(o.mesh.triangle_count() < most, "{}: {} triangles", o.name, o.mesh.triangle_count());
    }
    // The hall's posts: every corner of a post's top ring within a hair of round.
    let p = positions(&objs[0]);
    let ring: Vec<_> = p.iter().filter(|q| (q.y - 0.315).abs() < 1e-4 && q.x.abs() < 0.45 && q.z.abs() < 0.27).collect();
    assert!(ring.len() >= 10 * 12, "{} corners on the posts' tops", ring.len());
    for q in ring {
        let r = glam::Vec2::new(q.x - (q.x / 0.2).round() * 0.2, q.z - q.z.signum() * 0.25).length();
        assert!((r - 0.025).abs() < 0.0005, "post corner {q} at radius {r}");
    }
}

#[test]
fn a_small_ring_on_a_desk_does_not_vanish() {
    // A ring much thinner than the desk's cells left nothing at all (no crumbs,
    // no wall to see), so automatic detail never looked for it. The sizes
    // written in the shape now find it.
    let objs = build(
        r##"{"version":2,"objects":[{"name":"desk","shape":{"op":"union","children":[
            {"op":"transform","translate":[0,0.74,0],"child":{"op":"box","size":[1.2,0.04,0.6]}},
            {"op":"transform","translate":[-0.55,0.36,0],"child":{"op":"box","size":[0.05,0.72,0.5]}},
            {"op":"transform","translate":[0.55,0.36,0],"child":{"op":"box","size":[0.05,0.72,0.5]}},
            {"op":"transform","translate":[0.2,0.762,0],"child":{"op":"torus","majorRadius":0.03,"minorRadius":0.002}}]}}]}"##,
    );
    let m = &objs[0].mesh;
    // Points of the ring's top, above the desk.
    let top = m.positions.iter().filter(|p| p[1] > 0.7625 && (p[0] - 0.2).abs() < 0.04 && p[2].abs() < 0.04).count();
    assert!(top > 0, "the ring is missing ({} triangles, cells {})", m.triangle_count(), objs[0].voxel_size);
}
