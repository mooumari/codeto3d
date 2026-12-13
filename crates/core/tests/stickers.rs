//! Stickers: a drawing thrown onto the first surface a projector meets.

use codeto3d_core as core;

fn build_one(json: &str) -> core::Result<core::BuiltObject> {
    let s = core::parse_scene(json)?;
    let mats = core::Materials::from_scene(&s)?;
    Ok(core::build_objects(&s, &mats)?.remove(0))
}

/// A 6 cm white square, thrown from `from` toward `toward`, on `shape`.
fn square_on(shape: &str, from: [f32; 3], toward: [f32; 3]) -> String {
    format!(
        r##"{{"version":2,"settings":{{"voxelSize":0.001}},"materials":{{"red":{{"color":"#b03030"}},"ink":{{"color":"#ffffff"}}}},
        "objects":[{{"name":"x","shape":{{"op":"paint","child":{{"op":"material","material":"red","child":{shape}}},
        "region":{{"op":"material","material":"ink","child":{{"op":"sticker","fills":[[[[-0.03,-0.03],[0.03,-0.03],[0.03,0.03],[-0.03,0.03]]]],
        "from":{from:?},"toward":{toward:?}}}}}}}}}]}}"##
    )
}

/// The middles of the triangles in material `m`, with their normals.
fn faces_in(o: &core::BuiltObject, m: u32) -> Vec<([f32; 3], [f32; 3])> {
    let e = &o.mesh;
    e.indices
        .chunks_exact(3)
        .zip(&e.face_materials)
        .filter(|(_, &fm)| fm == m)
        .map(|(t, _)| {
            let p = |k: usize| e.positions[t[k] as usize];
            let n = |k: usize| e.normals[t[k] as usize];
            let mid = [0, 1, 2].map(|a| (p(0)[a] + p(1)[a] + p(2)[a]) / 3.0);
            let nrm = [0, 1, 2].map(|a| n(0)[a] + n(1)[a] + n(2)[a]);
            (mid, nrm)
        })
        .collect()
}

#[test]
fn a_sticker_on_a_thin_curved_wall_stays_on_the_front() {
    // A dome 3 mm thick, open at the back (z < 0): the projector looks at its
    // outside from +Z. A paint slab deep enough to reach the curved face would
    // also paint the inside; the sticker only paints the outside.
    let dome = r#"{"op":"slice","normal":[0,0,-1],"offset":0,"child":{"op":"shell","thickness":0.003,"child":{"op":"sphere","radius":0.08}}}"#;
    let o = build_one(&square_on(dome, [0.0, 0.0, 1.0], [0.0, 0.0, 0.0])).unwrap();
    let ink = faces_in(&o, 1);
    assert!(ink.len() > 20, "the sticker shows: {} triangles", ink.len());
    for (mid, n) in &ink {
        let r = (mid[0] * mid[0] + mid[1] * mid[1] + mid[2] * mid[2]).sqrt();
        assert!(r > 0.078, "only the outside (radius 0.08), not the inside (0.077): {mid:?} at {r}");
        assert!(n[2] > 0.0, "it faces the projector: {n:?}");
        // Inside the square, give or take a voxel.
        assert!(mid[0].abs() < 0.032 && mid[1].abs() < 0.032, "{mid:?}");
    }
    // It covers about the square (6 x 6 cm, a bit more on the curved face).
    let area: f32 = {
        let e = &o.mesh;
        e.indices
            .chunks_exact(3)
            .zip(&e.face_materials)
            .filter(|(_, &m)| m == 1)
            .map(|(t, _)| {
                let p = |k: usize| glam::Vec3::from(e.positions[t[k] as usize]);
                (p(1) - p(0)).cross(p(2) - p(0)).length() * 0.5
            })
            .sum()
    };
    assert!(area > 0.0036 && area < 0.0045, "area {area}");
}

#[test]
fn a_sticker_wraps_a_round_side_and_stops_where_it_turns_away() {
    // A cylinder of radius 0.03 seen from the side: the 6 cm square is as wide as
    // the cylinder, so it reaches round to where the side turns away (80 degrees).
    let can = r#"{"op":"cylinder","radius":0.03,"height":0.2}"#;
    let o = build_one(&square_on(can, [0.0, 0.0, 1.0], [0.0, 0.0, 0.0])).unwrap();
    let ink = faces_in(&o, 1);
    assert!(!ink.is_empty());
    for (mid, _) in &ink {
        // Never on the back half, and not past about 80 degrees round.
        let angle = mid[0].atan2(mid[2]).to_degrees().abs();
        assert!(mid[2] > 0.0 && angle < 84.0, "{mid:?} at {angle} degrees");
    }
    let widest = ink.iter().map(|(m, _)| m[0].atan2(m[2]).to_degrees().abs()).fold(0.0f32, f32::max);
    assert!(widest > 70.0, "it wraps round the side: {widest} degrees");
}

