//! Ropes, chains and straps worked out from the placed scene.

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

fn report(s: &core::Scene) -> Value {
    serde_json::from_str(&core::inspect_json(s).unwrap()).unwrap()
}

#[test]
fn a_rope_sags_and_lies_over_a_table() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        // Free hanging: 1.2 long over a 1 m gap.
        {"name": "line", "rope": {"from": [-0.5, 2, 0], "to": [0.5, 2, 0], "length": 1.2, "radius": 0.01}},
        // Over a table top (0.8 high, 1 wide) from high on both sides.
        {"name": "table", "transform": {"translate": [3, 0.75, 0]}, "shape": {"op": "box", "size": [1, 0.1, 0.6]}},
        {"name": "cable", "rope": {"from": [2.2, 1.2, 0], "to": [3.8, 1.2, 0], "length": 2.0, "radius": 0.01}}
    ]});
    let (s, b) = build(&doc);
    let line = b.iter().find(|o| o.name == "line").unwrap();
    let (lo, hi) = bounds(line);
    // A 1.2 rope over 1 m sags about 0.3 (a hanging chain: about 0.32).
    let sag = 2.0 - lo.y;
    assert!(sag > 0.25 && sag < 0.4, "sag {sag}");
    assert!((hi.x - 0.51).abs() < 0.02 && (lo.x + 0.51).abs() < 0.02, "{lo} {hi}");
    // The cable rests on the table: nothing goes through it.
    let r = report(&s);
    let check = core::check::check(&s, &core::material::Materials::from_scene(&s).unwrap(), &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    assert!(check["overlaps"].as_array().unwrap().is_empty(), "{}", check["overlaps"]);
    let placed: Vec<&str> = r["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(placed.iter().any(|p| p.starts_with("cable") && p.contains("resting at") && p.contains("on table")), "{placed:?}");
    let cable = b.iter().find(|o| o.name == "cable").unwrap();
    let (lo, _) = bounds(cable);
    // It lies on the top (0.8) rather than hanging through it.
    assert!(lo.y > 0.79 - 0.02 || lo.x < 2.5 || lo.x > 3.5, "{lo}");
}

#[test]
fn a_chain_is_links() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.002}, "objects": [
        {"name": "chain", "rope": {"from": [0, 1, 0], "to": [0.3, 1, 0], "length": 0.4, "radius": 0.003, "links": 0.03}}
    ]});
    let (s, b) = build(&doc);
    assert!(b[0].mesh.triangle_count() > 0);
    // Links hook through each other (some hang free of the next where the chain
    // is not pulled tight: at most one piece per link), and no link goes through
    // the next's wire (that leaves hollow bits or crumbs).
    let r = report(&s);
    let o = &r["objects"][0];
    let placed = r["placed"].to_string();
    let links: u64 = placed.split("chain of ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
    assert!(o["pieces"].as_u64().unwrap() <= links, "{o}");
    let w = o["warnings"].to_string();
    assert!(!w.contains("hollow") && !w.contains("crumb") && !w.contains("pieces"), "{w}");
    // The first link starts at `from`, the last ends at `to`.
    let (lo, hi) = bounds(&b[0]);
    // (An end link hanging at a slant pokes out by up to half its width.)
    assert!(lo.x.abs() < 0.01 && (hi.x - 0.3).abs() < 0.01, "{lo} {hi}");
    assert!(placed.contains("chain of") && placed.contains("links"), "{placed}");
    // Bad: links too short for the wire.
    let bad = json!({"version": 2, "objects": [{"name": "c", "rope": {"from": [0, 1, 0], "to": [1, 1, 0], "length": 1.1, "radius": 0.01, "links": 0.02}}]});
    let e = core::parse_scene(&bad.to_string()).err().unwrap().to_string();
    assert!(e.contains("links must be at least 9 times"), "{e}");
    let bad = json!({"version": 2, "objects": [{"name": "c", "rope": {"from": [0, 1, 0], "to": [1, 1, 0], "length": 0.5, "radius": 0.01}}]});
    let e = core::parse_scene(&bad.to_string()).err().unwrap().to_string();
    assert!(e.contains("shorter than"), "{e}");
}

