//! Golden tests: the example scenes must keep building the same meshes and
//! rendering the same pictures.
//!
//! Each fixture in `tests/fixtures` has a stored report (`tests/golden/<name>.json`)
//! and preview images (`<name>-field.png`, `<name>-mesh.png`; rigged fixtures also
//! `-weights.png` and a posed `-wave.png`). Reports are compared
//! with tolerances (triangle counts may drift a little, holes may not appear);
//! images are compared pixel by pixel, allowing small differences.
//!
//! After an intended change, regenerate with:
//!     UPDATE_GOLDEN=1 cargo test --release -p codeto3d-core --test golden
//! and look at the new images before committing them. On a failure, the actual
//! outputs are written to `target/golden-actual/` for comparison.

use std::path::PathBuf;

use codeto3d_core as core;
use core::{RenderOptions, Source, View};
use serde_json::{json, Value};

const FIXTURES: &[&str] = &["creature", "mug", "gallery", "distort", "many", "rigged"];

fn dir(sub: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join(sub)
}

fn actual_dir() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/golden-actual");
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn updating() -> bool {
    std::env::var_os("UPDATE_GOLDEN").is_some()
}

fn scene(name: &str) -> core::Scene {
    let json = std::fs::read_to_string(dir("fixtures").join(format!("{name}.json"))).unwrap();
    core::parse_scene(&json).unwrap()
}

/// The parts of the inspect report that should stay stable.
fn summary(scene: &core::Scene) -> Value {
    let r: Value = serde_json::from_str(&core::inspect_json(scene).unwrap()).unwrap();
    let objects: Vec<Value> = r["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            json!({
                "path": o["path"].clone(),
                "voxelSize": o["voxelSize"].clone(),
                "triangles": o["triangles"].clone(),
                "pieces": o["pieces"].clone(),
                "openEdges": o["openEdges"].clone(),
                "nonManifoldEdges": o["nonManifoldEdges"].clone(),
                "volume": o["volume"].clone(),
                "size": o["worldBounds"]["size"].clone(),
                "center": o["worldBounds"]["center"].clone(),
            })
        })
        .collect();
    json!({ "objects": objects })
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// Differences that matter, as readable messages.
fn compare_summary(want: &Value, got: &Value) -> Vec<String> {
    let mut errs = Vec::new();
    let (w, g) = (want["objects"].as_array().unwrap(), got["objects"].as_array().unwrap());
    if w.len() != g.len() {
        return vec![format!("{} objects, expected {}", g.len(), w.len())];
    }
    for (w, g) in w.iter().zip(g) {
        let p = w["path"].as_str().unwrap_or("?");
        let voxel = num(&w["voxelSize"]);
        let (wt, gt) = (num(&w["triangles"]), num(&g["triangles"]));
        // Simplification may shift a little; a big change is a regression (or needs a look).
        if (gt - wt).abs() > 0.15 * wt + 8.0 {
            errs.push(format!("{p}: {gt} triangles, expected about {wt}"));
        }
        if g["pieces"] != w["pieces"] {
            errs.push(format!("{p}: {} pieces, expected {}", g["pieces"], w["pieces"]));
        }
        if num(&g["openEdges"]) > num(&w["openEdges"]) {
            errs.push(format!("{p}: {} open edges, expected at most {}", g["openEdges"], w["openEdges"]));
        }
        if num(&g["nonManifoldEdges"]) > num(&w["nonManifoldEdges"]) {
            errs.push(format!(
                "{p}: {} non-manifold edges, expected at most {}",
                g["nonManifoldEdges"], w["nonManifoldEdges"]
            ));
        }
        let (wv, gv) = (num(&w["volume"]), num(&g["volume"]));
        if (gv - wv).abs() > 0.02 * wv.abs() + 1e-9 {
            errs.push(format!("{p}: volume {gv}, expected {wv}"));
        }
        for key in ["size", "center"] {
            for k in 0..3 {
                let (a, b) = (num(&w[key][k]), num(&g[key][k]));
                if (a - b).abs() > voxel {
                    errs.push(format!("{p}: {key}[{k}] {b}, expected {a}"));
                }
            }
        }
    }
    errs
}

fn decode(png_bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let dec = png::Decoder::new(png_bytes);
    let mut reader = dec.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).unwrap();
    let ch = info.color_type.samples();
    let mut rgb = Vec::with_capacity((info.width * info.height * 3) as usize);
    for px in buf[..info.buffer_size()].chunks_exact(ch) {
        rgb.extend_from_slice(&px[..3]);
    }
    (info.width, info.height, rgb)
}

