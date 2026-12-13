//! Fuzz tests.
//!
//! 1. Random shape trees must mesh into clean surfaces (closed, manifold, no
//!    degenerate or back-to-back triangles), and simplification must not move the
//!    surface further than its tolerance.
//! 2. Randomly corrupted scene files must be rejected with an error, never crash.
//! 3. Random skeletons on random shapes must give valid skin weights, poses and
//!    exports.
//!
//! Deterministic seeds, so failures reproduce. Raise FUZZ_CASES for a longer run:
//!     FUZZ_CASES=2000 cargo test --release -p codeto3d-core --test fuzz

mod common;

use std::panic::{catch_unwind, AssertUnwindSafe};

use codeto3d_core as core;
use common::{random_node, Rng};
use glam::Vec3;
use serde_json::{json, Value};

fn cases(default: usize) -> usize {
    std::env::var("FUZZ_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn edge_stats(indices: &[u32]) -> (usize, usize) {
    let mut edges = std::collections::HashMap::new();
    for t in indices.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_insert(0u32) += 1;
        }
    }
    (edges.values().filter(|&&c| c == 1).count(), edges.values().filter(|&&c| c > 2).count())
}

/// Largest |field| at the vertices and triangle centers of a mesh.
fn surface_error(mesh: &core::Mesh, sdf: &core::sdf::Sdf) -> f32 {
    let p = |i: u32| Vec3::from(mesh.positions[i as usize]);
    let mut worst = 0.0f32;
    for t in mesh.indices.chunks_exact(3) {
        let c = (p(t[0]) + p(t[1]) + p(t[2])) / 3.0;
        worst = worst.max(sdf.sample(c).d.abs());
    }
    for &v in &mesh.positions {
        worst = worst.max(sdf.sample(Vec3::from(v)).d.abs());
    }
    worst
}

fn build(node: &Value, tolerance: Option<f32>) -> core::BuiltObject {
    let mut settings = json!({ "resolution": 48 });
    if let Some(t) = tolerance {
        settings["tolerance"] = json!(t);
    }
    let scene = core::parse_scene(&json!({ "settings": settings, "objects": [{ "name": "x", "shape": node }] }).to_string())
        .unwrap();
    let mats = core::Materials::from_scene(&scene).unwrap();
    core::build_objects(&scene, &mats).unwrap().remove(0)
}

#[test]
fn random_shapes_mesh_cleanly() {
    let n = cases(120);
    let mut r = Rng(0xf022_5eed_0000_0001);
    for i in 0..n {
        let node = random_node(&mut r, 3);
        let value = serde_json::to_value(&node).unwrap();
        let sdf = core::sdf::compile_standalone(&node, Vec3::splat(0.5)).unwrap();
        let ctx = || format!("case {i}: {}", value);

        let full = build(&value, Some(0.0));
        let simple = build(&value, None);
        let tol = simple.voxel_size * core::DEFAULT_TOLERANCE;

        for (label, o) in [("grid", &full), ("simplified", &simple)] {
            let m = &o.mesh;
            assert!(
                m.positions.iter().chain(&m.normals).flatten().all(|v| v.is_finite()),
                "{label} mesh has NaN/inf, {}",
                ctx()
            );
            assert!(m.indices.iter().all(|&i| (i as usize) < m.positions.len()), "{label} index out of range, {}", ctx());
            let (open, nm) = edge_stats(&m.indices);
            assert_eq!(open, 0, "{label} mesh has {open} open edges, {}", ctx());
            assert_eq!(nm, 0, "{label} mesh has {nm} non-manifold edges, {}", ctx());
            let mut sets: Vec<[u32; 3]> = m
                .indices
                .chunks_exact(3)
                .map(|t| {
                    let mut s = [t[0], t[1], t[2]];
                    s.sort_unstable();
                    s
                })
                .collect();
            assert!(sets.iter().all(|s| s[0] != s[1] && s[1] != s[2]), "{label} mesh has degenerate triangles, {}", ctx());
            sets.sort_unstable();
            assert!(sets.windows(2).all(|w| w[0] != w[1]), "{label} mesh has back-to-back triangles, {}", ctx());
        }
        assert!(simple.mesh.triangle_count() <= full.mesh.triangle_count(), "simplification added triangles, {}", ctx());

        // Simplification may move the surface by at most the tolerance beyond what the
        // grid mesh already is off by. (Small slack: the check samples points, and
        // the field is evaluated in f32.)
        let (e_full, e_simple) = (surface_error(&full.mesh, &sdf), surface_error(&simple.mesh, &sdf));
        let slack = 0.05 * simple.voxel_size;
        assert!(
            e_simple <= e_full + tol + slack,
            "simplified surface off by {e_simple} (grid {e_full}, tolerance {tol}), {}",
            ctx()
        );
    }
}

