//! Spatial questions (gaps, overlaps, rays) against brute force on random shapes,
//! plus known answers and the scene check. Deterministic seeds; raise
//! SPATIAL_CASES for a longer run.

mod common;

use codeto3d_core::bounds::Aabb;
use codeto3d_core::mesh::mesh_sdf;
use codeto3d_core::sdf::Sdf;
use codeto3d_core::spatial::{self, Body};
use common::{random_tree, Rng};
use glam::Vec3;

fn cases(default: usize) -> usize {
    std::env::var("SPATIAL_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Repeats fold space into cells; a part reaching past its cell makes the field
/// jump (inspect warns about it), so true distances are not bounded there.
fn folds(s: &Sdf) -> bool {
    match s {
        Sdf::Repeat { .. } | Sdf::RadialRepeat { .. } => true,
        Sdf::Empty | Sdf::Prim { .. } => false,
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().any(folds),
        Sdf::Subtract { base, cut, .. } => folds(base) || folds(cut),
        Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => folds(base),
        Sdf::Named { child, .. }
        | Sdf::Transform { child, .. }
        | Sdf::Mirror { child, .. }
        | Sdf::Slice { child, .. }
        | Sdf::Twist { child, .. }
        | Sdf::Bend { child, .. }
        | Sdf::Lift { child, .. }
        | Sdf::Warp { child, .. }
        | Sdf::Round { child, .. }
        | Sdf::Shell { child, .. }
        | Sdf::Band { child, .. }
        | Sdf::Displace { child, .. } => folds(child),
    }
}

fn body(s: &Sdf, voxel: f32) -> Body {
    Body::new("t".into(), "t".into(), None, s, voxel)
}

/// A random shape that has a surface and no folding repeats.
fn shape(r: &mut Rng) -> Option<Sdf> {
    let s = random_tree(r);
    if folds(&s) {
        return None;
    }
    let b = body(&s, 0.02);
    (!b.bounds.is_empty() && b.bounds.size().max_element() > 0.05).then_some(s)
}

/// Shortest distance between two vertex sets (sorted sweep on x).
fn min_vertex_distance(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    let mut bs: Vec<Vec3> = b.iter().map(|&p| p.into()).collect();
    bs.sort_by(|x, y| x.x.total_cmp(&y.x));
    let mut best = f32::INFINITY;
    for &p in a {
        let p = Vec3::from(p);
        let start = bs.partition_point(|q| q.x < p.x - best);
        for q in &bs[start..] {
            if q.x > p.x + best {
                break;
            }
            best = best.min(p.distance(*q));
        }
    }
    best
}

#[test]
fn gaps_bracket_the_true_distance() {
    let mut r = Rng(0x5eed_0001);
    let (mut done, mut tries) = (0, 0);
    while done < cases(40) && tries < 2000 {
        tries += 1;
        let (Some(a), Some(b)) = (shape(&mut r), shape(&mut r)) else { continue };
        let off = Vec3::new(r.range(-1.0, 1.0), r.range(-1.0, 1.0), r.range(-1.0, 1.0)).normalize() * r.range(1.0, 3.0);
        let b = Sdf::transform(off, [0.0; 3], Vec3::ONE, b);
        let v = 0.02;
        let (ma, _) = mesh_sdf(&a, v);
        let (mb, _) = mesh_sdf(&b, v);
        if ma.positions.is_empty() || mb.positions.is_empty() {
            continue;
        }
        let d_mesh = min_vertex_distance(&ma.positions, &mb.positions);
        if d_mesh < 4.0 * v {
            continue; // touching or overlapping: the overlap tests cover these
        }
        let (ba, bb) = (body(&a, v), body(&b, v));
        let tol = v * 0.5;
        let g = spatial::gap(&ba, &bb, Vec3::ZERO, tol);
        // Mesh vertices sit within about a voxel of the true surface.
        assert!(g.lower <= d_mesh + 2.0 * v, "case {tries}: lower {} above the mesh's {d_mesh}", g.lower);
        if g.upper.is_finite() {
            assert!(g.upper >= d_mesh - 2.0 * v, "case {tries}: upper {} below the mesh's {d_mesh}", g.upper);
            assert!(g.lower <= g.upper + 1e-4, "case {tries}: {g:?}");
            // The points behind the upper bound are on the surfaces.
            let (fa, fb) = (a.dist(g.point_a), b.dist(g.point_b));
            assert!(fa.abs() < tol && fb.abs() < tol, "case {tries}: points off the surface: {fa} {fb}");
        }
        // Repeatable.
        let g2 = spatial::gap(&ba, &bb, Vec3::ZERO, tol);
        assert_eq!(g.lower.to_bits(), g2.lower.to_bits());
        done += 1;
    }
    assert!(done >= cases(40) / 2, "only {done} usable cases");
}

#[test]
fn overlaps_are_never_missed_and_never_invented() {
    let mut r = Rng(0x5eed_0002);
    let (mut done, mut tries, mut found) = (0, 0, 0);
    while done < cases(60) && tries < 3000 {
        tries += 1;
        let (Some(a), Some(b)) = (shape(&mut r), shape(&mut r)) else { continue };
        let off = Vec3::new(r.range(-0.6, 0.6), r.range(-0.6, 0.6), r.range(-0.6, 0.6));
        let b = Sdf::transform(off, [0.0; 3], Vec3::ONE, b);
        let (ba, bb) = (body(&a, 0.02), body(&b, 0.02));
        let tol = 0.01;
        let ov = spatial::overlap(&ba, &bb, Vec3::ZERO, tol);
        // Brute force: a grid over the shared box; a point surely deeper than tol
        // inside both (field / lip never overstates depth) must be found.
        let region = ba.bounds.intersect(&bb.bounds);
        let mut deep = None;
        if !region.is_empty() {
            let n = 24;
            let s = region.size() / n as f32;
            'grid: for i in 0..=n {
                for j in 0..=n {
                    for k in 0..=n {
                        let p = region.min + Vec3::new(i as f32 * s.x, j as f32 * s.y, k as f32 * s.z);
                        let h = (-a.dist(p) / ba.lip_in).min(-b.dist(p) / bb.lip_in);
                        if h > tol {
                            deep = Some((p, h));
                            break 'grid;
                        }
                    }
                }
            }
        }
        if let Some((p, h)) = deep {
            let ov = ov.unwrap_or_else(|| panic!("case {tries}: missed an overlap {h} deep at {p}"));
            assert!(ov.thickness >= 2.0 * h - tol, "case {tries}: thickness {} but a point {h} deep exists", ov.thickness);
            found += 1;
        }
        if let Some(ov) = ov {
            // The deepest point really is inside both.
            assert!(a.dist(ov.deepest) < 0.0 && b.dist(ov.deepest) < 0.0, "case {tries}: deepest point {:?} is not inside both", ov.deepest);
            assert!(ov.thickness > tol, "case {tries}: {ov:?}");
        }
        done += 1;
    }
    assert!(found >= 5, "only {found} cases had overlaps");
}

#[test]
fn rays_stop_at_the_first_surface() {
    let mut r = Rng(0x5eed_0003);
    let (mut done, mut tries, mut hits) = (0, 0, 0);
    while done < cases(80) && tries < 3000 {
        tries += 1;
        let Some(a) = shape(&mut r) else { continue };
        let b = body(&a, 0.02);
        let tol = 0.01;
        let c = b.bounds.center();
        let from = c + Vec3::new(r.range(-1.0, 1.0), r.range(-1.0, 1.0), r.range(-1.0, 1.0)).normalize() * (b.bounds.size().length() + 0.5);
        let to = c + Vec3::new(r.range(-0.3, 0.3), r.range(-0.3, 0.3), r.range(-0.3, 0.3));
        let dir = (to - from).normalize();
        let max = 20.0;
        let hit = spatial::ray(&b, from, dir, max, tol);
        let end = hit.map_or(max.min((b.bounds.size().length() + 1.0) * 3.0), |h| h.t);
        // Nothing clearly inside the shape before the hit.
        let step = tol * 0.5;
        let mut t = 0.0;
        while t < end - tol {
            let d = a.dist(from + dir * t);
            assert!(d > -tol, "case {tries}: the ray passed through the shape at t = {t} (hit at {end})");
            t += step;
        }
        if let Some(h) = hit {
            assert!(a.dist(h.point).abs() < tol, "case {tries}: hit point off the surface");
            hits += 1;
        }
        done += 1;
    }
    assert!(hits >= 20, "only {hits} hits");
}

fn scene(json: &str) -> codeto3d_core::Scene {
    codeto3d_core::parse_scene(json).unwrap()
}

#[test]
fn known_answers_box_on_floor_and_a_floating_ball() {
    let s = scene(
        r#"{"version":2,"objects":[
        {"name":"floor","shape":{"op":"transform","translate":[0,-0.05,0],"child":{"op":"box","size":[4,0.1,4]}}},
        {"name":"crate","shape":{"op":"transform","translate":[0,0.25,0],"child":{"op":"box","size":[0.5,0.5,0.5]}}},
        {"name":"ball","shape":{"op":"transform","translate":[1,0.36,0],"child":{"op":"sphere","radius":0.3}}},
        {"name":"sunk","shape":{"op":"transform","translate":[-1,0.18,0],"child":{"op":"box","size":[0.4,0.4,0.4]}}}
      ],"settings":{"voxelSize":0.01}}"#,
    );
    let r: serde_json::Value = serde_json::from_str(&codeto3d_core::check_json(&s, None, None).unwrap()).unwrap();
    let text = r["summary"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect::<Vec<_>>().join("\n");
    // The crate rests on the floor: touching, not overlapping.
    assert!(r["touching"].as_array().unwrap().iter().any(|t| t["b"] == "crate" || t["a"] == "crate"), "{text}");
    // The ball floats 6 cm above the floor.
    let f = &r["floating"][0];
    assert_eq!(f["object"], "ball", "{text}");
    assert!((f["drop"].as_f64().unwrap() - 0.06).abs() < 0.006, "{text}");
    assert_eq!(f["onto"], "floor", "{text}");
    // The sunk box goes 2 cm into the floor, and the fix is 2 cm up.
    let o = &r["overlaps"][0];
    assert_eq!((o["a"].as_str().unwrap(), o["b"].as_str().unwrap()), ("floor", "sunk"), "{text}");
    assert!((o["thickness"].as_f64().unwrap() - 0.02).abs() < 0.005, "{text}");
    let push = &o["push"][0];
    assert_eq!(push["direction"], serde_json::json!([0.0, 1.0, 0.0]), "{text}");
    assert!((push["distance"].as_f64().unwrap() - 0.02).abs() < 0.006, "{text}");
}

