//! Pipeline benchmarks on the fixture scenes.
//!
//!     cargo bench -p codeto3d-core --bench pipeline                     # print timings
//!     cargo bench -p codeto3d-core --bench pipeline -- --save main      # also save them as "main"
//!     cargo bench -p codeto3d-core --bench pipeline -- --compare main   # compare against a saved run
//!     cargo bench -p codeto3d-core --bench pipeline -- mug              # only scenes matching "mug"
//!
//! Saved runs live in target/bench/ (timings are only comparable on one machine).
//! Each number is the median of several runs.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use codeto3d_core as core;
use core::{RenderOptions, Source, View};

const FIXTURES: &[&str] = &["creature", "mug", "gallery", "distort", "many"];

fn median(mut f: impl FnMut(), budget: Duration) -> f64 {
    f(); // warm up
    let mut times = Vec::new();
    let start = Instant::now();
    while times.len() < 3 || (start.elapsed() < budget && times.len() < 25) {
        let t = Instant::now();
        f();
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

fn with_tolerance(scene: &core::Scene, t: f32) -> core::Scene {
    let mut s = scene.clone();
    s.settings.tolerance = Some(t);
    s
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).filter(|a| a != "--bench").collect();
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let save = flag("--save");
    let compare = flag("--compare");
    let filter: Vec<&String> =
        args.iter().enumerate().filter(|(i, a)| !a.starts_with("--") && (*i == 0 || !args[i - 1].starts_with("--"))).map(|(_, a)| a).collect();

    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/bench");
    let baseline: BTreeMap<String, f64> = compare
        .as_ref()
        .and_then(|n| std::fs::read_to_string(dir.join(format!("{n}.json"))).ok())
        .map(|s| serde_json::from_str(&s).unwrap())
        .unwrap_or_default();
    if compare.is_some() && baseline.is_empty() {
        eprintln!("no saved run named {:?} in {}", compare.unwrap(), dir.display());
        std::process::exit(1);
    }

    let budget = Duration::from_secs(2);
    let mut results: BTreeMap<String, f64> = BTreeMap::new();
    println!("{:<34} {:>10} {:>10}", "benchmark", "ms", if baseline.is_empty() { "" } else { "change" });
    for name in FIXTURES {
        if !filter.is_empty() && !filter.iter().any(|f| name.contains(f.as_str())) {
            continue;
        }
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/{name}.json"));
        let json = std::fs::read_to_string(path).unwrap();
        let scene = core::parse_scene(&json).unwrap();
        let mats = core::Materials::from_scene(&scene).unwrap();
        let grid_only = with_tolerance(&scene, 0.0);
        let report: serde_json::Value = serde_json::from_str(&core::inspect_json(&scene).unwrap()).unwrap();
        let tris: u64 = report["objects"].as_array().unwrap().iter().map(|o| o["triangles"].as_u64().unwrap()).sum();

        let render = |source| RenderOptions { size: 256, views: vec![View::Iso], source, ..Default::default() };
        let cases: Vec<(&str, Box<dyn FnMut()>)> = vec![
            ("parse", Box::new(|| drop(core::parse_scene(&json).unwrap()))),
            ("mesh (no simplify)", Box::new(|| drop(core::build_objects(&grid_only, &mats).unwrap()))),
            ("mesh + simplify", Box::new(|| drop(core::build_objects(&scene, &mats).unwrap()))),
            ("glb", Box::new(|| drop(core::build_glb(&scene).unwrap()))),
            ("render field 256", Box::new(|| drop(core::render_png(&scene, &render(Source::Field)).unwrap()))),
            ("render mesh 256", Box::new(|| drop(core::render_png(&scene, &render(Source::Mesh)).unwrap()))),
        ];
        println!("{name} ({tris} triangles)");
        for (label, mut f) in cases {
            let key = format!("{name}/{label}");
            let ms = median(&mut *f, budget);
            let change = baseline.get(&key).map(|b| format!("{:+.1}%", (ms / b - 1.0) * 100.0)).unwrap_or_default();
            println!("  {label:<32} {ms:>10.2} {change:>10}");
            results.insert(key, ms);
        }
    }
    if let Some(n) = save {
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{n}.json"));
        std::fs::write(&file, serde_json::to_string_pretty(&results).unwrap()).unwrap();
        println!("saved {}", file.display());
    }
}