/// Fraction of pixels that differ noticeably.
fn image_difference(a: &[u8], b: &[u8]) -> Option<f64> {
    let (wa, ha, pa) = decode(a);
    let (wb, hb, pb) = decode(b);
    if (wa, ha) != (wb, hb) {
        return None;
    }
    let bad = pa.chunks_exact(3).zip(pb.chunks_exact(3)).filter(|(x, y)| (0..3).any(|i| x[i].abs_diff(y[i]) > 24)).count();
    Some(bad as f64 / (wa * ha) as f64)
}

const MAX_PIXEL_DIFF: f64 = 0.01;

fn check_fixture(name: &str) -> Vec<String> {
    let scene = scene(name);
    let mut errs = Vec::new();

    let got = summary(&scene);
    let path = dir("golden").join(format!("{name}.json"));
    let pretty = serde_json::to_string_pretty(&got).unwrap() + "\n";
    if updating() {
        std::fs::write(&path, &pretty).unwrap();
    } else {
        match std::fs::read_to_string(&path) {
            Ok(s) => {
                let want: Value = serde_json::from_str(&s).unwrap();
                let e = compare_summary(&want, &got);
                if !e.is_empty() {
                    std::fs::write(actual_dir().join(format!("{name}.json")), &pretty).unwrap();
                }
                errs.extend(e);
            }
            Err(_) => errs.push(format!("missing {} (run with UPDATE_GOLDEN=1)", path.display())),
        }
    }

    let mut renders = vec![
        ("field", RenderOptions { source: Source::Field, ..Default::default() }),
        ("mesh", RenderOptions { source: Source::Mesh, ..Default::default() }),
    ];
    // Rigged fixtures also pin skin weights (with bones drawn) and a posed mesh.
    if name == "rigged" {
        renders.push(("weights", RenderOptions { source: Source::Weights, ..Default::default() }));
        let pose = Some("wave".to_string());
        renders.push(("wave", RenderOptions { source: Source::Mesh, pose, bones: true, ..Default::default() }));
    }
    for (label, opts) in renders {
        let opts = RenderOptions { size: 160, views: vec![View::Front, View::Iso], ..opts };
        let png = core::render_png(&scene, &opts).unwrap();
        let file = format!("{name}-{label}.png");
        let path = dir("golden").join(&file);
        if updating() {
            std::fs::write(&path, &png).unwrap();
            continue;
        }
        let Ok(want) = std::fs::read(&path) else {
            errs.push(format!("missing {} (run with UPDATE_GOLDEN=1)", path.display()));
            continue;
        };
        match image_difference(&want, &png) {
            Some(d) if d <= MAX_PIXEL_DIFF => {}
            d => {
                let out = actual_dir().join(&file);
                std::fs::write(&out, &png).unwrap();
                errs.push(match d {
                    Some(d) => format!("{file}: {:.2}% of pixels differ (see {})", d * 100.0, out.display()),
                    None => format!("{file}: image size changed (see {})", out.display()),
                });
            }
        }
    }
    errs
}

#[test]
fn golden_scenes() {
    std::fs::create_dir_all(dir("golden")).unwrap();
    let errs: Vec<String> = FIXTURES.iter().flat_map(|n| check_fixture(n).into_iter().map(move |e| format!("{n}: {e}"))).collect();
    assert!(errs.is_empty(), "golden mismatches:\n  {}", errs.join("\n  "));
}

#[test]
fn image_comparison_detects_changes() {
    let s = scene("mug");
    let opts = RenderOptions { size: 64, views: vec![View::Iso], source: Source::Field, ..Default::default() };
    let a = core::render_png(&s, &opts).unwrap();
    assert_eq!(image_difference(&a, &a), Some(0.0));
    let b = core::render_png(&s, &RenderOptions { views: vec![View::Front], ..opts }).unwrap();
    assert!(image_difference(&a, &b).unwrap() > MAX_PIXEL_DIFF);
}

#[test]
fn builds_are_deterministic() {
    for name in ["creature", "gallery"] {
        let s = scene(name);
        let a = core::build_glb(&s).unwrap();
        let b = core::build_glb(&s).unwrap();
        assert!(a == b, "{name}: two builds of the same scene differ");
    }
}
