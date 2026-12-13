//! The field preview (`render --source field`): what a ray finds must not
//! depend on what else is in the scene.

use codeto3d_core::{self as core, RenderOptions, View};
use serde_json::{json, Value};

/// A floor (tilted a little, so its normal is not along an axis) and a ball
/// floating over it, the floor in a material with `pattern` (or none).
fn floor_scene(pattern: Option<Value>) -> core::Scene {
    let mut cloth = json!({"color": "#b0a890", "roughness": 0.6});
    if let Some(p) = pattern {
        cloth["pattern"] = p;
    }
    let doc = json!({"version": 2,
        "materials": {"cloth": cloth},
        "objects": [
            {"name": "floor", "material": "cloth", "transform": {"rotate": [8, 0, 5]}, "shape": {"op": "box", "size": [1, 0.02, 1]}},
            {"name": "ball", "transform": {"translate": [0.2, 0.2, 0.2]}, "shape": {"op": "sphere", "radius": 0.08}}
        ]});
    core::parse_scene(&doc.to_string()).unwrap()
}

#[test]
fn a_pattern_without_bumps_does_not_bend_the_light() {
    // A pattern's frame was measured around the hit point but the color came
    // from a hair under it: the gap (which changes with where the march
    // stopped, so with how near other objects are) read as a shear, and bent
    // the shading normal into rings around nearby objects. A pattern whose two
    // colors are the same and that has no bumps must look like no pattern.
    let opts = RenderOptions { size: 160, views: vec![View::Top, View::Iso], labels: false, bloom: false, ..RenderOptions::default() };
    let plain = core::compare::decode(&core::render_png(&floor_scene(None), &opts).unwrap()).unwrap();
    for kind in ["fabric", "wood", "stone"] {
        let pattern = json!({"kind": kind, "color2": "#b0a890", "scale": 0.03, "bump": 0});
        let pat = core::compare::decode(&core::render_png(&floor_scene(Some(pattern)), &opts).unwrap()).unwrap();
        let differ = plain.rgb.iter().zip(&pat.rgb).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| (x - y).abs() > 0.02)).count();
        assert!(differ * 500 < plain.rgb.len(), "{kind}: {differ} of {} pixels changed", plain.rgb.len());
    }
}

/// Which pixels show something (each row against its corner pixel, the background).
fn drawn(png: &[u8]) -> Vec<bool> {
    let p = core::compare::decode(png).unwrap();
    (0..p.w * p.h).map(|i| p.rgb[i].iter().zip(&p.rgb[i - i % p.w]).any(|(a, b)| (a - b).abs() > 0.06)).collect()
}

#[test]
fn a_strongly_displaced_shape_leaves_no_holes_around_it() {
    // One object whose field changes 40 times faster than distance (very fine,
    // deep bumps) made every ray step 40 times shorter, and rays near it ran
    // out of steps: white holes through it and the floor under it.
    let scene = |amp: f32| {
        let doc = json!({"version": 2, "objects": [
            {"name": "floor", "shape": {"op": "color", "color": "#604020", "child": {"op": "box", "size": [4, 0.02, 4]}}},
            {"name": "rock", "transform": {"translate": [0, 0.15, 0]}, "shape": {"op": "color", "color": "#505050", "child":
                {"op": "displace", "amplitude": amp, "frequency": 4000, "child": {"op": "sphere", "radius": 0.15}}}}
        ]});
        core::parse_scene(&doc.to_string()).unwrap()
    };
    let opts = RenderOptions { size: 128, views: vec![View::Top, View::Iso, View::Angle { yaw: 30.0, pitch: 8.0, fov: 35.0 }], labels: false, bloom: false, ..RenderOptions::default() };
    let smooth = drawn(&core::render_png(&scene(0.000001), &opts).unwrap());
    let bumpy = drawn(&core::render_png(&scene(0.004), &opts).unwrap());
    // Only the rock's own outline may change (its bumps), not the floor around it.
    let lost = smooth.iter().zip(&bumpy).filter(|(a, b)| **a && !**b).count();
    assert!(lost * 300 < smooth.len(), "{lost} of {} pixels lost to holes", smooth.len());
}