#[test]
fn queries_answer_in_words_and_numbers() {
    let s = scene(
        r#"{"version":2,"objects":[
        {"name":"table","shape":{"op":"union","children":[
            {"op":"transform","translate":[0,0.72,0],"child":{"op":"box","size":[1.2,0.04,0.8]},"name":"top"},
            {"op":"transform","translate":[0.55,0.35,0.35],"child":{"op":"box","size":[0.05,0.7,0.05]},"name":"leg"}]}},
        {"name":"cup","shape":{"op":"transform","translate":[0.2,0.9,0],"child":{"op":"cylinder","radius":0.04,"height":0.1}}}
      ],"settings":{"voxelSize":0.005}}"#,
    );
    let ans: serde_json::Value = serde_json::from_str(
        &codeto3d_core::query_json(
            &s,
            r#"[{"slide":{"move":"cup","onto":"table","dir":[0,-1,0]}},
                {"ray":{"from":[0.2,2,0],"dir":[0,-1,0]}},
                {"between":["table#top","table#leg"]},
                {"closest":{"to":"cup","point":[0.2,0.9,0.5]}}]"#,
        )
        .unwrap(),
    )
    .unwrap();
    // The cup's bottom is at 0.85, the table top at 0.74: an 11 cm drop.
    assert!((ans[0]["distance"].as_f64().unwrap() - 0.11).abs() < 0.004, "{}", ans[0]);
    // Straight down from 2 m, the ray meets the cup's top at 0.95.
    assert_eq!(ans[1]["hit"], "cup");
    assert!((ans[1]["distance"].as_f64().unwrap() - 1.05).abs() < 0.003, "{}", ans[1]);
    // The leg reaches the top's underside: touching.
    assert_eq!(ans[2]["relation"], "touching", "{}", ans[2]);
    // The cup's side is 0.5 - 0.04 = 0.46 m from the point.
    assert!((ans[3]["distance"].as_f64().unwrap() - 0.46).abs() < 0.003, "{}", ans[3]);
    for a in ans.as_array().unwrap() {
        assert!(!a["says"].as_str().unwrap().is_empty());
    }
}

