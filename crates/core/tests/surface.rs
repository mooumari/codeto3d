//! Parts put on another shape of the same object: `onSurface` and `dropOnto`.

use codeto3d_core as core;

/// Builds every object of a scene of `shapes` (IR JSON each), 1 mm voxels.
fn build(shapes: &[String]) -> core::Result<Vec<core::BuiltObject>> {
    let objects: Vec<String> = shapes.iter().enumerate().map(|(i, s)| format!(r#"{{"name":"o{i}","shape":{s}}}"#)).collect();
    let json = format!(r#"{{"version":2,"settings":{{"voxelSize":0.001}},"objects":[{}]}}"#, objects.join(","));
    let s = core::parse_scene(&json)?;
    let mats = core::Materials::from_scene(&s)?;
    core::build_objects(&s, &mats)
}

/// The smallest and largest corner of a mesh.
fn extent(o: &core::BuiltObject) -> ([f32; 3], [f32; 3]) {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in &o.mesh.positions {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    (lo, hi)
}

fn moved(shape: &str, t: [f32; 3]) -> String {
    format!(r#"{{"op":"transform","translate":{t:?},"child":{shape}}}"#)
}

const BALL: &str = r#"{"op":"sphere","radius":0.1}"#;

#[test]
fn on_surface_lays_a_part_on_the_top_wherever_it_is() {
    // A bead 1 cm over the flat floor, laid on a ball of radius 0.1: its middle
    // ends 1 cm over the ball's top under it, wherever across it is.
    let bead = r#"{"op":"sphere","radius":0.004}"#;
    let on = |x: f32| format!(r#"{{"op":"onSurface","target":{BALL},"child":{}}}"#, moved(bead, [x, 0.01, 0.0]));
    let built = build(&[on(0.0), on(0.06)]).unwrap();
    for (o, x) in built.iter().zip([0.0f32, 0.06]) {
        let (lo, hi) = extent(o);
        let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let top = (0.01 - x * x).sqrt();
        assert!((mid[0] - x).abs() < 0.0015, "stays across where it was: {mid:?}");
        assert!((mid[1] - (top + 0.01)).abs() < 0.0015, "1 cm over the top ({}) at x = {x}: {mid:?}", top);
    }
}

#[test]
fn on_surface_follows_a_long_part_along_the_top() {
    // A rod lying along X 2 mm over the floor bends over the ball's top: its ends
    // sit lower than its middle, by the ball's drop there.
    let rod = r#"{"op":"capsule","from":[-0.07,0.002,0],"to":[0.07,0.002,0],"radius":0.002}"#;
    let o = &build(&[format!(r#"{{"op":"onSurface","target":{BALL},"child":{rod}}}"#)]).unwrap()[0];
    let near = |x: f32| {
        o.mesh.positions.iter().filter(|p| (p[0] - x).abs() < 0.002).map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max)
    };
    for x in [0.0f32, 0.04, -0.06] {
        let want = (0.01 - x * x).sqrt() + 0.004;
        assert!((near(x) - want).abs() < 0.0015, "top of the rod at x = {x}: {} (want {want})", near(x));
    }
}

#[test]
fn drop_onto_touches_with_the_gap_and_align_stands_it_square() {
    // A flat box dropped from high above lands on the ball's top, 1 mm over it.
    let tile = r#"{"op":"box","size":[0.01,0.002,0.01]}"#;
    let drop = |x: f32, extra: &str| {
        format!(r#"{{"op":"dropOnto","target":{BALL},"gap":0.001{extra},"child":{}}}"#, moved(tile, [x, 0.5, 0.0]))
    };
    let pin = r#"{"op":"cylinder","radius":0.002,"height":0.04}"#;
    let stood = format!(r#"{{"op":"dropOnto","target":{BALL},"align":true,"child":{}}}"#, moved(pin, [0.06, 0.5, 0.0]));
    let upright = format!(r#"{{"op":"dropOnto","target":{BALL},"child":{}}}"#, moved(pin, [0.06, 0.5, 0.0]));
    let built = build(&[drop(0.0, ""), stood, upright]).unwrap();
    let (lo, _) = extent(&built[0]);
    assert!((lo[1] - 0.101).abs() < 0.001, "bottom 1 mm over the top: {lo:?}");
    // Upright, the pin stays thin across; turned square to the ball 0.06 off the
    // middle (37 degrees), it leans out.
    let width = |o: &core::BuiltObject| {
        let (lo, hi) = extent(o);
        hi[0] - lo[0]
    };
    assert!(width(&built[2]) < 0.006, "upright: {}", width(&built[2]));
    assert!(width(&built[1]) > 0.02, "leans with the surface: {}", width(&built[1]));
    // Its top leans outward (away from the ball's middle).
    let o = &built[1].mesh.positions;
    let top = o.iter().fold([0.0f32; 3], |a, p| if p[1] > a[1] { *p } else { a });
    let bottom = o.iter().fold([0.0f32, 1.0, 0.0], |a, p| if p[1] < a[1] { *p } else { a });
    assert!(top[0] > bottom[0] + 0.015, "leans outward: top {top:?}, bottom {bottom:?}");
}

#[test]
fn parts_on_different_targets_each_follow_their_own() {
    // The same part on two balls: each measured for itself (nothing mixed up).
    let bead = moved(r#"{"op":"sphere","radius":0.004}"#, [0.0, 0.01, 0.0]);
    let small = r#"{"op":"sphere","radius":0.05}"#;
    let built = build(&[
        format!(r#"{{"op":"onSurface","target":{BALL},"child":{bead}}}"#),
        format!(r#"{{"op":"onSurface","target":{small},"child":{bead}}}"#),
    ])
    .unwrap();
    let mid = |o: &core::BuiltObject| {
        let (lo, hi) = extent(o);
        (lo[1] + hi[1]) / 2.0
    };
    assert!((mid(&built[0]) - 0.11).abs() < 0.0015, "{}", mid(&built[0]));
    assert!((mid(&built[1]) - 0.06).abs() < 0.0015, "{}", mid(&built[1]));
}

#[test]
fn drop_onto_says_when_nothing_is_under() {
    let tile = moved(r#"{"op":"box","size":[0.01,0.002,0.01]}"#, [1.0, 0.5, 0.0]);
    let e = build(&[format!(r#"{{"op":"dropOnto","target":{BALL},"child":{tile}}}"#)]).err().unwrap().to_string();
    assert!(e.contains("nothing of the target is under the shape"), "{e}");
}
