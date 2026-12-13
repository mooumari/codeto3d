//! render --zoom: frame one spot of a scene, still drawing what is around it.

use codeto3d_core::{self as core, RenderOptions, View};
use serde_json::json;

fn scene() -> core::Scene {
    let doc = json!({"version": 2, "objects": [
        {"name": "table", "transform": {"translate": [0, 0.75, 0]}, "shape": {"op": "box", "size": [1.2, 0.05, 0.6], "name": "top"}},
        {"name": "cup", "transform": {"translate": [0.3, 0.825, 0]}, "shape": {"op": "cylinder", "radius": 0.04, "height": 0.1}},
        {"name": "far", "transform": {"translate": [5, 0.5, 0]}, "shape": {"op": "sphere", "radius": 0.5}}
    ]});
    core::parse_scene(&doc.to_string()).unwrap()
}

fn render(s: &core::Scene, zoom: Option<&str>, object: Option<&str>) -> core::Result<Vec<u8>> {
    core::render_png(s, &RenderOptions { size: 96, views: vec![View::Front], labels: false, bloom: false, part: zoom.map(String::from), focus: object.map(String::from), ..RenderOptions::default() })
}

/// Share of pixels that are not background (the background shades from top to
/// bottom, so each row is compared with its own corner pixel).
fn filled(png: &[u8]) -> f32 {
    let p = core::compare::decode(png).unwrap();
    let mut n = 0;
    for y in 0..p.h {
        let bg = p.rgb[y * p.w];
        n += (0..p.w).filter(|&x| p.rgb[y * p.w + x].iter().zip(&bg).any(|(a, b)| (a - b).abs() > 0.06)).count();
    }
    n as f32 / (p.w * p.h) as f32
}

#[test]
fn zoom_takes_objects_parts_points_and_boxes() {
    let s = scene();
    let whole = render(&s, None, None).unwrap();
    // The cup is small in the whole scene and fills much of a zoomed picture.
    let cup = render(&s, Some("cup"), None).unwrap();
    assert!(filled(&cup) > filled(&whole) * 2.0, "{} vs {}", filled(&cup), filled(&whole));
    // A point and radius around the cup, and the same box, frame alike.
    let point = render(&s, Some("0.3,0.825,0,0.08"), None).unwrap();
    let boxed = render(&s, Some("0.22,0.745,-0.08,0.38,0.905,0.08"), None).unwrap();
    assert_eq!(point, boxed);
    // A zoom keeps what is around (the table shows under the cup); --object does not.
    let only = render(&s, None, Some("cup")).unwrap();
    assert!(filled(&point) > filled(&only), "{} vs {}", filled(&point), filled(&only));
    // A part of one object.
    render(&s, Some("table#top"), None).unwrap();
    // Clear errors.
    for (bad, says) in [("1,2", "point and radius"), ("0,0,0,-1", "radius"), ("a,b,c,d", "point and radius"), ("nothing", "or give an object"), ("table#nope", "no part named")] {
        let e = render(&s, Some(bad), None).err().unwrap().to_string();
        assert!(e.contains(says), "{bad}: {e}");
    }
}