#[test]
fn unknown_names_say_what_exists() {
    let s = scene(r#"{"version":2,"objects":[{"name":"a","shape":{"op":"sphere","radius":1}}]}"#);
    let e = codeto3d_core::query_json(&s, r#"{"between":["a","b"]}"#).unwrap_err().to_string();
    assert!(e.contains("no object or part \"b\"") && e.contains("a"), "{e}");
}

#[test]
fn empty_shapes_do_not_crash() {
    let empty = Sdf::Empty;
    let a = body(&empty, 0.01);
    let b = body(&empty, 0.01);
    assert!(spatial::gap(&a, &b, Vec3::ZERO, 0.01).lower.is_infinite());
    assert!(spatial::overlap(&a, &b, Vec3::ZERO, 0.01).is_none());
    assert!(spatial::ray(&a, Vec3::ZERO, Vec3::X, 10.0, 0.01).is_none());
    let _ = Aabb::EMPTY;
}

fn check(s: &codeto3d_core::Scene) -> serde_json::Value {
    serde_json::from_str(&codeto3d_core::check_json(s, None, None).unwrap()).unwrap()
}

#[test]
fn a_stack_in_the_air_floats_as_one_and_buried_things_are_named() {
    // A table 50 cm in the air with a box on it, and a box wholly under the floor.
    let s = scene(
        r#"{"version":2,"settings":{"voxelSize":0.01},"objects":[
        {"name":"floor","shape":{"op":"transform","translate":[0,-0.05,0],"child":{"op":"box","size":[6,0.1,6]}}},
        {"name":"table","shape":{"op":"transform","translate":[0,1.0,0],"child":{"op":"box","size":[1,0.1,1]}}},
        {"name":"box","shape":{"op":"transform","translate":[0,1.15,0],"child":{"op":"box","size":[0.2,0.2,0.2]}}},
        {"name":"buried","shape":{"op":"transform","translate":[2,-0.5,0],"child":{"op":"box","size":[0.2,0.2,0.2]}}}
      ]}"#,
    );
    let r = check(&s);
    let f = &r["floating"];
    assert_eq!(f.as_array().unwrap().len(), 1, "{}", r["summary"]);
    assert_eq!(f[0]["object"], "table");
    assert_eq!(f[0]["objects"], serde_json::json!(["table", "box"]));
    assert!((f[0]["drop"].as_f64().unwrap() - 0.95).abs() < 0.002, "{}", f[0]);
    assert_eq!(r["belowGround"][0]["object"], "buried", "{}", r["summary"]);
}