/// One random edit somewhere in a JSON document.
fn mutate(v: &mut Value, r: &mut Rng) {
    // Pick a random node by walking down.
    let mut cur = v;
    loop {
        let go_deeper = r.chance(0.75);
        let next_key: Option<Value> = match cur {
            Value::Object(m) if go_deeper && !m.is_empty() => {
                let k = m.keys().nth(r.pick(m.len())).unwrap().clone();
                Some(Value::String(k))
            }
            Value::Array(a) if go_deeper && !a.is_empty() => Some(json!(r.pick(a.len()))),
            _ => None,
        };
        match next_key {
            Some(Value::String(k)) => cur = cur.get_mut(&k).unwrap(),
            Some(i) => cur = cur.get_mut(i.as_u64().unwrap() as usize).unwrap(),
            None => break,
        }
    }
    let weird_numbers = [0.0, -1.0, 1e9, -1e9, 1e-9, 3.5, 1e30, -0.0];
    let replacement = match r.pick(9) {
        0 => json!(weird_numbers[r.pick(weird_numbers.len())]),
        1 => json!("nope"),
        2 => Value::Null,
        3 => json!([]),
        4 => json!({}),
        5 => json!([1, 2]),
        6 => json!(["x", "y", "z"]),
        7 => {
            let op = ["sphere", "box", "union", "ref", "material", "repeat"][r.pick(6)];
            json!({ "op": op })
        }
        _ => {
            // Remove a key or element instead, when possible.
            match cur {
                Value::Object(m) if !m.is_empty() => {
                    let k = m.keys().nth(r.pick(m.len())).unwrap().clone();
                    m.remove(&k);
                    return;
                }
                Value::Array(a) if !a.is_empty() => {
                    a.remove(r.pick(a.len()));
                    return;
                }
                _ => json!(true),
            }
        }
    };
    if let Value::Number(n) = cur {
        // Numbers mostly become other numbers, to get past type checks.
        if r.chance(0.7) {
            let f = n.as_f64().unwrap_or(0.0);
            *cur = json!(match r.pick(4) {
                0 => -f,
                1 => f * 1000.0,
                2 => 0.0,
                _ => weird_numbers[r.pick(weird_numbers.len())],
            });
            return;
        }
    }
    *cur = replacement;
}

#[test]
fn corrupted_scenes_are_rejected_not_crashed() {
    let fixtures: Vec<Value> = ["creature", "mug", "gallery", "distort", "rigged"]
        .iter()
        .map(|n| {
            let path = format!("{}/tests/fixtures/{n}.json", env!("CARGO_MANIFEST_DIR"));
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
        })
        .collect();
    let n = cases(300);
    let mut r = Rng(0xbad_f00d_0000_0002);
    let (mut ok, mut rejected) = (0, 0);
    for i in 0..n {
        let mut doc = fixtures[r.pick(fixtures.len())].clone();
        for _ in 0..1 + r.pick(3) {
            mutate(&mut doc, &mut r);
        }
        // Keep the meshing small: this test is about robustness, not detail.
        if let Some(obj) = doc.as_object_mut() {
            obj.insert("settings".into(), json!({ "resolution": 24 }));
        }
        let text = doc.to_string();
        let started = std::time::Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| {
            core::parse_scene(&text).and_then(|s| {
                core::build_glb(&s)?;
                core::inspect_json(&s)
            })
        }));
        match result {
            Ok(Ok(_)) => ok += 1,
            Ok(Err(e)) => {
                assert!(!e.0.trim().is_empty(), "case {i}: empty error message");
                rejected += 1;
            }
            Err(_) => panic!("case {i} crashed. Scene:\n{text}"),
        }
        let secs = started.elapsed().as_secs_f32();
        assert!(secs < 20.0, "case {i} took {secs:.1}s. Scene:\n{text}");
    }
    eprintln!("corrupted scenes: {ok} built, {rejected} rejected");
    assert!(rejected > n / 10, "mutations should usually break something ({rejected} of {n} rejected)");
}


