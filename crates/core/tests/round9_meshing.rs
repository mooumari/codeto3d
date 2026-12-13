//! Round 9 (car factory, treehouse, rocket, cable car): slow meshing for few
//! triangles. Wire mesh fences, plank decks and bridges, revolved roofs made
//! exactly from their sides; painted shapes, smooth outlines and zoomed
//! pictures quicker.

use std::collections::HashMap;

use codeto3d_core as core;
use core::prim::Polygon;
use core::BuiltObject;
use glam::{Vec2, Vec3};
use serde_json::{json, Value};

fn build(doc: &Value) -> Vec<BuiltObject> {
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::Materials::from_scene(&s).unwrap();
    core::build_objects(&s, &mats).unwrap()
}

/// Edges used by other than two triangles (0 for a closed surface).
fn open_edges(o: &BuiltObject) -> usize {
    let key = |i: u32| Vec3::from(o.mesh.positions[i as usize]).to_array().map(f32::to_bits);
    let mut count: HashMap<([u32; 3], [u32; 3]), i32> = HashMap::new();
    for t in o.mesh.indices.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (key(t[k]), key(t[(k + 1) % 3]));
            *count.entry(if a < b { (a, b) } else { (b, a) }).or_default() += 1;
        }
    }
    count.values().filter(|&&n| n != 2).count()
}

/// The farthest a corner of the mesh lies off the shape.
fn farthest_off(o: &BuiltObject) -> f32 {
    o.mesh.positions.iter().map(|p| o.shape.dist(Vec3::from(*p)).abs()).fold(0.0, f32::max)
}

fn tris(o: &BuiltObject) -> usize {
    o.mesh.indices.len() / 3
}

/// A fence panel's wire mesh: upright wires 7 mm thick every 5 cm crossing
/// level ones, as two repeats of boxes joined, on cells of 12 cm.
fn wire_mesh(nx: u32, ny: u32) -> Value {
    json!({"op": "union", "children": [
        {"op": "repeat", "child": {"op": "box", "size": [0.007, 0.05 * ny as f32, 0.007], "round": 0}, "spacing": [0.05, 0, 0], "count": [nx, 1, 1]},
        {"op": "repeat", "child": {"op": "box", "size": [0.05 * nx as f32, 0.007, 0.007], "round": 0}, "spacing": [0, 0.05, 0], "count": [1, ny, 1]}
    ]})
}

#[test]
fn a_wire_mesh_of_crossing_repeats_is_made_exactly() {
    // On the grid its wires needed cells of 3 mm: 18 s of work for 20
    // thousand triangles. Made from the boxes' faces: about the same count.
    let doc = json!({"version": 2, "objects": [{"name": "mesh", "voxelSize": 0.1188, "shape": wire_mesh(25, 36)}]});
    let t = std::time::Instant::now();
    let o = build(&doc).remove(0);
    let took = t.elapsed().as_secs_f32();
    assert!(o.exact, "not made exactly ({} triangles)", tris(&o));
    assert!(tris(&o) < 30_000, "{} triangles", tris(&o));
    assert_eq!(open_edges(&o), 0, "the wire mesh is not closed");
    let off = farthest_off(&o);
    assert!(off < 1e-3, "a corner {off} off the wires");
    assert!(took < 10.0, "{took} s");
}

#[test]
fn a_plank_deck_cut_to_a_prism_is_made_exactly() {
    // Planks repeated, overlapped with a 12-sided prism (a cylinder sliced
    // flat 12 times) and a hole cut for the trunk: 19 s of work for 1,332
    // triangles on the grid.
    let mut prism = json!({"op": "cylinder", "radius": 4.5, "height": 1, "round": 0});
    for i in 0..12 {
        let a = std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / 12.0;
        prism = json!({"op": "slice", "child": prism, "normal": [a.cos(), 0, a.sin()], "offset": 3.0 * (std::f32::consts::PI / 12.0).cos()});
    }
    let deck = json!({"op": "subtract",
        "base": {"op": "intersect", "children": [
            {"op": "repeat", "child": {"op": "box", "size": [6.2, 0.06, 0.18], "round": 0}, "spacing": [0, 0, 0.2], "count": [1, 1, 30]},
            prism]},
        "cuts": [{"op": "transform", "child": {"op": "cylinder", "radius": 0.6, "height": 1, "round": 0}, "translate": [0.5, 0, 0]}]});
    let doc = json!({"version": 2, "objects": [{"name": "deck", "voxelSize": 0.012, "shape": deck}]});
    let t = std::time::Instant::now();
    let o = build(&doc).remove(0);
    let took = t.elapsed().as_secs_f32();
    assert!(o.exact, "not made exactly ({} triangles)", tris(&o));
    assert!(tris(&o) < 2500, "{} triangles", tris(&o));
    assert_eq!(open_edges(&o), 0, "the deck is not closed");
    // (The trunk's hole is a prism of the cylinder, within its tolerance.)
    let off = farthest_off(&o);
    assert!(off < 0.003, "a corner {off} off the deck");
    // Nothing of the deck beyond the prism's flat sides.
    let r = o.mesh.positions.iter().map(|p| Vec2::new(p[0], p[2]).length()).fold(0.0, f32::max);
    assert!(r <= 3.0 + 1e-3, "a plank reaches {r} out");
    assert!(took < 5.0, "{took} s");
}

