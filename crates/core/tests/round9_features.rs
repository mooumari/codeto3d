//! Round 9 features: the bricks pattern, curtains gathered on a rod, things
//! hung along a rope, and paint on cloth in the sheet's own flat frame.

use codeto3d_core as core;
use core::pattern::{Bricks, Kind, Pattern};
use glam::Vec3;
use serde_json::{json, Value};

fn bricks(width: f32, height: f32, mortar: f32) -> Pattern {
    let mut p = Pattern::new(Kind::Bricks, Some(Vec3::new(0.5, 0.5, 0.5)), None, height, Vec3::Y, 1.0, 3);
    p.set_bricks(Bricks { width: width / height, mortar: mortar / height, offset: 0.5, jitter: 0.0, vary: 0.0 });
    p
}

fn near(a: Vec3, b: Vec3, tol: f32) -> bool {
    (a - b).abs().max_element() < tol
}

#[test]
fn bricks_have_mortar_between_rows_and_blocks() {
    let p = bricks(0.2, 0.1, 0.01);
    let red = Vec3::new(0.4, 0.05, 0.02);
    let n = Vec3::Z;
    // A flat wall facing +z, 3 m out (bigger than a block: its blocks are
    // fitted round a circle that big).
    let at = |x: f32, y: f32| p.look(Vec3::new(x, y, 3.0), n, red, 0.8, 0.0005);
    // On a row's bottom edge: mortar.
    assert!(near(at(0.05, 0.0).color, Vec3::splat(0.5), 0.02), "{}", at(0.05, 0.0).color);
    // In the middle of a block (rows 0.1 high): the block's color.
    let mid = at(0.0 + 0.031, 0.05).color;
    assert!(mid.distance(red) < 0.05, "{mid}");
    // The rows above and below are shifted half a block: where row 0 has a
    // joint (between blocks), row 1 has a block's middle.
    let joint_x = (0..400).map(|i| i as f32 * 0.001).find(|&x| at(x, 0.05).color.distance(Vec3::splat(0.5)) < 0.05).expect("a joint along row 0");
    assert!(at(joint_x, 0.15).color.distance(red) < 0.05, "row 1 at x {joint_x} is a block: {}", at(joint_x, 0.15).color);
    // The mortar is sunk in: across a joint the normal tilts toward it.
    let l = at(joint_x - 0.008, 0.05).normal;
    let r = at(joint_x + 0.008, 0.05).normal;
    assert!(l.x > 0.05 && r.x < -0.05, "edges lean in: {l} {r}");
    // Seen from far (a pixel wider than a block): an even blend, the same everywhere.
    let far = |x: f32| p.look(Vec3::new(x, 0.37, 3.0), n, red, 0.8, 0.5).color;
    assert!(near(far(0.0), far(0.13), 1e-3), "{} {}", far(0.0), far(0.13));
}

#[test]
fn bricks_go_round_a_tower_without_a_seam() {
    let p = bricks(0.3, 0.15, 0.015);
    let stone = Vec3::new(0.5, 0.45, 0.4);
    // Round a tower 1.3 m across (centered on its axis), on one row: the
    // blocks fit a whole number of times, so just either side of the
    // back (where the angle jumps from +180 to -180 degrees) is one block or
    // one joint, not a half block.
    let r = 1.3;
    let mut seen_joints = 0;
    let mut last = None;
    for i in 0..3600 {
        let a = std::f32::consts::PI * (i as f32 / 1800.0 - 1.0);
        let n = Vec3::new(a.cos(), 0.0, a.sin());
        let c = p.look(n * r + Vec3::Y * 0.07, n, stone, 0.8, 0.001).color;
        let joint = c.distance(Vec3::splat(0.5)) < 0.03;
        if joint && last == Some(false) {
            seen_joints += 1;
        }
        last = Some(joint);
    }
    // The block count round: 2 pi 1.3 / 0.3 = 27.2, so 27 blocks.
    assert_eq!(seen_joints, 27);
    let a = std::f32::consts::PI - 1e-3;
    let side = |a: f32| {
        let n = Vec3::new(a.cos(), 0.0, a.sin());
        p.look(n * r + Vec3::Y * 0.07, n, stone, 0.8, 0.001).color
    };
    assert!(near(side(a), side(-a), 0.01), "{} {}", side(a), side(-a));
}