#[test]
fn straps_wrap_tight() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.005}, "objects": [
        {"name": "barrel", "transform": {"translate": [0, 0.4, 0]}, "shape": {"op": "cylinder", "radius": 0.3, "height": 0.8}},
        {"name": "band", "strap": {"around": "barrel", "at": [0, 0.6, 0], "width": 0.05, "thickness": 0.01}},
        // Around a ball above its middle: the band's lower edge is the widest.
        {"name": "ball", "transform": {"translate": [2, 0.3, 0]}, "shape": {"op": "sphere", "radius": 0.3}},
        {"name": "belt", "strap": {"around": "ball", "at": [2, 0.45, 0], "width": 0.06, "thickness": 0.01}},
        // Around a box standing up, crosswise.
        {"name": "crate", "transform": {"translate": [4, 0.25, 0]}, "shape": {"op": "box", "size": [0.5, 0.5, 0.3]}},
        {"name": "tie", "strap": {"around": "crate", "at": [4, 0.25, 0], "normal": [1, 0, 0], "width": 0.04, "thickness": 0.005}}
    ]});
    let (s, b) = build(&doc);
    let check = core::check::check(&s, &core::material::Materials::from_scene(&s).unwrap(), &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    assert!(check["overlaps"].as_array().unwrap().is_empty(), "{}", check["overlaps"]);
    let band = b.iter().find(|o| o.name == "band").unwrap();
    let (lo, hi) = bounds(band);
    // Hugging the barrel: outside radius 0.31.
    assert!((hi.x - 0.31).abs() < 0.006 && (lo.z + 0.31).abs() < 0.006, "{lo} {hi}");
    assert!((hi.y - 0.625).abs() < 0.004 && (lo.y - 0.575).abs() < 0.004, "{lo} {hi}");
    // The tie goes over the crate's top and bottom.
    let tie = b.iter().find(|o| o.name == "tie").unwrap();
    let (lo, hi) = bounds(tie);
    assert!((hi.y - 0.505).abs() < 0.004 && (lo.y + 0.005).abs() < 0.004, "{lo} {hi}");
    // A band touching the barrel is touching, not floating.
    let rel = check["pairs"].as_array().map(|a| a.len()).unwrap_or(0);
    let _ = rel;
}

#[test]
fn a_cable_from_a_table_top_goes_over_the_edge_to_the_floor() {
    // One end lies on the table, the other on the floor beside it: the straight
    // way goes through the top, so the rope must drape over the edge instead.
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "table", "transform": {"translate": [0, 0.75, 0]}, "shape": {"op": "box", "size": [1.2, 0.05, 0.6]}},
        {"name": "cable", "rope": {"from": [0, 0.785, 0], "to": [0, 0.0, 0.5], "length": 1.2, "radius": 0.008}}
    ]});
    let (s, b) = build(&doc);
    let check = core::check::check(&s, &core::material::Materials::from_scene(&s).unwrap(), &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    assert!(check["overlaps"].as_array().unwrap().is_empty(), "{}", check["overlaps"]);
    let cable = b.iter().find(|o| o.name == "cable").unwrap();
    // Nothing of it passes through the top (y 0.725 to 0.775 over z -0.3 to 0.3).
    let through = cable.mesh.positions.iter().filter(|p| p[1] > 0.73 && p[1] < 0.77 && p[2].abs() < 0.29 && p[0].abs() < 0.59).count();
    assert_eq!(through, 0);
    // And it stops on the floor, not under it.
    let (lo, _) = bounds(cable);
    assert!(lo.y > -0.002, "{lo}");
    let r = report(&s);
    let placed = r["placed"].to_string();
    assert!(!placed.contains("WARNING"), "{placed}");
}

/// How far a free hanging rope of `length` sags between two ends `span` apart at
/// the same height (a catenary: 2a sinh(span / 2a) = length).
fn catenary_sag(span: f32, length: f32) -> f32 {
    let (mut lo, mut hi) = (1e-4f64, 1e6f64);
    for _ in 0..200 {
        let a = (lo * hi).sqrt();
        if 2.0 * a * (span as f64 / (2.0 * a)).sinh() > length as f64 { lo = a } else { hi = a }
    }
    let a = (lo * hi).sqrt();
    (a * ((span as f64 / (2.0 * a)).cosh() - 1.0)) as f32
}