#[test]
fn near_misses_joined_through_something_else_are_left_out() {
    // A table on a 1 cm rug: table and floor are 1 cm apart, but the rug joins them.
    let s = scene(
        r#"{"version":2,"settings":{"voxelSize":0.005},"objects":[
        {"name":"floor","shape":{"op":"transform","translate":[0,-0.05,0],"child":{"op":"box","size":[4,0.1,4]}}},
        {"name":"rug","shape":{"op":"transform","translate":[0,0.005,0],"child":{"op":"box","size":[2,0.01,2]}}},
        {"name":"table","shape":{"op":"transform","translate":[0,0.41,0],"child":{"op":"box","size":[0.5,0.8,0.5]}}},
        {"name":"crate","shape":{"op":"transform","translate":[1.5,0.3,1.5],"child":{"op":"box","size":[0.3,0.3,0.3]}}}
      ]}"#,
    );
    let r = check(&s);
    let near: Vec<String> = r["nearMisses"].as_array().unwrap().iter().map(|n| format!("{}+{}", n["a"], n["b"])).collect();
    assert!(!near.iter().any(|n| n.contains("floor") && n.contains("table")), "{near:?}");
    // The crate floats 15 cm: a real problem, still reported.
    assert_eq!(r["floating"][0]["object"], "crate", "{}", r["summary"]);
}