#[test]
fn a_bricks_material_is_read_from_a_scene() {
    let doc = |pattern: Value| {
        json!({"version": 2, "materials": {"brick": {"color": "#a04030", "pattern": pattern}},
            "objects": [{"name": "wall", "material": "brick", "shape": {"op": "box", "size": [2, 1, 0.2]}}]})
    };
    let s = core::parse_scene(&doc(json!({"kind": "bricks", "size": [0.22, 0.07], "mortar": 0.01, "jitter": 0.3})).to_string()).unwrap();
    let mats = core::Materials::from_scene(&s).unwrap();
    let pat = mats.list.iter().find_map(|m| m.pattern.clone()).unwrap();
    let b = pat.bricks.unwrap();
    assert!((b.width - 0.22 / 0.07).abs() < 1e-4 && (b.mortar - 0.01 / 0.07).abs() < 1e-4 && b.jitter == 0.3, "{b:?}");
    for (bad, says) in [
        (json!({"kind": "bricks", "scale": 0.1}), "not scale"),
        (json!({"kind": "wood", "mortar": 0.01}), "for kind \"bricks\" only"),
        (json!({"kind": "bricks", "size": [0.2, 0.06], "mortar": 0.05}), "mortar must be"),
    ] {
        let s = core::parse_scene(&doc(bad).to_string());
        let e = match s {
            Ok(s) => core::Materials::from_scene(&s).err().unwrap().0,
            Err(e) => e.0,
        };
        assert!(e.contains(says), "{e}");
    }
}

fn built(doc: &Value) -> (core::Scene, Vec<core::BuiltObject>) {
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let b = core::build_objects(&s, &mats).unwrap();
    (s, b)
}

fn bounds(b: &core::BuiltObject) -> (Vec3, Vec3) {
    b.mesh.positions.iter().fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), &p| (lo.min(p.into()), hi.max(p.into())))
}

#[test]
fn a_gathered_curtain_hangs_in_even_folds_on_its_rod() {
    let doc = json!({"version": 2, "objects": [
        {"name": "curtain", "cloth": {"size": [1.2, 1.0], "at": [0, 1.5, 0], "hang": true, "spacing": 0.025,
            "gather": {"width": 0.6, "pleats": 5}}}
    ]});
    let (_, b) = built(&doc);
    let c = b.iter().find(|o| o.name == "curtain").unwrap();
    let (lo, hi) = bounds(c);
    // Held across the rod's 60 cm, not the sheet's 1.2 m (it spreads a
    // little lower down).
    assert!(hi.x - lo.x < 0.8 && hi.x - lo.x > 0.55, "{lo} {hi}");
    // Folded front to back: deep pleats, even near the bottom.
    assert!(hi.z - lo.z > 0.06, "{lo} {hi}");
    // Five folds forward along the top: count the crests of z along x.
    let mut top: Vec<[f32; 3]> = c.mesh.positions.iter().copied().filter(|p| p[1] > 1.46).collect();
    top.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let bins = 60;
    let mut zs = vec![f32::NEG_INFINITY; bins];
    for p in &top {
        let k = (((p[0] + 0.3) / 0.6 * bins as f32) as usize).min(bins - 1);
        zs[k] = zs[k].max(p[2]);
    }
    let zs: Vec<f32> = zs.into_iter().filter(|z| z.is_finite()).collect();
    let mid = (zs.iter().copied().fold(f32::MIN, f32::max) + zs.iter().copied().fold(f32::MAX, f32::min)) * 0.5;
    let crests = zs.windows(2).filter(|w| w[0] <= mid && w[1] > mid).count() + usize::from(zs[0] > mid);
    assert_eq!(crests, 5, "{zs:?}");
}

#[test]
fn gather_is_checked() {
    for (cloth, says) in [
        (json!({"size": [1.0, 1.0], "at": [0, 2, 0], "gather": {"width": 0.5}}), "hang: true"),
        (json!({"size": [1.0, 1.0], "at": [0, 2, 0], "hang": true, "gather": {"width": 1.2}}), "less than the sheet's width"),
        (json!({"size": [1.0, 1.0], "at": [0, 2, 0], "hang": true, "pin": "back", "gather": {"width": 0.5}}), "give no pin"),
        (json!({"size": [1.0, 1.0], "at": [0, 2, 0], "hang": true, "spacing": 0.1, "gather": {"width": 0.5, "pleats": 4}}), "at least 6 cloth points"),
    ] {
        let doc = json!({"version": 2, "objects": [{"name": "c", "cloth": cloth}]});
        let e = core::parse_scene(&doc.to_string()).err().expect("an error").0;
        assert!(e.contains(says), "{e}");
    }
}

