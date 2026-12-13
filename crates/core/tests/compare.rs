//! Comparing a model with a picture, and views at any angle.

use codeto3d_core::{self as core, RenderOptions, View};

fn box_scene(w: f32, h: f32) -> core::Scene {
    core::parse_scene(&format!(
        r##"{{"version":2,"objects":[{{"name":"b","shape":{{"op":"color","color":"#3366cc","child":
            {{"op":"box","size":[{w},{h},0.4]}}}}}}]}}"##
    ))
    .unwrap()
}

/// A picture of a scene: our own render, without labels, on its plain background.
fn picture(scene: &core::Scene, view: View) -> Vec<u8> {
    core::render_png(scene, &RenderOptions { size: 256, views: vec![view], labels: false, ..RenderOptions::default() }).unwrap()
}

#[test]
fn views_take_any_angle() {
    assert_eq!(View::parse("30:15").unwrap(), View::Angle { yaw: 30.0, pitch: 15.0, fov: 35.0 });
    assert_eq!(View::parse("-90:0:0").unwrap(), View::Angle { yaw: -90.0, pitch: 0.0, fov: 0.0 });
    assert!(View::parse("30").is_err());
    assert!(View::parse("a:b").is_err());
    assert!(View::parse("0:0:170").unwrap_err().0.contains("fov"));
}

#[test]
fn an_angle_matches_its_named_view() {
    // yaw 90 with no perspective is the right view.
    let s = box_scene(1.0, 0.6);
    let named = picture(&s, View::Right);
    let angle = picture(&s, View::Angle { yaw: 90.0, pitch: 0.0, fov: 0.0 });
    assert_eq!(named, angle);
}

#[test]
fn the_same_model_matches_its_own_picture() {
    let s = box_scene(1.0, 0.6);
    let view = View::Angle { yaw: 25.0, pitch: 20.0, fov: 35.0 };
    let (_, r) = core::compare_png(&s, &picture(&s, view), view, 256, &RenderOptions::default()).unwrap();
    assert!(r.outline_match > 0.97, "{}", r.outline_match);
    assert!(r.notes.is_empty(), "{:?}", r.notes);
}

#[test]
fn a_wrong_width_is_named() {
    let truth = box_scene(1.0, 0.6);
    let wide = box_scene(1.4, 0.6);
    let (_, r) = core::compare_png(&wide, &picture(&truth, View::Front), View::Front, 256, &RenderOptions::default()).unwrap();
    assert!(r.outline_match < 0.9, "{}", r.outline_match);
    assert!(r.notes.iter().any(|n| n.contains("wider")), "{:?}", r.notes);
}

#[test]
fn bad_pictures_are_refused() {
    let s = box_scene(1.0, 1.0);
    let e = core::compare_png(&s, b"not a picture", View::Front, 128, &RenderOptions::default()).unwrap_err();
    assert!(e.0.contains("PNG or JPEG"), "{}", e.0);
}

#[test]
fn a_side_can_take_a_pitch() {
    assert_eq!(View::parse("back:30").unwrap(), View::Angle { yaw: 180.0, pitch: 30.0, fov: 35.0 });
    assert_eq!(View::parse("left:10:0").unwrap(), View::Angle { yaw: -90.0, pitch: 10.0, fov: 0.0 });
    assert_eq!(View::parse("-30:15").unwrap().spec(), "-30:15:35");
}

#[test]
fn auto_finds_the_angle() {
    // A box that is clearly longer one way, seen from the front right and above.
    let s = box_scene(1.2, 0.5);
    let truth = View::Angle { yaw: 35.0, pitch: 25.0, fov: 35.0 };
    let (_, r) = core::compare_views_png(&s, &picture(&s, truth), "auto", 128, &RenderOptions::default()).unwrap();
    assert!(r.outline_match > 0.95, "{} at {}", r.outline_match, r.view);
    assert!(!r.tried.is_empty());
    // A list: each view is scored, the best is drawn.
    let (_, r) = core::compare_views_png(&s, &picture(&s, truth), "front, 35:25", 128, &RenderOptions::default()).unwrap();
    assert_eq!(r.view, "35:25:35");
    assert_eq!(r.tried.len(), 2);
    assert!(r.tried[0].1 > r.tried[1].1);
}

#[test]
fn glow_does_not_widen_the_outline() {
    let s = core::parse_scene(
        r##"{"version":2,"materials":{"lamp":{"color":"#ffeeaa","emissive":"#ffcc66","emissiveStrength":3}},
        "objects":[{"name":"b","material":"lamp","shape":{"op":"sphere","radius":0.5}}]}"##,
    )
    .unwrap();
    // A photo has no halo around the lamp.
    let photo = core::render_png(&s, &RenderOptions { size: 256, views: vec![View::Front], labels: false, bloom: false, ..RenderOptions::default() }).unwrap();
    let (_, r) = core::compare_png(&s, &photo, View::Front, 256, &RenderOptions::default()).unwrap();
    assert!(r.outline_match > 0.97, "{}", r.outline_match);
}
