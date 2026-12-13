use codeto3d_core as core;

fn scene(json: &str) -> core::Scene {
    core::parse_scene(json).unwrap()
}

fn report(json: &str) -> serde_json::Value {
    serde_json::from_str(&core::inspect_json(&scene(json)).unwrap()).unwrap()
}

#[test]
fn sphere_volume_and_bounds_are_accurate() {
    let r = report(r#"{"objects":[{"name":"s","shape":{"op":"sphere","radius":1}}]}"#);
    let o = &r["objects"][0];
    let vol = o["volume"].as_f64().unwrap();
    let exact = 4.0 / 3.0 * std::f64::consts::PI;
    assert!((vol - exact).abs() / exact < 0.01, "volume {vol} vs {exact}");
    let size = o["worldBounds"]["size"][0].as_f64().unwrap();
    assert!((size - 2.0).abs() < 0.01, "size {size}");
    assert_eq!(o["pieces"], 1);
}

#[test]
fn subtracting_everything_leaves_no_surface() {
    let r = report(
        r#"{"objects":[{"name":"gone","shape":{"op":"subtract","base":{"op":"sphere","radius":1},
            "cuts":[{"op":"box","size":[3,3,3]}]}}]}"#,
    );
    assert_eq!(r["objects"][0]["triangles"], 0);
    assert!(r["objects"][0]["warnings"][0].as_str().unwrap().contains("no surface"));
}

#[test]
fn separate_spheres_are_reported_as_pieces() {
    let r = report(
        r#"{"objects":[{"name":"two","shape":{"op":"union","children":[
            {"op":"sphere","radius":0.5},
            {"op":"transform","translate":[2,0,0],"child":{"op":"sphere","radius":0.5}}]}}]}"#,
    );
    assert_eq!(r["objects"][0]["pieces"], 2);
}

#[test]
fn object_transform_goes_to_world_bounds() {
    let r = report(
        r#"{"objects":[{"name":"p","transform":{"translate":[0,5,0]},
            "shape":{"op":"box","size":[1,1,1]},
            "children":[{"name":"c","transform":{"translate":[1,0,0]},"shape":{"op":"sphere","radius":0.25}}]}]}"#,
    );
    let c = &r["objects"][1];
    assert_eq!(c["path"], "p/c");
    let center = c["worldBounds"]["center"].as_array().unwrap();
    assert!((center[0].as_f64().unwrap() - 1.0).abs() < 0.01);
    assert!((center[1].as_f64().unwrap() - 5.0).abs() < 0.01);
}

#[test]
fn glb_has_valid_header() {
    let glb = core::build_glb(&scene(r#"{"objects":[{"name":"s","shape":{"op":"sphere","radius":1}}]}"#)).unwrap();
    assert_eq!(&glb[0..4], b"glTF");
    assert_eq!(u32::from_le_bytes(glb[8..12].try_into().unwrap()) as usize, glb.len());
}

#[test]
fn errors_point_at_the_bad_node() {
    // (Found when the scene is read, before any slow work.)
    let err = core::parse_scene(
        r#"{"objects":[{"name":"hero","shape":{"op":"union","children":[
            {"op":"sphere","radius":1},{"op":"sphere","radius":-2}]}}]}"#,
    )
    .and_then(|bad| core::build_glb(&bad).map(|_| bad))
    .map(|_| ())
    .unwrap_err()
    .to_string();
    assert!(err.contains("hero/union[1]/sphere") && err.contains("radius"), "{err}");
}

#[test]
fn distorted_shapes_mesh_without_holes() {
    // Twist, bend and displacement break the "distance is exact" assumption;
    // interval culling must still find every piece of surface.
    let r = report(
        r#"{"objects":[
          {"name":"twist","shape":{"op":"twist","degreesPerUnit":400,"child":{"op":"box","size":[1.2,2,0.06]}}},
          {"name":"bumpy","shape":{"op":"displace","amplitude":0.25,"frequency":5,"child":{"op":"sphere","radius":0.7}}},
          {"name":"bent","shape":{"op":"bend","degreesPerUnit":150,"child":{"op":"box","size":[1.6,0.04,0.4]}}}]}"#,
    );
    for o in r["objects"].as_array().unwrap() {
        assert_eq!(o["openEdges"], 0, "{} has holes", o["path"]);
        // Strong noise can genuinely create small floating islands, so only
        // the twisted and bent plates must stay in one piece.
        if o["path"] != "bumpy" {
            assert_eq!(o["pieces"], 1, "{} broke apart", o["path"]);
        }
    }
}

#[test]
fn a_bent_shape_away_from_the_origin_keeps_its_voxel_size() {
    // A bend turns points around the Z axis: the bounds must not count z as
    // distance from that axis (a sail built off-center was meshed coarser, with a
    // warning about too many cells).
    let r = report(
        r#"{"settings":{"voxelSize":0.01},"objects":[
          {"name":"sail","shape":{"op":"bend","degreesPerUnit":6,"child":{"op":"transform","translate":[1.5,0,3],"child":{"op":"box","size":[3,0.03,6]}}}}]}"#,
    );
    let o = &r["objects"][0];
    assert_eq!(o["voxelSize"].as_f64().unwrap(), 0.01, "{o}");
    assert!(o["warnings"].as_array().unwrap().is_empty(), "{}", o["warnings"]);
}

#[test]
fn long_thin_objects_keep_their_voxel_size() {
    // A guitar string: 0.75 m long, 1 mm thick. The grid is sparse, so many cells
    // along its length are cheap; it used to be capped at 1024 per side and broke
    // into pieces.
    let r = report(
        r#"{"settings":{"voxelSize":0.00025},"objects":[
          {"name":"string","shape":{"op":"capsule","from":[0,0,0],"to":[0,0.75,0],"radius":0.0005}}]}"#,
    );
    let o = &r["objects"][0];
    assert_eq!(o["voxelSize"].as_f64().unwrap(), 0.00025, "{o}");
    assert_eq!(o["pieces"], 1, "{o}");
}