#[test]
fn things_hang_along_a_sagging_rope() {
    let fish = |name: &str, at: f32| json!({"name": name, "shape": {"op": "box", "size": [0.04, 0.2, 0.02]}, "place": [{"onRope": {"rope": "line", "at": at, "gap": 0.01}}]});
    let doc = json!({"version": 2, "objects": [
        {"name": "line", "rope": {"from": [-1, 2, 0], "to": [1, 2, 0], "length": 2.3, "radius": 0.005}},
        fish("middle", 0.5),
        fish("quarter", 0.25),
        fish("end", 0.0)
    ]});
    let (s, b) = built(&doc);
    let top = |name: &str| {
        let o = b.iter().find(|o| o.name == name).unwrap();
        let (lo, hi) = bounds(o);
        Vec3::new((lo.x + hi.x) * 0.5, hi.y, (lo.z + hi.z) * 0.5) + Vec3::from(o.transform.translate)
    };
    let rope = b.iter().find(|o| o.name == "line").unwrap();
    let (rlo, _) = bounds(rope);
    let rlo = rlo + Vec3::from(rope.transform.translate);
    // The middle one hangs under the rope's lowest point (its sag), the gap and
    // the rope's radius below its middle line.
    let m = top("middle");
    assert!(m.x.abs() < 0.02, "{m}");
    assert!((m.y - (rlo.y - 0.01)).abs() < 0.01, "top {m}, rope's lowest {rlo}");
    // A quarter of the way along: higher than the middle, on the rope's curve
    // (a 2.3 m rope over 2 m sags about 50 cm; a quarter along about 3/4 of it).
    let q = top("quarter");
    assert!(q.x < -0.3 && q.x > -0.7, "{q}");
    assert!(q.y > m.y + 0.05 && q.y < 2.0, "{q} {m}");
    // At the end: right under where the rope is tied.
    let e = top("end");
    assert!(near(e, Vec3::new(-1.0, 2.0 - 0.015, 0.0), 0.01), "{e}");
    // Said in the placing notes.
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let placed: Vec<&str> = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(placed.iter().any(|p| p.contains("hung under line at 0.5")), "{placed:?}");
    // Not a rope: said.
    let bad = json!({"version": 2, "objects": [
        {"name": "post", "shape": {"op": "box", "size": [0.1, 1, 0.1]}},
        {"name": "x", "shape": {"op": "sphere", "radius": 0.1}, "place": [{"onRope": {"rope": "post", "at": 0.5}}]}
    ]});
    let e = core::parse_scene(&bad.to_string()).err().unwrap().0;
    assert!(e.contains("not a rope"), "{e}");
}

#[test]
fn paint_on_cloth_follows_the_sheet() {
    let gold = core::color::parse_color("#ffcc00").unwrap();
    // A tablecloth over a table, a stripe painted along its front edge (on the
    // flat sheet: y from -0.9 to -0.85 of its 0.9 depth).
    let doc = json!({"version": 2, "objects": [
        {"name": "table", "shape": {"op": "transform", "translate": [0, 0.5, 0], "child": {"op": "box", "size": [0.6, 0.04, 0.4]}}},
        {"name": "cloth", "cloth": {"size": [0.9, 0.9], "at": [0, 0.65, 0], "spacing": 0.025,
            "paint": [{"region": {"op": "color", "color": "#ffcc00", "child": {"op": "transform", "translate": [0, -0.87, 0], "child": {"op": "box", "size": [2, 0.06, 0.05]}}}}]}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::Materials::from_scene(&s).unwrap();
    let world = core::sdf::compile_world(&s, &mats, None).unwrap();
    let tape = core::tape::Tape::compile(&world);
    let mut ev = core::tape::Evaluator::new(&tape);
    let b = core::build_objects(&s, &mats).unwrap();
    let cloth = b.iter().find(|o| o.name == "cloth").unwrap();
    let (mut on_top, mut painted) = (0, Vec::new());
    for p in &cloth.mesh.positions {
        let p = Vec3::from(*p);
        let (a, t) = (world.sample(p).c, ev.sample(p).c);
        assert!(near(a, t, 1e-4), "the fast evaluator agrees: {a} {t}");
        if near(a, gold, 0.02) {
            painted.push(p);
        } else if p.y > 0.5 {
            on_top += 1;
        }
    }
    // The stripe is on the front flap, hanging down past the table's edge
    // (not out flat, where it would be on the flat sheet), and nowhere on top.
    assert!(painted.len() > 20, "{}", painted.len());
    assert!(painted.iter().all(|p| p.z > 0.19 && p.y < 0.5), "{:?}", painted.iter().find(|p| !(p.z > 0.19 && p.y < 0.5)));
    assert!(on_top > 100);
    // It goes right across the flap.
    let (lo, hi) = painted.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.x), hi.max(p.x)));
    assert!(lo < -0.3 && hi > 0.3, "{lo} {hi}");
}