fn random_skeleton(r: &mut Rng, parts: &[String]) -> Value {
    let n = 1 + r.pick(7);
    let mut bones = Vec::new();
    for i in 0..n {
        let mut b = json!({ "name": format!("b{i}"), "head": r.v3(-1.0, 1.0), "tail": r.v3(-1.0, 1.0) });
        if i > 0 && r.chance(0.8) {
            b["parent"] = json!(format!("b{}", r.pick(i)));
        }
        if !parts.is_empty() && r.chance(0.7) {
            let k = 1 + r.pick(parts.len().min(3));
            b["parts"] = json!((0..k).map(|_| parts[r.pick(parts.len())].clone()).collect::<Vec<_>>());
        }
        if r.chance(0.3) {
            b["orient"] = json!("bone");
            if r.chance(0.5) {
                b["roll"] = json!(r.range(-180.0, 180.0));
            }
        }
        if r.chance(0.3) {
            b["blend"] = json!(r.range(0.005, 0.5));
        }
        if r.chance(0.3) {
            b["strength"] = json!(r.range(0.1, 5.0));
        }
        bones.push(b);
    }
    let mut pose = serde_json::Map::new();
    for i in 0..n {
        if r.chance(0.6) {
            pose.insert(format!("b{i}"), json!({ "rotate": r.v3(-180.0, 180.0), "translate": r.v3(-0.2, 0.2) }));
        }
    }
    let mut sk = json!({ "bones": bones, "poses": { "p": pose } });
    if r.chance(0.5) {
        sk["blend"] = json!(r.range(0.01, 0.3));
    }
    if r.chance(0.4) {
        sk["smooth"] = json!(r.pick(8));
    }
    if r.chance(0.3) {
        sk["orient"] = json!("bone");
    }
    sk
}

#[test]
fn random_skeletons_give_valid_weights() {
    let n = cases(60);
    let mut r = Rng(0x5ce1_e7a1_0000_0003);
    let mut checked = 0;
    for i in 0..n {
        let node = serde_json::to_value(random_node(&mut r, 3)).unwrap();
        let plain = build(&node, None);
        if plain.mesh.is_empty() {
            continue;
        }
        let parts: Vec<String> = plain.parts.iter().map(|(n, _)| n.clone()).collect();
        let sk = random_skeleton(&mut r, &parts);
        // A child that follows the skin: the same shape, slightly bigger.
        let cloth = json!({ "name": "cloth", "followSkin": true, "transform": { "scale": [1.05, 1.05, 1.05] }, "shape": node });
        let doc = json!({ "settings": { "resolution": 40 }, "objects": [{ "name": "x", "shape": node, "skeleton": sk, "children": [cloth] }] });
        let text = doc.to_string();
        let result = catch_unwind(AssertUnwindSafe(|| -> Result<(), String> {
            let scene = core::parse_scene(&text).map_err(|e| e.0)?;
            let mats = core::Materials::from_scene(&scene).map_err(|e| e.0)?;
            let built = core::build_objects(&scene, &mats).map_err(|e| e.0)?;
            let rig = built[0].rig.as_ref().expect("rig");
            let nb = rig.bones.len();
            let check = |joints: &[[u16; 4]], weights: &[[f32; 4]], what: &str| {
                for (j, w) in joints.iter().zip(weights) {
                    let sum: f32 = w.iter().sum();
                    assert!((sum - 1.0).abs() < 1e-5, "case {i}: {what} weights sum to {sum}
{text}");
                    assert!(w.iter().all(|x| x.is_finite() && *x >= 0.0), "case {i}: bad {what} weight {w:?}
{text}");
                    assert!(j.iter().all(|&b| (b as usize) < nb), "case {i}: {what} joint out of range
{text}");
                }
            };
            check(&rig.joints, &rig.weights, "body");
            assert_eq!(rig.weights.len(), built[0].mesh.positions.len());
            let cloth = &built[0].children[0];
            if let Some(f) = &cloth.follow {
                check(&f.joints, &f.weights, "cloth");
                assert_eq!(f.weights.len(), cloth.mesh.positions.len());
            }
            for m in rig.skin_matrices(Some("p")) {
                assert!(m.is_finite(), "case {i}: skin matrix not finite
{text}");
            }
            core::build_glb(&scene).map_err(|e| e.0)?;
            core::build_glb_posed(&scene, Some("p")).map_err(|e| e.0)?;
            core::inspect_json(&scene).map_err(|e| e.0)?;
            Ok(())
        }));
        match result {
            Ok(Ok(())) => checked += 1,
            // Some random skeletons are invalid (a zero-length orient "bone" bone): a clear error is fine.
            Ok(Err(e)) => assert!(e.contains("skeleton"), "case {i}: unexpected error {e}
{text}"),
            Err(_) => panic!("case {i} crashed. Scene:
{text}"),
        }
    }
    eprintln!("random skeletons: {checked} checked");
    assert!(checked > n / 2, "too few random skeletons were valid ({checked} of {n})");
}