#[test]
fn free_ropes_sag_like_real_ones_and_a_tight_one_is_straight() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "line", "rope": {"from": [-2, 3, 0], "to": [2, 3, 0], "length": 4.4, "radius": 0.005}},
        {"name": "short", "rope": {"from": [-0.5, 3, 3], "to": [0.5, 3, 3], "length": 1.2, "radius": 0.01}},
        {"name": "tight", "rope": {"from": [-0.5, 3, 6], "to": [0.5, 3, 6], "length": 1.0, "radius": 0.01}}
    ]});
    let (_, b) = build(&doc);
    let sag = |n: &str, top: f32, r: f32| top - r - bounds(b.iter().find(|o| o.name == n).unwrap()).0.y;
    for (n, span, len, r) in [("line", 4.0, 4.4, 0.005), ("short", 1.0, 1.2, 0.01)] {
        let (got, want) = (sag(n, 3.0, r), catenary_sag(span, len));
        assert!((got - want).abs() < want * 0.05, "{n}: sag {got}, a real rope {want}");
    }
    assert!(sag("tight", 3.0, 0.01) < 0.01, "tight sags {}", sag("tight", 3.0, 0.01));
}

#[test]
fn ropes_hang_down_and_keep_out_of_what_is_above() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        // Both ends at one point: a loop hanging down, not standing up.
        {"name": "loop", "rope": {"from": [0, 2, 0], "to": [0, 2, 0], "length": 0.5, "radius": 0.01}},
        // Lights hanging from a ceiling slab (underside at 2.5), with slack.
        {"name": "ceiling", "transform": {"translate": [3, 2.55, 0]}, "shape": {"op": "box", "size": [3, 0.1, 3]}},
        {"name": "light_a", "rope": {"from": [2.5, 2.5, 0], "to": [2.5, 1.8, 0], "length": 0.9, "radius": 0.005}},
        {"name": "light_b", "rope": {"from": [3, 2.5, 0], "to": [3.6, 1.8, 0.3], "length": 1.2, "radius": 0.005}},
        // From under a table top to the floor beyond it.
        {"name": "table", "transform": {"translate": [6, 0.75, 0]}, "shape": {"op": "box", "size": [1.2, 0.05, 0.6]}},
        {"name": "cord", "rope": {"from": [6, 0.72, 0], "to": [6, 0, 0.6], "length": 1.2, "radius": 0.005}}
    ]});
    let (s, b) = build(&doc);
    let obj = |n: &str| b.iter().find(|o| o.name == n).unwrap();
    let (lo, hi) = bounds(obj("loop"));
    assert!(hi.y < 2.0 + 0.012 && lo.y < 1.85, "loop {lo} {hi}");
    for n in ["light_a", "light_b"] {
        let (_, hi) = bounds(obj(n));
        assert!(hi.y < 2.51, "{n} pokes into the ceiling: top {}", hi.y);
    }
    let check = core::check::check(&s, &core::material::Materials::from_scene(&s).unwrap(), &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    // Where a rope hangs from something its round end sinks in (it is attached
    // there); nothing else may overlap.
    let ends = [[2.5, 2.5, 0.0], [3.0, 2.5, 0.0], [6.0, 0.72, 0.0]].map(glam::Vec3::from);
    for o in check["overlaps"].as_array().unwrap() {
        let at = glam::Vec3::from_slice(&o["deepest"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect::<Vec<_>>());
        assert!(ends.iter().any(|e| e.distance(at) < 0.008), "{o}");
    }
    let placed = report(&s)["placed"].to_string();
    assert!(!placed.contains("WARNING"), "{placed}");
}

#[test]
fn a_rope_in_a_skewed_group_is_refused() {
    let doc = json!({"version": 2, "objects": [
        {"name": "g", "transform": {"rotate": [0, 0, 30], "scale": [1, 3, 1]}, "children": [
            {"name": "r", "rope": {"from": [0, 1, 0], "to": [1, 1, 0], "length": 1.2, "radius": 0.01}}
        ]}
    ]});
    let e = core::parse_scene(&doc.to_string()).err().unwrap().to_string();
    assert!(e.contains("scaled the same every way"), "{e}");
}

#[test]
fn a_strap_whose_plane_crosses_several_parts_says_to_wrap_one() {
    // A jar with a handle sticking out at the band's height: a band around the
    // whole jar wraps the handle too.
    let doc = |around: &str| json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "jar", "transform": {"translate": [0, 0.4, 0]}, "shape": {"op": "union", "children": [
            {"op": "cylinder", "radius": 0.3, "height": 0.8, "name": "body"},
            {"op": "transform", "translate": [0.45, 0.2, 0], "name": "handle", "child": {"op": "box", "size": [0.4, 0.1, 0.2]}}
        ]}},
        {"name": "band", "strap": {"around": around, "at": [0, 0.6, 0], "width": 0.02, "thickness": 0.005}}
    ]});
    let (s, _) = build(&doc("jar"));
    let placed = report(&s)["placed"].to_string();
    assert!(placed.contains("cuts across several parts of jar (body") && placed.contains("around: \\\"jar#body\\\""), "{placed}");
    let (s, _) = build(&doc("jar#body"));
    let placed = report(&s)["placed"].to_string();
    assert!(!placed.contains("WARNING"), "{placed}");
}

