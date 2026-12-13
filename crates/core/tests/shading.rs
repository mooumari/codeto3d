//! Shading quality of exported meshes: the normals a renderer blends across each
//! triangle must match the true surface's normals. Simplification makes large
//! triangles; this catches the ones that would shade as streaks or dents.
//!
//! Print the numbers for a scene: SHADING_SCENE=path/to/scene.json cargo test
//! --release -p codeto3d-core --test shading -- --nocapture report

use codeto3d_core as core;
use glam::Vec3;
use serde_json::json;

/// (share of surface area shaded more than `limit_deg` off, worst angle in degrees).
fn shading_error(obj: &core::BuiltObject, limit_deg: f32) -> (f32, f32) {
    shading_error_where(obj, limit_deg, |_| true)
}

/// `shading_error` over the samples where the field's normal passes `keep`.
fn shading_error_where(obj: &core::BuiltObject, limit_deg: f32, keep: impl Fn(Vec3) -> bool) -> (f32, f32) {
    let (m, _) = obj.shaded();
    let e = obj.voxel_size * 0.05;
    let mut probe = obj.field.probe();
    let cos_limit = limit_deg.to_radians().cos();
    let (mut bad, mut total, mut worst) = (0.0f32, 0.0f32, 1.0f32);
    let steps = 5;
    let mut pts = Vec::new();
    let mut vals = Vec::new();
    for t in m.indices.chunks_exact(3) {
        let t = [t[0], t[1], t[2]];
        let p = t.map(|i| Vec3::from(m.positions[i as usize]));
        let n = t.map(|i| Vec3::from(m.normals[i as usize]));
        let area = (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
        let mut samples = Vec::new();
        for i in 0..=steps {
            for j in 0..=steps - i {
                let (u, v) = ((i as f32 + 0.3) / (steps as f32 + 1.0), (j as f32 + 0.3) / (steps as f32 + 1.0));
                if u + v > 1.0 {
                    continue;
                }
                samples.push([1.0 - u - v, u, v]);
            }
        }
        // Per sample: the field's normal there, and at two points half a voxel
        // away along the triangle (to skip samples on a sharp edge, where the
        // surface has no single normal).
        let (u_dir, v_dir) = {
            let u = (p[1] - p[0]).normalize_or_zero();
            let fnm = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
            (u, fnm.cross(u))
        };
        let half = obj.voxel_size * 0.5;
        pts.clear();
        for w in &samples {
            let q = p[0] * w[0] + p[1] * w[1] + p[2] * w[2];
            for c in [q, q + u_dir * half, q + v_dir * half, q - u_dir * half, q - v_dir * half] {
                for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                    pts.push(c + axis * e);
                    pts.push(c - axis * e);
                }
            }
        }
        vals.resize(pts.len(), 0.0);
        probe.eval_many(&pts, &mut vals);
        let grad = |g: &[f32]| Vec3::new(g[0] - g[1], g[2] - g[3], g[4] - g[5]).normalize_or_zero();
        for (k, w) in samples.iter().enumerate() {
            let base = k * 30;
            let fnrm = grad(&vals[base..base + 6]);
            let near_edge = (1..5).any(|j| grad(&vals[base + j * 6..base + j * 6 + 6]).dot(fnrm) < 0.94);
            if near_edge {
                continue;
            }
            let blend = (n[0] * w[0] + n[1] * w[1] + n[2] * w[2]).normalize_or_zero();
            if fnrm == Vec3::ZERO || blend == Vec3::ZERO || !keep(fnrm) {
                continue;
            }
            let d = fnrm.dot(blend);
            let a = area / samples.len() as f32;
            total += a;
            // Points right at a sharp edge have no single true normal: skip
            // samples where the field's normal changes within a voxel.
            if d < cos_limit {
                bad += a;
            }
            worst = worst.min(d);
        }
    }
    (bad / total.max(1e-12), worst.clamp(-1.0, 1.0).acos().to_degrees())
}

fn build(scene: serde_json::Value) -> Vec<core::BuiltObject> {
    let s = core::parse_scene(&scene.to_string()).unwrap();
    let mats = core::Materials::from_scene(&s).unwrap();
    core::build_objects(&s, &mats).unwrap()
}