/// A 60% see-through pane over a red floor shows the floor through it as much
/// in the field preview as in the mesh one (and in any glTF viewer). The march
/// stops a hair in front of a surface; stepping "through" from there landed
/// outside the pane again, which was met two or three more times, and the
/// pane came out nearly solid gray.
#[test]
fn a_see_through_pane_lets_as_much_through_as_the_mesh() {
    let doc = json!({"version": 2, "settings": {"ground": false},
        "materials": {"red": {"color": "#ff0000", "roughness": 0.7}, "water": {"color": "#1f3a3a", "roughness": 0.04, "opacity": 0.6}},
        "objects": [
            {"name": "floor", "material": "red", "voxelSize": 0.01, "shape": {"op": "box", "size": [1, 0.05, 1]}},
            {"name": "water", "material": "water", "voxelSize": 0.004, "transform": {"translate": [0, 0.3, 0]}, "shape": {"op": "cylinder", "radius": 0.3, "height": 0.02}}
        ]});
    let scene = core::parse_scene(&doc.to_string()).unwrap();
    let opts = |source| RenderOptions { size: 120, views: vec![View::Angle { yaw: 20.0, pitch: 45.0, fov: 35.0 }], labels: false, bloom: false, source, ..RenderOptions::default() };
    let field = core::compare::decode(&core::render_png(&scene, &opts(core::render::Source::Field)).unwrap()).unwrap();
    let mesh = core::compare::decode(&core::render_png(&scene, &opts(core::render::Source::Mesh)).unwrap()).unwrap();
    // The middle of the picture is the pane over the floor: reddish in both.
    let at = |p: &core::compare::Picture| p.rgb[60 * p.w + 60];
    let (f, m) = (at(&field), at(&mesh));
    assert!(f[0] > f[1] + 0.1, "the red floor shows through: {f:?} (mesh {m:?})");
    for k in 0..3 {
        assert!((f[k] - m[k]).abs() < 0.03, "field {f:?}, mesh {m:?}");
    }
}

/// A cloth-thin sheet (6 mm) in a big scene: the march's check that a solid
/// really starts at a hit stepped its tolerance (several millimeters in a
/// scene 40 m across) past the hit, beyond the sheet's back, and walked on
/// through it: a banner on a gatehouse came out as a thin curve, cracked.
#[test]
fn a_thin_sheet_in_a_big_scene_is_drawn_whole() {
    let sheet = json!({"op": "sheet", "thickness": 0.006,
        "points": [[-0.65, 2, 0], [0.65, 2, 0], [0.65, -1.4, 0], [-0.65, -1.4, 0]], "triangles": [[0, 1, 2], [0, 2, 3]]});
    let doc = json!({"version": 2, "objects": [
        {"name": "yard", "shape": {"op": "color", "color": "#808080", "child": {"op": "transform", "translate": [0, -0.1, -1], "child": {"op": "box", "size": [40, 0.2, 20]}}}},
        {"name": "wall", "shape": {"op": "color", "color": "#808080", "child": {"op": "transform", "translate": [0, 3, -0.5], "child": {"op": "box", "size": [12, 6, 0.4]}}}},
        {"name": "banner", "transform": {"translate": [0, 3, 0.1]}, "shape": {"op": "color", "color": "#ff0000", "child": sheet}}
    ]});
    let scene = core::parse_scene(&doc.to_string()).unwrap();
    for view in [View::Front, View::Angle { yaw: -40.0, pitch: 10.0, fov: 0.0 }] {
        let opts = RenderOptions { size: 128, views: vec![view], labels: false, bloom: false, part: Some("banner".into()), ..RenderOptions::default() };
        let p = core::compare::decode(&core::render_png(&scene, &opts).unwrap()).unwrap();
        let red = p.rgb.iter().filter(|c| c[0] > c[1] + 0.25 && c[0] > c[2] + 0.25).count();
        let mesh = core::compare::decode(&core::render_png(&scene, &RenderOptions { source: core::render::Source::Mesh, ..opts.clone() }).unwrap()).unwrap();
        let red_mesh = mesh.rgb.iter().filter(|c| c[0] > c[1] + 0.25 && c[0] > c[2] + 0.25).count();
        assert!(red_mesh > 1000, "{view:?}: mesh shows {red_mesh} red pixels");
        assert!(red * 10 > red_mesh * 9, "{view:?}: field shows {red} red pixels, mesh {red_mesh}");
    }
}