#[test]
fn a_sticker_says_when_it_misses_and_where_it_may_go() {
    let can = r#"{"op":"cylinder","radius":0.03,"height":0.2}"#;
    // Aimed past the cylinder.
    let e = build_one(&square_on(can, [1.0, 0.0, 1.0], [1.0, 0.0, 0.0])).err().unwrap().to_string();
    assert!(e.contains("meets no surface"), "{e}");
    // A sticker is paint only.
    let json = r#"{"version":2,"objects":[{"name":"x","shape":{"op":"union","children":[{"op":"sphere","radius":0.1},
        {"op":"sticker","fills":[[[[0,0],[1,0],[0,1]]]],"from":[0,0,1],"toward":[0,0,0]}]}}]}"#;
    let e = build_one(json).err().unwrap().to_string();
    assert!(e.contains("only works as what a shape is painted with"), "{e}");
}

#[test]
fn a_round_dot_sticker_is_measured_by_its_width() {
    // A 6 mm dot is one point of a line with its radius: it is 6 mm tall, not 0.
    let doc = r##"{"version":2,"settings":{"textures":{"size":64}},"materials":{"ink":{"color":"#223388"}},
        "objects":[{"name":"jar","shape":{"op":"paint","child":{"op":"cylinder","radius":0.04,"height":0.1},
        "region":{"op":"material","material":"ink","child":{"op":"sticker","lines":[[[0,0,0.003]]],"from":[0,0,0.5],"toward":[0,0,0]}}}}]}"##;
    let s = core::parse_scene(doc).unwrap();
    let r: serde_json::Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let w = r["objects"][0]["warnings"].to_string();
    assert!(w.contains("a sticker 6.0 mm tall"), "{w}");
}

/// A square across a ribbed wall (ribs 3 cm wide, 2 cm proud, like a shipping
/// container's): every spot of the surface inside the square is inked, also
/// along the ribs' edges. A grid spot that met a rib's steep side guessed the
/// surface far off, and alone it cut a gap there (a letter lost its stroke).
#[test]
fn a_sticker_across_ribs_has_no_gaps_at_their_edges() {
    let ribs: Vec<String> = (0..12)
        .map(|i| format!(r#"{{"op":"transform","translate":[{},0,0],"child":{{"op":"box","size":[0.03,1,0.24]}}}}"#, -0.33 + i as f32 * 0.06))
        .collect();
    let wall = format!(r#"{{"op":"union","children":[{{"op":"box","size":[1,1,0.2]}},{}]}}"#, ribs.join(","));
    let json = format!(
        r##"{{"version":2,"settings":{{"voxelSize":0.01}},"materials":{{"red":{{"color":"#b03030"}},"ink":{{"color":"#ffffff"}}}},
        "objects":[{{"name":"x","shape":{{"op":"paint","child":{{"op":"material","material":"red","child":{wall}}},
        "region":{{"op":"material","material":"ink","child":{{"op":"sticker","fills":[[[[-0.25,-0.25],[0.25,-0.25],[0.25,0.25],[-0.25,0.25]]]],
        "from":[0,0,2],"toward":[0,0,0.12]}}}}}}}}]}}"##
    );
    let o = build_one(&json).unwrap();
    let mut probe = o.field.probe();
    let mut gaps = Vec::new();
    for i in 0..=96 {
        for j in [-0.2f32, 0.0, 0.2] {
            let x = -0.24 + i as f32 * 0.005;
            let mut p = glam::Vec3::new(x, j, 0.5);
            for _ in 0..100 {
                let d = probe.sample(p).d;
                if d < 1e-5 {
                    break;
                }
                p.z -= d;
            }
            if probe.sample(p - glam::Vec3::Z * 0.001).m != 1 {
                gaps.push((x, j, p.z));
            }
        }
    }
    assert!(gaps.is_empty(), "not inked at {} spots: {:?}", gaps.len(), &gaps[..gaps.len().min(8)]);
}