#[test]
fn groups_whole_objects_and_all_copies_of_a_part() {
    let s = scene(
        r#"{"version":2,"settings":{"voxelSize":0.005},"objects":[
        {"name":"table","shape":{"op":"union","children":[
            {"op":"transform","translate":[0,0.72,0],"child":{"op":"box","size":[1.2,0.04,0.8]},"name":"top"},
            {"op":"transform","translate":[0.55,0.35,0],"child":{"op":"box","size":[0.05,0.7,0.05]},"name":"leg"},
            {"op":"transform","translate":[-0.55,0.35,0],"child":{"op":"box","size":[0.05,0.7,0.05]},"name":"leg"}]},
         "children":[{"name":"lamp","transform":{"translate":[0,0.84,0]},"shape":{"op":"sphere","radius":0.1}}]},
        {"name":"set","children":[
            {"name":"a","transform":{"translate":[1.0,0.1,0]},"shape":{"op":"sphere","radius":0.1}},
            {"name":"b","transform":{"translate":[1.5,0.1,0]},"shape":{"op":"sphere","radius":0.1}}]}
      ]}"#,
    );
    let ans: serde_json::Value = serde_json::from_str(
        &codeto3d_core::query_json(
            &s,
            r#"[{"between":["table#leg","set"]},{"between":["table#leg[0]","set"]},{"between":["table/*","set"]},{"between":["table","set"]}]"#,
        )
        .unwrap(),
    )
    .unwrap();
    // The nearer leg (x 0.575) to sphere a (x 0.9): 32.5 cm, the same for both legs as one.
    for i in [0, 1] {
        assert!((ans[i]["gap"]["gap"].as_f64().unwrap() - 0.325).abs() < 0.002, "{}", ans[i]);
    }
    // The table with its lamp (x -0.1..0.1, high up) is no nearer: a leg is still nearest.
    assert!((ans[2]["gap"]["gap"].as_f64().unwrap() - 0.325).abs() < 0.002, "{}", ans[2]);
    assert_eq!(ans[2]["a"], "table/*");
    let e = codeto3d_core::query_json(&s, r#"{"between":["set","set"]}"#).unwrap_err().to_string();
    assert!(e.contains("itself"), "{e}");
}

#[test]
fn a_zero_tolerance_still_answers() {
    let s = scene(
        r#"{"version":2,"settings":{"voxelSize":0.01},"objects":[
        {"name":"a","shape":{"op":"box","size":[1,1,1]}},
        {"name":"b","shape":{"op":"transform","translate":[0.999,0,0],"child":{"op":"box","size":[1,1,1]}}}
      ]}"#,
    );
    let t = std::time::Instant::now();
    let ans: serde_json::Value = serde_json::from_str(&codeto3d_core::query_json(&s, r#"{"between":["a","b"],"tolerance":0}"#).unwrap()).unwrap();
    assert_eq!(ans[0]["relation"], "overlapping", "{}", ans[0]);
    assert!(t.elapsed().as_secs_f32() < 20.0, "took {:?}", t.elapsed());
}

#[test]
fn a_liquid_held_inside_its_glass_rests_there() {
    // A glass (an open cylinder, 3 mm wall) on the floor with liquid 1 mm inside
    // it, as its child; and a ball hanging 2 mm off the glass's outside.
    let s = scene(
        r#"{"version":2,"settings":{"voxelSize":0.001},"objects":[
        {"name":"floor","shape":{"op":"transform","translate":[0,-0.05,0],"child":{"op":"box","size":[1,0.1,1]}}},
        {"name":"glass","shape":{"op":"subtract","base":{"op":"transform","translate":[0,0.06,0],"child":{"op":"cylinder","radius":0.04,"height":0.12}},
            "cuts":[{"op":"transform","translate":[0,0.068,0],"child":{"op":"cylinder","radius":0.037,"height":0.13}}]},
         "children":[{"name":"liquid","shape":{"op":"transform","translate":[0,0.04,0],"child":{"op":"cylinder","radius":0.036,"height":0.064}}}]},
        {"name":"ball","shape":{"op":"transform","translate":[0.062,0.1,0],"child":{"op":"sphere","radius":0.02}}}
      ]}"#,
    );
    let r = check(&s);
    let floating: Vec<&str> = r["floating"].as_array().unwrap().iter().map(|f| f["object"].as_str().unwrap()).collect();
    assert_eq!(floating, ["ball"], "{}", r["summary"]);
    assert_eq!(r["inside"].as_array().unwrap().len(), 1, "{}", r["summary"]);
    assert_eq!(r["inside"][0]["object"], "glass/liquid", "{}", r["summary"]);
    assert_eq!(r["inside"][0]["in"], "glass", "{}", r["summary"]);
    let near: Vec<String> = r["nearMisses"].as_array().unwrap().iter().map(|n| format!("{}+{}", n["a"], n["b"])).collect();
    assert!(!near.iter().any(|n| n.contains("liquid")), "{near:?}");
}