#[test]
fn turned_planks_apart_are_each_a_box() {
    // A bridge of 21 planks, each turned a little: cut by each other's far
    // faces they came apart in slivers, one turned the wrong way, and were
    // made on the grid (4 s for 382 triangles). Apart, each is its own box.
    let planks: Vec<Value> = (0..21)
        .map(|i| {
            let jit = ((i * 37) % 7) as f32 / 7.0 - 0.5;
            let tilt = 8.0 - i as f32 * 0.8;
            json!({"op": "transform", "translate": [0.0, 0.02 * (i as f32 - 10.0).powi(2) * 0.1, i as f32 * 0.27],
                "rotate": [tilt, jit * 6.0, 0.0],
                "child": {"op": "box", "size": [0.9 + jit * 0.08, 0.045, 0.2], "round": 0}})
        })
        .collect();
    let doc = json!({"version": 2, "objects": [{"name": "planks", "voxelSize": 0.012, "shape": {"op": "union", "children": planks}}]});
    let o = build(&doc).remove(0);
    assert!(o.exact, "not made exactly ({} triangles)", tris(&o));
    assert_eq!(tris(&o), 21 * 12);
    assert_eq!(open_edges(&o), 0);
}

#[test]
fn a_revolved_saw_tooth_roof_is_made_from_rings_of_sides() {
    // A cone roof of 9 rows of shingles (a revolved saw-tooth outline) with a
    // trunk cut through it: 10 s of work and 12 thousand triangles on the
    // grid; as rings of flat sides within the tolerance, a few thousand.
    let (r, rr, h) = (0.95f32, 1.3f32, 1.5f32);
    let mut prof: Vec<[f32; 2]> = Vec::new();
    for k in 0..9 {
        let (s0, s1) = (k as f32 / 9.0, (k + 1) as f32 / 9.0);
        prof.push([rr * s0, h * (1.0 - s0)]);
        prof.push([rr * s1 + 0.05, h * (1.0 - s1)]);
    }
    prof.extend([[rr + 0.05, -0.05], [r - 0.15, -0.05], [0.0, h - 0.25]]);
    let roof = json!({"op": "subtract", "base": {"op": "revolve", "points": prof},
        "cuts": [{"op": "transform", "child": {"op": "cylinder", "radius": 0.5, "height": 4, "round": 0}, "translate": [-1.6, 1, 0]}]});
    let doc = json!({"version": 2, "objects": [{"name": "roof", "voxelSize": 0.012, "shape": roof}]});
    let t = std::time::Instant::now();
    let o = build(&doc).remove(0);
    let took = t.elapsed().as_secs_f32();
    assert!(o.exact, "not made exactly ({} triangles)", tris(&o));
    assert!(tris(&o) < 4000, "{} triangles", tris(&o));
    assert_eq!(open_edges(&o), 0, "the roof is not closed");
    // Within the simplifying tolerance (a quarter of a cell) of the shape.
    let off = farthest_off(&o);
    assert!(off <= 0.012 * 0.25, "a corner {off} off the roof");
    assert!(took < 5.0, "{took} s");
}

/// A smooth outline of many short edges (a pine tier's profile, as
/// `revolve(..., {smooth: true})` makes it): a droop of 170 corners.
fn tier_profile() -> Vec<Vec2> {
    let mut pts = vec![Vec2::new(0.0, 1.2)];
    let n = 170;
    for i in 1..n {
        let t = i as f32 / n as f32;
        let a = t * std::f32::consts::PI;
        // Out along the top to the tip, back in underneath.
        let r = 1.3 * a.sin().powf(0.7);
        let y = 1.2 * (1.0 - t) * (1.0 - t) + 0.3 * t * (1.0 - t) + 0.5 * t * t - 0.4 * a.sin() * t;
        pts.push(Vec2::new(r, y));
    }
    pts.push(Vec2::new(0.0, 0.5));
    pts
}

/// The exact signed distance to a revolve's profile, every edge tried
/// (edges on the axis left out of the distance, not of the sign).
fn brute(pts: &[Vec2], p: Vec2) -> f32 {
    let n = pts.len();
    let (mut d2, mut inside) = (f32::INFINITY, false);
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        if !(a.x <= 0.0 && b.x <= 0.0) {
            let e = b - a;
            let t = ((p - a).dot(e) / e.length_squared()).clamp(0.0, 1.0);
            d2 = d2.min((p - a - e * t).length_squared());
        }
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    if inside { -d2.sqrt() } else { d2.sqrt() }
}

