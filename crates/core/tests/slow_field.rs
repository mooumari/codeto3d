//! Shapes whose field rises slower than 1 per meter (stretched, blended): a
//! field value within the tolerance is a point further off than that. The
//! simplifier must judge distance as the scoreboard does (value over slope),
//! or it leaves long triangles that sag past the tolerance (a sneaker's upper,
//! cut by a smooth intersect: 0.6% -> 1.3% of its surface off).

use codeto3d_core as core;

fn build_one(shape: &str) -> core::BuiltObject {
    // The kept store would hand back a mesh made by another engine.
    std::env::set_var("CODETO3D_NO_CACHE", "1");
    let json = format!(r#"{{"version":2,"settings":{{"voxelSize":0.002}},"objects":[{{"name":"x","shape":{shape}}}]}}"#);
    let s = core::parse_scene(&json).unwrap();
    let mats = core::Materials::from_scene(&s).unwrap();
    core::build_objects(&s, &mats).unwrap().remove(0)
}

#[test]
fn slow_fields_stay_within_the_tolerance() {
    let shapes = [
        // A ball stretched 4 times: its field rises at a quarter speed at the ends.
        r#"{"op":"transform","scale":[4,1,1.5],"child":{"op":"sphere","radius":0.12}}"#,
        // A stretched ball cut by a box with a smooth seam.
        r#"{"op":"intersect","smooth":0.1,"children":[{"op":"transform","scale":[1,0.6,2.2],"child":{"op":"sphere","radius":0.2}},{"op":"transform","translate":[0,0.15,0],"child":{"op":"box","size":[0.5,0.3,0.9]}}]}"#,
    ];
    for shape in shapes {
        let o = build_one(shape);
        let q = core::quality::object(&o, glam::Mat4::IDENTITY, None).json();
        let (bad, max) = (q["offBad"].as_f64().unwrap(), q["offMax"].as_f64().unwrap());
        // Before: 10.6% and 11.1% of the surface off, up to 3.6 and 3.8 tolerances.
        // After: 0.5% and 0.7%, up to 1.1 and 1.2.
        assert!(bad < 2.0, "{shape}: {bad}% of the surface is off by more than the tolerance");
        assert!(max < 1.6, "{shape}: the worst spot is {max} tolerances off");
    }
}
