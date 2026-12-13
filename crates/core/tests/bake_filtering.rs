//! Baked pictures hold what a pixel's whole square shows: thin pattern lines
//! and sharp edges finer than a pixel do not break into dots or blotches.

use codeto3d_core as core;
use core::pattern::{Kind, Pattern};
use glam::Vec3;

/// Walnut with rings 12 mm apart seen through 0.6 mm pixels (the orrery's
/// base): the sharp edge at the end of each ring's late wood is about one
/// pixel wide, and its bump makes a bright line along the grain. The
/// picture's pixels run at a slant to that line, so one spot per pixel caught
/// the line's middle in one column and fell beside it in the next: a dotted
/// chain. Each pixel now holds about the average of its square, so every
/// column holds about the same amount of the line.
#[test]
fn thin_wood_lines_bake_as_their_pixel_average() {
    let p = Pattern::new(Kind::Wood, Some(Vec3::new(0.03, 0.012, 0.005)), None, 0.012, Vec3::X, 1.0, 7);
    let foot = 0.0006;
    // A pixel grid turned 3 degrees from the grain.
    let (c, s) = (3.0f32.to_radians().cos(), 3.0f32.to_radians().sin());
    let (along, across) = (Vec3::new(c, s, 0.0), Vec3::new(-s, c, 0.0));
    let peaks: Vec<f32> = (0..120)
        .map(|i| {
            // One column across a single ring edge: how much it leans in all.
            (0..40)
                .map(|j| {
                    let at = Vec3::new(0.0, 0.03, 0.0) + along * (i as f32 * foot) + across * (j as f32 * foot);
                    let l = p.look(at, Vec3::Z, Vec3::new(0.35, 0.2, 0.1), 0.45, foot);
                    l.normal.truncate().length()
                })
                .sum::<f32>()
        })
        .collect();
    let mean = peaks.iter().sum::<f32>() / peaks.len() as f32;
    // How much that changes from one column to the next, against its size.
    let wobble = peaks.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / (peaks.len() - 1) as f32 / mean;
    assert!(wobble < 0.009, "the line's lean in a column changes by {:.0}% from column to column", wobble * 100.0);
}

/// Where the pattern is coarse for the pixel, one spot still stands for it
/// (no extra work), and the result does not change.
#[test]
fn coarse_patterns_keep_one_spot_per_pixel() {
    let p = Pattern::new(Kind::Wood, None, None, 0.05, Vec3::X, 1.0, 3);
    let a = p.look(Vec3::new(0.1, 0.2, 0.0), Vec3::Z, Vec3::ONE * 0.4, 0.5, 0.0001);
    let b = p.look(Vec3::new(0.1, 0.2, 0.0), Vec3::Z, Vec3::ONE * 0.4, 0.5, 0.0);
    assert!((a.color - b.color).length() < 1e-4 && a.normal.angle_between(b.normal) < 1e-3);
}

/// The orrery drum's foot: a turned ring with steps about 1 mm apart, on a
/// 1.2 mm grid, with 1.6 mm pixels. Its mesh puts the sharp edges up to a
/// millimeter off. A pixel by such an edge took the normal of whichever side
/// its one spot landed on, so the true edge was painted over the mesh's in
/// dark blotches on the shiny brass. Pixels with an edge inside them now
/// follow the mesh.
#[test]
fn sharp_steps_finer_than_a_pixel_do_not_blotch() {
    let doc = serde_json::json!({"version": 2,
        "materials": {"brass": {"color": "#b5892e", "metallic": 1, "roughness": 0.3,
            "layers": [{"name": "tarnish", "color": "#4a3a1c", "opacity": 0.7, "blend": "multiply",
                "mask": {"kind": "crevices", "width": 0.006, "amount": 0.7}}]}},
        "objects": [{"name": "foot", "material": "brass", "voxelSize": 0.0012, "textureSize": 1024,
            "shape": {"op": "revolve", "points": [[0.171, 0.12], [0.186, 0.12], [0.186, 0.124], [0.181, 0.127], [0.18, 0.132], [0.171, 0.132]]}}]});
    let scene = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&scene).unwrap();
    let o = core::build_objects(&scene, &mats).unwrap().remove(0);
    let (shaded, _) = o.shaded();
    let u = core::uv::unwrap(&shaded, 1024).unwrap();
    let baked = core::bake::bake(&u, &o.field, &mats, 1024, glam::Mat4::IDENTITY, None, None, 0.0);
    // The normal picture's pixels that lean far (over 35 degrees) from the
    // mesh's own direction.
    let lean = baked.normal.chunks_exact(3).filter(|n| (n[2] as f32 / 255.0) * 2.0 - 1.0 < 0.82).count();
    assert!(lean < 1500, "{lean} pixels lean far from the mesh");
}