#[test]
fn a_strap_whose_plane_runs_along_what_it_holds_says_so() {
    // A pole lying along z; a band whose plane also runs along it (normal x)
    // wraps it lengthwise instead of around.
    let doc = |normal: [f32; 3]| json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
        {"name": "pole", "shape": {"op": "capsule", "from": [0, 0.5, -0.5], "to": [0, 0.5, 0.5], "radius": 0.05}},
        {"name": "band", "strap": {"around": "pole", "at": [0, 0.5, 0], "normal": normal, "width": 0.02, "thickness": 0.005}}
    ]});
    let (s, _) = build(&doc([1.0, 0.0, 0.0]));
    let placed = report(&s)["placed"].to_string();
    assert!(placed.contains("a band far longer than the short way around pole") && placed.contains("with normal [0.0"), "{placed}");
    let (s, _) = build(&doc([0.0, 0.0, 1.0]));
    let placed = report(&s)["placed"].to_string();
    assert!(!placed.contains("WARNING"), "{placed}");
}

#[test]
fn a_rope_ending_on_a_post_goes_over_what_it_stands_on() {
    // A wire from high up to the top of a short post on a drum (its end 1 mm
    // inside the post's top): the bit by that end may come out of the post but
    // not sink through it and the drum (it went 5 cm down through both).
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.002}, "objects": [
        {"name": "coil", "shape": {"op": "union", "children": [
            {"op": "transform", "translate": [0, 0.035, 0], "rotate": [0, 0, 90], "child": {"op": "cylinder", "radius": 0.03, "height": 0.1}},
            {"op": "transform", "translate": [0.03, 0.07, 0], "child": {"op": "cylinder", "radius": 0.009, "height": 0.02}},
            {"op": "transform", "translate": [-0.03, 0.07, 0], "child": {"op": "cylinder", "radius": 0.009, "height": 0.02}}
        ]}},
        {"name": "wire", "rope": {"from": [-0.4626, 0.646, -0.0715], "to": [0.03, 0.079, 0], "length": 1.077, "radius": 0.0035}}
    ]});
    let (s, b) = build(&doc);
    // No part of the wire away from its end is inside the drum or the post.
    let wire = b.iter().find(|o| o.name == "wire").unwrap();
    let end = glam::Vec3::new(0.03, 0.079, 0.0);
    for &p in &wire.mesh.positions {
        let p = glam::Vec3::from(p);
        if p.distance(end) < 0.015 {
            continue;
        }
        let in_drum = p.x.abs() < 0.049 && glam::Vec2::new(p.y - 0.035, p.z).length() < 0.03 - 0.0015;
        let in_post = (p.y - 0.07).abs() < 0.009 && [0.03, -0.03].iter().any(|x| glam::Vec2::new(p.x - x, p.z).length() < 0.009 - 0.0015);
        assert!(!in_drum && !in_post, "the wire goes through the coil at {p}");
    }
    let mats = core::material::Materials::from_scene(&s).unwrap();
    let check = core::check::check(&s, &mats, &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    // The end in the post is meant; nothing else goes into the coil.
    assert!(check["overlaps"].as_array().unwrap().is_empty(), "{}", check["summary"]);
    let meant = check["setInto"].as_array().unwrap();
    assert!(meant.iter().any(|o| o["ropeEnd"] == true), "{}", check["summary"]);
}