/// Placing bumpy shapes onto bumpy ones (rays across the mover, then the end
/// checked for overlap) lands where the exact slide does, within the
/// tolerance, and never in the target.
#[test]
fn quick_slides_onto_bumpy_shapes_match_the_exact_ones() {
    use codeto3d_core::prim::Prim;
    let prim = |prim: Prim| Sdf::Prim { prim, c: Vec3::ONE, m: 0 };
    let bumpy = |s: Sdf, amp: f32, freq: f32, seed: u32| Sdf::Displace { amp, freq, seed, child: Box::new(s) };
    let ground = body(&bumpy(prim(Prim::Box { half: Vec3::new(0.5, 0.1, 0.5), round: 0.0 }), 0.02, 6.0, 3), 0.01);
    let stone = body(&bumpy(prim(Prim::Sphere { r: 0.06 }), 0.006, 20.0, 5), 0.006);
    let tol = 0.5 * codeto3d_core::check::default_tol(0.006);
    let mut r = Rng(17);
    for _ in 0..12 {
        let off = Vec3::new(r.range(-0.35, 0.35), 0.3, r.range(-0.35, 0.35));
        let quick = codeto3d_core::check::slide_placing(&ground, &stone, off, -Vec3::Y, 1.0, tol).expect("lands on the ground");
        let exact = codeto3d_core::check::slide(&ground, &stone, off, -Vec3::Y, 1.0, tol).expect("lands on the ground");
        assert!((quick - exact).abs() <= tol, "quick {quick} exact {exact} (tol {tol}) at {off}");
        assert!(!spatial::overlapping(&ground, &stone, off - Vec3::Y * quick, tol), "in the ground at {off}");
    }
}

/// The overlaps `check` lists as mistakes, as "a+b".
fn overlap_names(r: &serde_json::Value, key: &str) -> Vec<String> {
    r[key].as_array().unwrap().iter().map(|o| format!("{}+{}", o["a"].as_str().unwrap(), o["b"].as_str().unwrap())).collect()
}