fn report_scene(name: &str, objs: &[core::BuiltObject]) {
    for o in objs {
        let (bad, worst) = shading_error(o, 8.0);
        eprintln!("{name}/{}: {} tris, {:.2}% area off by >8°, worst {worst:.0}°", o.name, o.mesh.triangle_count(), bad * 100.0);
        report_scene(name, &o.children);
    }
}

fn cone_ring() -> serde_json::Value {
    json!({ "version": 2, "objects": [{ "name": "a", "shape": { "op": "union", "smooth": 0.02, "children": [
        { "op": "transform", "translate": [0, 0.8, 0], "child": { "op": "cone", "bottomRadius": 0.6, "topRadius": 0.45, "height": 1.6 } },
        { "op": "transform", "translate": [0, 1.0, 0], "child": { "op": "torus", "majorRadius": 0.55, "minorRadius": 0.08 } }
    ]}}]})
}

#[test]
fn report() {
    if let Ok(path) = std::env::var("SHADING_SCENE") {
        let s = core::parse_scene(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let mats = core::Materials::from_scene(&s).unwrap();
        report_scene(&path, &core::build_objects(&s, &mats).unwrap());
        return;
    }
    report_scene("cone_ring", &build(cone_ring()));
    for name in ["creature", "mug", "gallery", "distort", "rigged"] {
        let json = std::fs::read_to_string(format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let s = core::parse_scene(&json).unwrap();
        let mats = core::Materials::from_scene(&s).unwrap();
        report_scene(name, &core::build_objects(&s, &mats).unwrap());
    }
}

/// Limits a little above today's numbers, so shading cannot quietly get worse.
#[test]
fn shading_stays_close_to_the_true_surface() {
    let limits: &[(&str, &str, f32)] = &[
        ("creature", "body", 4.0),
        ("mug", "mug", 9.0),
        ("mug", "coffee", 4.0),
        ("gallery", "cylinder", 9.5),
        // 2.4% (worst 14°) with 56 triangles, since the simplifier predicts sharp
        // corners as the export lights them; it was 0.2% with 132.
        ("gallery", "cone", 3.0),
        ("gallery", "intersect", 10.0),
        ("gallery", "twist", 2.0),
        ("gallery", "bend", 2.0),
        // Swings between 3.5% and 9.5% with where the grid falls (voxel 0.043 to 0.045).
        // 10.07% since the simplifier retries edges refused for the shading (a
        // coarser mesh, the same swing): its limit is a little higher.
        ("gallery", "mirror", 10.5),
    ];
    let mut failures = Vec::new();
    for name in ["creature", "mug", "gallery"] {
        let json = std::fs::read_to_string(format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let s = core::parse_scene(&json).unwrap();
        let mats = core::Materials::from_scene(&s).unwrap();
        let objs = core::build_objects(&s, &mats).unwrap();
        let mut all = Vec::new();
        let mut stack: Vec<&core::BuiltObject> = objs.iter().collect();
        while let Some(o) = stack.pop() {
            all.push(o);
            stack.extend(o.children.iter());
        }
        for &(scene, obj, limit) in limits.iter().filter(|l| l.0 == name) {
            let o = all.iter().find(|o| o.name == obj).unwrap_or_else(|| panic!("{scene}/{obj} not found"));
            let (bad, _) = shading_error(o, 8.0);
            if bad * 100.0 > limit {
                failures.push(format!("{scene}/{obj}: {:.2}% of the area shades more than 8° off (limit {limit}%)", bad * 100.0));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn rounded_cylinder_side_has_no_streaks() {
    // Long triangles fanning down the side from a small rounded rim used to
    // shade as streaks.
    let objs = build(json!({ "version": 2, "objects": [{ "name": "c", "shape":
        { "op": "cylinder", "radius": 0.5, "height": 1.2, "round": 0.05 } }]}));
    // The simplifier allows up to about 10° at the default tolerance.
    let (bad, _) = shading_error(&objs[0], 12.0);
    assert!(bad < 0.02, "{:.2}% of the area shades more than 12° off", bad * 100.0);
}

#[test]
fn flat_face_next_to_a_small_round_edge_has_no_smears() {
    // A thin disc with a small rounded rim (a clock dial): long flat triangles
    // reaching in from the rim took the rim's leaning normal and shaded as
    // smears across the flat face.
    let objs = build(json!({ "version": 2, "settings": { "voxelSize": 0.0012 }, "objects": [{ "name": "d", "shape":
        { "op": "cylinder", "radius": 0.1, "height": 0.008, "round": 0.002 } }]}));
    let (bad, _) = shading_error(&objs[0], 5.0);
    // About 13% before; 5% now.
    assert!(bad < 0.07, "{:.2}% of the area shades more than 5° off", bad * 100.0);
}

#[test]
fn flat_faces_shade_even() {
    // A plate with small rounded edges (a robot's chest plate): big triangles on
    // the flat face reached corners on the rounded edge, and their leaning normals
    // shaded the flat face with soft blotches. On a flat area the shading limit is
    // tighter than on curves, where small errors do not show.
    let objs = build(json!({ "version": 2, "settings": { "voxelSize": 0.0016 }, "objects": [{ "name": "p", "shape":
        { "op": "box", "size": [0.09, 0.07, 0.012], "round": 0.004 } }]}));
    // Only the flat front and back.
    let (bad, _) = shading_error_where(&objs[0], 3.0, |n| n.z.abs() > 0.9998);
    eprintln!("plate: {:.2}% of the flat faces over 3°, {} triangles", bad * 100.0, objs[0].mesh.triangle_count());
    // About 20% before; 7% now.
    assert!(bad < 0.10, "{:.2}% of the flat faces shade more than 3° off", bad * 100.0);
}

#[test]
fn a_part_inside_a_hollow_wall_never_shows_through() {
    // A hollow red box, and a green lining inside its wall made like a hull's
    // ribs (the inside minus the wall, within a thicker wall): the lining's
    // field reads small at the box's outside, but the preview must still
    // show red there.
    let b = || serde_json::json!({"op": "box", "size": [1, 1, 1], "round": 0.1});
    let wall = |t: f32| serde_json::json!({"op": "shell", "thickness": t, "child": b()});
    let lining = serde_json::json!({"op": "intersect", "children": [
        {"op": "subtract", "base": b(), "cuts": [wall(0.04)]}, wall(0.07)]});
    let scene = core::parse_scene(&serde_json::json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [
        {"name": "box", "shape": {"op": "color", "color": "#ff0000", "child": wall(0.04)}},
        {"name": "lining", "shape": {"op": "color", "color": "#00ff00", "child": lining}},
    ]}).to_string()).unwrap();
    let opts = core::RenderOptions { size: 128, views: vec![core::View::Iso], labels: false, ..Default::default() };
    let png = core::render_png(&scene, &opts).unwrap();
    let mut d = png::Decoder::new(&png[..]).read_info().unwrap();
    let mut buf = vec![0; d.output_buffer_size()];
    d.next_frame(&mut buf).unwrap();
    let green = buf.chunks(3).filter(|c| c[1] > 100 && c[1] as i32 > c[0] as i32 + 40).count();
    assert_eq!(green, 0, "{green} green pixels");
}

#[test]
fn a_wall_of_no_thickness_hides_nothing() {
    // A box with a square hole punched through front to back by a box just
    // as deep: the hole's front and back faces lie exactly on the box's. The
    // field touches zero across the hole there without going below (a wall
    // of no thickness, which the mesh has no triangles for). The preview
    // must look through it at the red ball inside, as the export does.
    let scene = core::parse_scene(&serde_json::json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [
        {"name": "frame", "shape": {"op": "subtract", "base": {"op": "box", "size": [1, 1, 0.4]}, "cuts": [{"op": "box", "size": [0.6, 0.6, 0.4]}]}},
        {"name": "ball", "shape": {"op": "color", "color": "#ff0000", "child": {"op": "sphere", "radius": 0.1}}},
    ]}).to_string()).unwrap();
    let opts = core::RenderOptions { size: 128, views: vec![core::View::Front], labels: false, ..Default::default() };
    let png = core::render_png(&scene, &opts).unwrap();
    let mut d = png::Decoder::new(&png[..]).read_info().unwrap();
    let mut buf = vec![0; d.output_buffer_size()];
    d.next_frame(&mut buf).unwrap();
    let red = buf.chunks(3).filter(|c| c[0] > 120 && (c[0] as i32) > c[1] as i32 + 60).count();
    assert!(red > 100, "only {red} red pixels");
}