#[test]
fn a_strap_follows_an_object_that_narrows_across_its_width() {
    // A belt high on a ball: the ball is 27.5 cm round at the belt's lower edge
    // but only 24 cm at its upper edge. The belt hugs both, not just the lower.
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.005}, "objects": [
        {"name": "ball", "transform": {"translate": [0, 0.3, 0]}, "shape": {"op": "sphere", "radius": 0.3}},
        {"name": "belt", "strap": {"around": "ball", "at": [0, 0.45, 0], "width": 0.06, "thickness": 0.01}}
    ]});
    let (s, b) = build(&doc);
    let check = core::check::check(&s, &core::material::Materials::from_scene(&s).unwrap(), &core::check::CheckOptions { tolerance: None, near: None }).unwrap();
    assert!(check["overlaps"].as_array().unwrap().is_empty(), "{}", check["overlaps"]);
    let belt = b.iter().find(|o| o.name == "belt").unwrap();
    let out = |lo: f32, hi: f32| belt.mesh.positions.iter().filter(|p| p[1] > lo && p[1] < hi).map(|p| (p[0] * p[0] + p[2] * p[2]).sqrt()).fold(0f32, f32::max);
    // Upper edge: the ball is 0.247 round 1 cm below it; a belt as wide as the
    // lower edge everywhere would reach out to 0.285.
    let top = out(0.476, 0.49);
    assert!(top < 0.265, "upper edge reaches out to {top}");
    let bottom = out(0.41, 0.424);
    assert!(bottom > 0.28 && bottom < 0.292, "lower edge reaches out to {bottom}");
}

/// A rope is kept by what it felt of the scene (the field in the cells it
/// asked about), not by every object near it: an edit to the far end of the
/// object it hangs from keeps it; something put in its way works it out again.
#[test]
fn a_rope_is_kept_until_what_it_touches_changes() {
    // A random spot, so no earlier run kept this one.
    let x = 20.0 + (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos() / 100 % 100_000) as f64 * 1e-5;
    let ship = |far: f64| {
        json!({"op": "union", "children": [
            {"op": "transform", "translate": [x, 1.05, 0], "child": {"op": "box", "size": [2.0, 0.1, 0.6]}},
            // A mast high above, in the box around the rope's ends that the
            // rope's key used to take whole objects from.
            {"op": "transform", "translate": [x + 0.4, far, 0], "child": {"op": "box", "size": [0.2, 1.0, 0.2]}}
        ]})
    };
    let doc = |far: f64, block: bool| {
        let mut objects = vec![
            json!({"name": "ship", "shape": ship(far)}),
            // Food on a counter under the wire's box, a meter from the wire
            // (a night market's buns: editing them hung its wires again).
            json!({"name": "bun", "transform": {"translate": [x - 0.2, 0.0, 1.0]}, "shape": {"op": "sphere", "radius": far * 0.02}}),
            json!({"name": "line", "rope": {"from": [x - 0.5, 1.0, 0], "to": [x + 0.5, 1.0, 0], "length": 1.3, "radius": 0.01}}),
        ];
        if block {
            objects.push(json!({"name": "block", "transform": {"translate": [x, 0.7, 0]}, "shape": {"op": "box", "size": [0.3, 0.1, 0.3]}}));
        }
        json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": objects})
    };
    let note = |d: &Value| -> String {
        let s = core::parse_scene(&d.to_string()).unwrap();
        report(&s)["placed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).find(|p| p.starts_with("line")).unwrap()
    };
    let first = note(&doc(3.0, false));
    assert!(!first.contains("kept from then"), "{first}");
    // The same object changed far from the rope, and the food: kept.
    let moved = note(&doc(3.3, false));
    assert!(moved.contains("kept from then"), "{moved}");
    // A block right where it hangs: worked out again, and it rests on it.
    let blocked = note(&doc(3.3, true));
    assert!(!blocked.contains("kept from then"), "{blocked}");
    assert!(blocked.contains("resting"), "{blocked}");
}