#[test]
fn a_smooth_outline_measures_the_same_near_and_far() {
    // Out past its grid a point tried every edge (each tier of a pine, for
    // the points on the others: three times the work); now only the runs of
    // edges near it. The same distance either way, and on the grid too.
    let pts = tier_profile();
    let poly = Polygon::profile(&pts).unwrap();
    let mut x = 0.123f32;
    for i in 0..20_000 {
        x = (x * 7.31 + 0.37).fract();
        let y = (i as f32 * 0.618_034).fract();
        // From well inside the box out to four times its size.
        let s = if i % 2 == 0 { 2.0 } else { 9.0 };
        let p = Vec2::new(x * s - s * 0.3, y * s - s * 0.4);
        let (got, want) = (poly.dist(p), brute(&pts, p));
        // (Points right on an edge can take either sign.)
        if want.abs() > 1e-4 {
            assert!((got - want).abs() <= 1e-4 * (1.0 + want.abs()), "at {p:?}: {got} not {want}");
        }
    }
}

#[test]
fn a_smooth_outline_is_made_quickly() {
    // Its grid of cells, each with the edges near it, took 35 ms per outline
    // trying every edge for every cell: a pine of twelve such tiers 0.8 s,
    // fourteen pines 10 s before a zoomed picture of the file could start.
    let pts = tier_profile();
    let t = std::time::Instant::now();
    for _ in 0..12 {
        std::hint::black_box(Polygon::profile(&pts).unwrap());
    }
    let took = t.elapsed().as_secs_f32();
    assert!(took < 1.0, "{took} s for twelve outlines");
}

#[test]
fn the_same_outline_in_many_objects_is_made_once() {
    // Fourteen pines of three shapes: each outline compiled once a run.
    let prof: Vec<[f32; 2]> = tier_profile().iter().map(|p| [p.x, p.y]).collect();
    let objects: Vec<Value> = (0..14)
        .map(|i| json!({"name": format!("pine_{i}"), "transform": {"translate": [i as f32 * 3.0, 0, 0]}, "shape": {"op": "revolve", "points": prof}}))
        .collect();
    let s = core::parse_scene(&json!({"version": 2, "objects": objects}).to_string()).unwrap();
    let mats = core::Materials::from_scene(&s).unwrap();
    let world = core::sdf::compile_world(&s, &mats, None).unwrap();
    fn revolves(s: &core::sdf::Sdf, out: &mut Vec<std::sync::Arc<Polygon>>) {
        use core::sdf::Sdf;
        match s {
            Sdf::Prim { prim: core::prim::Prim::Revolve { poly }, .. } => out.push(poly.clone()),
            Sdf::Union { children, .. } => children.iter().for_each(|c| revolves(c, out)),
            Sdf::Transform { child, .. } | Sdf::Named { child, .. } => revolves(child, out),
            _ => {}
        }
    }
    let mut polys = Vec::new();
    revolves(&world, &mut polys);
    assert_eq!(polys.len(), 14);
    assert!(polys.iter().all(|p| std::sync::Arc::ptr_eq(p, &polys[0])), "made more than once");
}

#[test]
fn distances_skip_what_only_paints() {
    // A plain cylinder with panel lines and lettering painted on: every
    // distance the simplifier asked worked out the paint too (8 s of work
    // for 734 triangles). The distance is the same without it.
    let mut shape = json!({"op": "cylinder", "radius": 1.85, "height": 28, "round": 0});
    for k in 0..6 {
        let y = -10.0 + k as f32 * 4.0;
        shape = json!({"op": "paint", "child": shape, "region": {"op": "transform", "translate": [0, y, 0],
            "child": {"op": "box", "size": [6, 0.05, 6], "round": 0}}});
    }
    let s = core::parse_scene(&json!({"version": 2, "objects": [{"name": "stage", "shape": shape}]}).to_string()).unwrap();
    let mats = core::Materials::from_scene(&s).unwrap();
    let sdf = core::sdf::compile_world(&s, &mats, None).unwrap();
    let tape = core::tape::Tape::compile(&sdf);
    let mut ev = core::tape::Evaluator::new(&tape);
    let pts: Vec<Vec3> = (0..500).map(|i| {
        let t = i as f32 * 0.37;
        Vec3::new(2.0 * t.sin(), (i as f32 * 0.061) % 30.0 - 15.0, 2.0 * t.cos())
    }).collect();
    let mut d = vec![0.0; pts.len()];
    ev.eval_many(&pts, &mut d);
    for (p, d) in pts.iter().zip(&d) {
        let want = ev.sample(*p).d;
        assert!((d - want).abs() <= 1e-5, "at {p:?}: {d} not {want}");
        let mut scratch = core::tape::PointScratch::default();
        assert!((tape.eval_point(*p, &mut scratch) - want).abs() <= 1e-5);
    }
}