#[test]
fn zoom_on_a_scattered_name_frames_all_its_copies() {
    // "apple" is scattered into apple_1..apple_3 inside a group: the name frames them all.
    let doc = json!({"version": 2, "objects": [
        {"name": "room", "children": [
            {"name": "table", "transform": {"translate": [0, 0.75, 0]}, "shape": {"op": "box", "size": [1.2, 0.05, 0.6]}},
            {"name": "apple", "shape": {"op": "sphere", "radius": 0.04}, "scatter": {"count": 3, "on": "table", "seed": 1}}
        ]},
        {"name": "far", "transform": {"translate": [5, 0.5, 0]}, "shape": {"op": "sphere", "radius": 0.5}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let a = render(&s, Some("apple"), None).unwrap();
    let b = render(&s, Some("room/apple"), None).unwrap();
    assert_eq!(a, b);
    assert!(filled(&a) > filled(&render(&s, None, None).unwrap()) * 2.0);
}

#[test]
fn zoom_says_when_there_is_nothing_to_frame() {
    let s = scene();
    for (bad, says) in [
        ("", "give a part"),
        ("0,0,0,-0.2", "radius (the 4th number) must be at least"), ("0,0,0,1e-9", "radius (the 4th number) must be at least"),
        ("1,1,1,1,1,1", "no size"),
        ("100,100,100,0.1", "nothing is drawn there"),
        // In the air, inside the scene's outer box (between the table and the ball).
        ("2.5,0.5,0,0.05", "nothing is drawn there"),
        ("0,0,0,1e9", "over 50 times bigger"),
    ] {
        let e = render(&s, Some(bad), None).err().unwrap().to_string();
        assert!(e.contains(says), "{bad:?}: {e}");
    }
    // A zoom outside the one object shown.
    let e = render(&s, Some("far"), Some("cup")).err().unwrap().to_string();
    assert!(e.contains("nothing of the shown object"), "{e}");
}

#[test]
fn zoom_follows_an_object_a_pose_moves() {
    // The hat is attached to the neck bone: in the wave pose it moves, and the
    // zoomed picture moves with it (it differs from framing the hat at rest).
    let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rigged.json")).unwrap();
    let s = core::parse_scene(&json).unwrap();
    let opts = |pose: Option<&str>| RenderOptions {
        size: 96,
        views: vec![View::Front],
        labels: false,
        bloom: false,
        source: core::render::Source::Mesh,
        part: Some("hat".into()),
        pose: pose.map(String::from),
        ..RenderOptions::default()
    };
    let rest = core::render_png(&s, &opts(None)).unwrap();
    let posed = core::render_png(&s, &opts(Some("wave"))).unwrap();
    // The hat fills a similar share of both pictures (not cut off or lost).
    let (a, b) = (filled(&rest), filled(&posed));
    assert!(b > a * 0.7, "{a} vs {b}");
}

/// The same scene in a dark color (the file's plain white is close to the background).
fn dark_scene() -> core::Scene {
    let doc = json!({"version": 2, "objects": [
        {"name": "table", "transform": {"translate": [0, 0.75, 0]}, "shape": {"op": "color", "color": "#553322", "child": {"op": "box", "size": [1.2, 0.05, 0.6], "name": "top"}}},
        {"name": "cup", "transform": {"translate": [0.3, 0.825, 0]}, "shape": {"op": "color", "color": "#553322", "child": {"op": "cylinder", "radius": 0.04, "height": 0.1}}},
        {"name": "far", "transform": {"translate": [5, 0.5, 0]}, "shape": {"op": "color", "color": "#553322", "child": {"op": "sphere", "radius": 0.5}}}
    ]});
    core::parse_scene(&doc.to_string()).unwrap()
}

#[test]
fn the_glb_source_zooms_and_shows_one_object() {
    let s = dark_scene();
    let glb = |zoom: Option<&str>, object: Option<&str>| {
        core::render_png(&s, &RenderOptions { size: 96, views: vec![View::Front], labels: false, bloom: false, source: core::Source::Glb, part: zoom.map(String::from), focus: object.map(String::from), ..RenderOptions::default() }).unwrap()
    };
    let whole = glb(None, None);
    let cup = glb(Some("cup"), None);
    assert!(filled(&cup) > filled(&whole) * 2.0, "{} vs {}", filled(&cup), filled(&whole));
    let only = glb(None, Some("cup"));
    assert!(filled(&only) > filled(&whole) * 2.0, "{} vs {}", filled(&only), filled(&whole));
}

#[test]
fn render_draws_a_glb_file() {
    let s = dark_scene();
    let bytes = core::build_glb(&s).unwrap();
    let opts = |zoom: Option<&str>, object: Option<&str>| RenderOptions { size: 96, views: vec![View::Front], labels: false, bloom: false, part: zoom.map(String::from), focus: object.map(String::from), ..RenderOptions::default() };
    let whole = core::render_glb_file_png(&bytes, &opts(None, None)).unwrap();
    let cup = core::render_glb_file_png(&bytes, &opts(Some("cup"), None)).unwrap();
    assert!(filled(&cup) > filled(&whole) * 2.0, "{} vs {}", filled(&cup), filled(&whole));
    let point = core::render_glb_file_png(&bytes, &opts(Some("0.3,0.825,0,0.08"), None)).unwrap();
    assert!(filled(&point) > filled(&whole) * 2.0);
    core::render_glb_file_png(&bytes, &opts(None, Some("table"))).unwrap();
    let e = core::render_glb_file_png(&bytes, &opts(None, Some("nope"))).err().unwrap().to_string();
    assert!(e.contains("no node named \"nope\"") && e.contains("cup"), "{e}");
    let e = core::render_glb_file_png(&bytes, &opts(Some("9,9,9,0.1"), None)).err().unwrap().to_string();
    assert!(e.contains("nothing is drawn there"), "{e}");
}

#[test]
fn a_box_zoom_fits_its_corners_in_a_slanted_view() {
    // A wall seen nearly edge-on: framing a ball around its box left half the
    // picture empty; its corners as they land in the picture fill it.
    let doc = json!({"version": 2, "objects": [
        {"name": "wall", "transform": {"translate": [0, 0.4, 0]}, "shape": {"op": "color", "color": "#553322", "child": {"op": "box", "size": [1.2, 0.8, 0.02]}}},
        {"name": "far", "transform": {"translate": [5, 0.5, 0]}, "shape": {"op": "color", "color": "#553322", "child": {"op": "sphere", "radius": 0.5}}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let top = "-0.6,0,-0.01,0.6,0.8,0.01";
    for view in [View::Angle { yaw: 70.0, pitch: 10.0, fov: 35.0 }, View::Angle { yaw: 70.0, pitch: 10.0, fov: 0.0 }] {
        let png = core::render_png(&s, &RenderOptions { size: 96, views: vec![view], labels: false, bloom: false, part: Some(top.into()), ..RenderOptions::default() }).unwrap();
        let p = core::compare::decode(&png).unwrap();
        // The wall reaches across the picture one way or the other.
        let lit = |x: usize, y: usize| {
            let bg = p.rgb[y * p.w];
            p.rgb[y * p.w + x].iter().zip(&bg).any(|(a, b)| (a - b).abs() > 0.06)
        };
        let (mut lo, mut hi) = ((p.w, p.h), (0, 0));
        for y in 0..p.h {
            for x in 0..p.w {
                if lit(x, y) {
                    lo = (lo.0.min(x), lo.1.min(y));
                    hi = (hi.0.max(x), hi.1.max(y));
                }
            }
        }
        let (w, h) = ((hi.0 + 1 - lo.0) as f32 / p.w as f32, (hi.1 + 1 - lo.1) as f32 / p.h as f32);
        assert!(w.max(h) > 0.85, "{view:?}: the wall spans {w} x {h} of the picture");
    }
}

#[test]
fn a_posed_zoom_to_a_name_keeps_the_textures() {
    // With a pose and a zoom to an object, the field and glb sources draw the
    // file with its pictures (they used to draw bare triangles or refuse).
    let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/rigged.json")).unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(&json).unwrap();
    doc["materials"]["felt"]["pattern"] = json!({"kind": "wood", "color2": "#101020", "scale": 0.02});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    for source in [core::Source::Field, core::Source::Glb] {
        let opts = RenderOptions { size: 96, views: vec![View::Front], labels: false, bloom: false, source, part: Some("hat".into()), pose: Some("wave".into()), ..RenderOptions::default() };
        let png = core::render_png(&s, &opts).unwrap_or_else(|e| panic!("{source:?}: {e}"));
        // The hat fills the picture, where the pose put it.
        assert!(filled(&png) > 0.3, "{source:?}: filled {}", filled(&png));
    }
}

#[test]
fn clip_leaves_out_what_is_in_front_of_the_zoomed_spot() {
    // A blue wall, and a red crate standing in front of it (seen from the front).
    let doc = json!({"version": 2,
        "materials": {"blue": {"color": "#2040ff"}, "red": {"color": "#ff2020"}},
        "objects": [
            {"name": "wall", "material": "blue", "transform": {"translate": [0, 1, -1]}, "shape": {"op": "box", "size": [4, 2, 0.1]}},
            {"name": "crate", "material": "red", "transform": {"translate": [0, 0.5, 0.6]}, "shape": {"op": "box", "size": [1, 1, 1]}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let middle_of = |s: &core::Scene, clip: bool, source: core::Source| {
        let png = core::render_png(s, &RenderOptions { size: 64, views: vec![View::Front], labels: false, bloom: false, part: Some("0,0.5,-0.95,0.2".into()), clip, source, ..RenderOptions::default() }).unwrap();
        let p = core::compare::decode(&png).unwrap();
        p.rgb[32 * p.w + 32]
    };
    let middle = |clip: bool| middle_of(&s, clip, core::Source::Field);
    let (seen, clipped) = (middle(false), middle(true));
    assert!(seen[0] > seen[2], "without --clip the crate hides the spot: {seen:?}");
    assert!(clipped[2] > clipped[0], "with --clip the wall shows: {clipped:?}");
    // On the mesh too (and so with a pose or the file). A zoom to a spot
    // builds only what is near it there: the crate stands closer.
    let mut near = doc.clone();
    near["objects"][1]["transform"]["translate"] = json!([0, 0.5, -0.2]);
    let near = core::parse_scene(&near.to_string()).unwrap();
    let (seen, clipped) = (middle_of(&near, false, core::Source::Mesh), middle_of(&near, true, core::Source::Mesh));
    assert!(seen[0] > seen[2], "mesh, without --clip: {seen:?}");
    assert!(clipped[2] > clipped[0], "mesh, with --clip: {clipped:?}");
    // Only with a zoom.
    let e = core::render_png(&s, &RenderOptions { clip: true, ..RenderOptions::default() }).unwrap_err().to_string();
    assert!(e.contains("--zoom"), "{e}");
}