#[test]
fn a_layered_group_and_set_into_anything_are_meant() {
    // Armor: three plates in a layered group, each 2 cm into the next; one
    // plate also pokes into a post outside the group. A coral set into
    // anything ("*") sinks into a rock; a crab overlaps the rock by mistake.
    let s = scene(
        r#"{"version":2,"settings":{"voxelSize":0.01},"objects":[
        {"name":"armor","layered":true,"children":[
          {"name":"a","shape":{"op":"transform","translate":[0,0.5,0],"child":{"op":"box","size":[0.2,0.2,0.2]}}},
          {"name":"b","shape":{"op":"transform","translate":[0.18,0.5,0],"child":{"op":"box","size":[0.2,0.2,0.2]}}},
          {"name":"c","shape":{"op":"transform","translate":[0.36,0.5,0],"child":{"op":"box","size":[0.2,0.2,0.2]}}}
        ]},
        {"name":"post","shape":{"op":"transform","translate":[0.5,0.5,0],"child":{"op":"box","size":[0.1,1,0.1]}}},
        {"name":"rock","shape":{"op":"transform","translate":[2,0.25,0],"child":{"op":"box","size":[0.5,0.5,0.5]}}},
        {"name":"coral","setInto":["*"],"shape":{"op":"transform","translate":[2,0.55,0],"child":{"op":"box","size":[0.1,0.2,0.1]}}},
        {"name":"crab","shape":{"op":"transform","translate":[2.3,0.1,0],"child":{"op":"box","size":[0.2,0.2,0.2]}}}
      ]}"#,
    );
    let r = check(&s);
    let wrong = overlap_names(&r, "overlaps");
    let meant = overlap_names(&r, "setInto");
    for m in ["armor/a+armor/b", "armor/b+armor/c", "rock+coral"] {
        assert!(meant.contains(&m.to_string()), "{m} not meant: {meant:?}, {}", r["summary"]);
    }
    // Outside the group, and the crab: still mistakes.
    assert!(wrong.contains(&"armor/c+post".to_string()), "{wrong:?}");
    assert!(wrong.contains(&"rock+crab".to_string()), "{wrong:?}");
    assert_eq!(wrong.len(), 2, "{wrong:?}");
}

#[test]
fn a_group_set_into_a_group_covers_all_in_them() {
    // A group of two pegs set into a board made of two planks (a group).
    let s = scene(
        r#"{"version":2,"settings":{"voxelSize":0.01},"objects":[
        {"name":"board","children":[
          {"name":"plank1","shape":{"op":"transform","translate":[-0.25,0.05,0],"child":{"op":"box","size":[0.5,0.1,0.5]}}},
          {"name":"plank2","shape":{"op":"transform","translate":[0.25,0.05,0],"child":{"op":"box","size":[0.5,0.1,0.5]}}}
        ]},
        {"name":"pegs","setInto":["board"],"children":[
          {"name":"p1","shape":{"op":"transform","translate":[-0.25,0.12,0],"child":{"op":"box","size":[0.05,0.1,0.05]}}},
          {"name":"p2","shape":{"op":"transform","translate":[0.25,0.12,0],"child":{"op":"box","size":[0.05,0.1,0.05]}}}
        ]}
      ]}"#,
    );
    let r = check(&s);
    assert!(overlap_names(&r, "overlaps").is_empty(), "{}", r["summary"]);
    assert_eq!(overlap_names(&r, "setInto").len(), 2, "{}", r["summary"]);
}

#[test]
fn a_scene_without_ground_has_nothing_floating_or_buried() {
    // A space station: its middle at y = 0, a box floating in the air.
    let json = |ground: &str| {
        format!(
            r#"{{"version":2,"settings":{{"voxelSize":0.01{ground}}},"objects":[
            {{"name":"deck","shape":{{"op":"transform","translate":[0,-1,0],"child":{{"op":"box","size":[2,0.1,2]}}}}}},
            {{"name":"box","shape":{{"op":"transform","translate":[0,0.5,0],"child":{{"op":"box","size":[0.2,0.2,0.2]}}}}}}
          ]}}"#
        )
    };
    let r = check(&scene(&json("")));
    assert_eq!(r["belowGround"].as_array().unwrap().len(), 1, "{}", r["summary"]);
    assert_eq!(r["floating"].as_array().unwrap().len(), 1, "{}", r["summary"]);
    let r = check(&scene(&json(r#","ground":false"#)));
    assert!(r["belowGround"].as_array().unwrap().is_empty(), "{}", r["summary"]);
    assert!(r["floating"].as_array().unwrap().is_empty(), "{}", r["summary"]);
    // Dropping onto nothing says there is no ground.
    let falls = |ground: &str| codeto3d_core::parse_scene(&json(ground).replace(r#""name":"box","#, r#""name":"box","place":[{"drop":{}}],"#).replace("translate\":[0,0.5,0]", "translate\":[3,0.5,0]"));
    assert!(falls("").is_ok());
    let err = falls(r#","ground":false"#).err().expect("nothing under it").to_string();
    assert!(err.contains("no ground"), "{err}");
}
