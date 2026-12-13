//! Collision shapes: fitted to the mesh, written as KHR_physics_rigid_bodies.

use codeto3d_core as core;
use core::collide::Shape;
use glam::{Quat, Vec3};
use serde_json::{json, Value};

fn glb_json(glb: &[u8]) -> Value {
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&glb[20..20 + len]).unwrap()
}

fn built(doc: &Value) -> Vec<core::BuiltObject> {
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let mats = core::material::Materials::from_scene(&s).unwrap();
    core::build_objects(&s, &mats).unwrap()
}

/// How far a point is outside the shape (0 or less: inside).
fn outside(shape: &Shape, p: Vec3) -> f32 {
    let seg = |center: Vec3, rotation: Quat, height: f32| {
        let q = rotation.inverse() * (p - center);
        (q, height)
    };
    match shape {
        Shape::Box { center, rotation, size } => {
            let q = rotation.inverse() * (p - *center);
            (q.abs() - *size * 0.5).max_element()
        }
        Shape::Sphere { center, radius } => p.distance(*center) - radius,
        Shape::Capsule { center, rotation, radius, height } => {
            let (q, h) = seg(*center, *rotation, *height);
            let y = q.y.clamp(-h / 2.0, h / 2.0);
            q.distance(Vec3::new(0.0, y, 0.0)) - radius
        }
        Shape::Cylinder { center, rotation, radius, height } => {
            let (q, h) = seg(*center, *rotation, *height);
            (Vec3::new(q.x, 0.0, q.z).length() - radius).max(q.y.abs() - h / 2.0)
        }
        Shape::Hull { points, triangles } | Shape::Mesh { points, triangles } => triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| points[i as usize]);
                (b - a).cross(c - a).normalize().dot(p - a)
            })
            .fold(f32::NEG_INFINITY, f32::max),
    }
}

fn holds_mesh(b: &core::BuiltObject, slack: f32) {
    let c = b.collider.as_ref().unwrap();
    let worst = b.mesh.positions.iter().map(|&p| outside(&c.shape, p.into())).fold(f32::NEG_INFINITY, f32::max);
    assert!(worst <= slack, "{}: {} pokes out by {worst}", b.name, c.shape.name());
}

#[test]
fn auto_picks_the_simple_shape_that_fits() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.01, "collision": "auto"}, "objects": [
        {"name": "crate", "shape": {"op": "box", "size": [0.6, 0.4, 0.3]}},
        {"name": "ball", "transform": {"translate": [2, 0, 0]}, "shape": {"op": "sphere", "radius": 0.25}},
        {"name": "pill", "transform": {"translate": [4, 0, 0]}, "shape": {"op": "capsule", "from": [-0.3, 0.1, 0], "to": [0.3, 0.1, 0], "radius": 0.1}},
        {"name": "can", "transform": {"translate": [6, 0, 0]}, "shape": {"op": "cylinder", "radius": 0.1, "height": 0.4}},
        {"name": "ring", "transform": {"translate": [8, 0, 0]}, "shape": {"op": "torus", "majorRadius": 0.3, "minorRadius": 0.05}},
        {"name": "turned", "transform": {"translate": [10, 0, 0]}, "shape": {"op": "transform", "rotate": [0, 0, 30], "child": {"op": "box", "size": [0.8, 0.1, 0.1]}}}
    ]});
    let b = built(&doc);
    let kind = |n: &str| b.iter().find(|o| o.name == n).unwrap().collider.as_ref().unwrap().shape.name();
    assert_eq!(kind("crate"), "box");
    assert_eq!(kind("ball"), "sphere");
    assert_eq!(kind("pill"), "capsule");
    assert_eq!(kind("can"), "cylinder");
    // A flat ring: a thin can holds it better than a hull of its outer edge? Either
    // is fine; what matters is that it is not a ball.
    assert_ne!(kind("ring"), "sphere");
    // A turned stick: a box turned with it (its main direction), not a big cube.
    let t = b.iter().find(|o| o.name == "turned").unwrap().collider.as_ref().unwrap();
    assert!(t.fill > 0.8, "{} fill {}", t.shape.name(), t.fill);
    for o in &b {
        holds_mesh(o, 1e-4);
    }
    // The crate's box is the crate.
    match &b[0].collider.as_ref().unwrap().shape {
        Shape::Box { size, .. } => assert!(size.distance(Vec3::new(0.6, 0.4, 0.3)) < 0.01, "{size}"),
        s => panic!("{s:?}"),
    }
}

#[test]
fn a_cup_gets_a_hull_and_each_kind_holds_the_mesh() {
    let cup = json!({"op": "subtract", "base": {"op": "cylinder", "radius": 0.2, "height": 0.3},
        "cuts": [{"op": "transform", "translate": [0, 0.05, 0], "child": {"op": "cylinder", "radius": 0.17, "height": 0.3}}]});
    let blob = json!({"op": "union", "smooth": 0.05, "children": [{"op": "sphere", "radius": 0.2},
        {"op": "transform", "translate": [0.25, 0.1, 0], "child": {"op": "sphere", "radius": 0.12}}]});
    for kind in ["auto", "box", "sphere", "capsule", "cylinder", "hull", "mesh"] {
        let doc = json!({"version": 2, "settings": {"voxelSize": 0.01}, "objects": [
            {"name": "cup", "shape": cup, "collision": kind},
            {"name": "blob", "transform": {"translate": [2, 0, 0]}, "shape": blob, "collision": kind}
        ]});
        let b = built(&doc);
        for o in &b {
            let c = o.collider.as_ref().unwrap();
            if kind != "auto" {
                assert_eq!(c.shape.name(), kind);
            }
            // A hull is made of mesh points, then the ones still outside are
            // added, so it sits at most a hair (0.1% of the size) inside.
            let slack = if c.shape.name() == "hull" { 0.001 } else { 1e-4 };
            if kind != "mesh" {
                holds_mesh(o, slack);
            }
        }
        if kind == "auto" {
            assert_eq!(b[0].collider.as_ref().unwrap().shape.name(), "cylinder", "a cup's outside is a can");
            assert!(b[0].collider.as_ref().unwrap().fill < 0.5, "the cup is hollow");
        }
    }
}

#[test]
fn written_as_khr_physics() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [
        {"name": "crate", "transform": {"translate": [0, 0.2, 0]}, "shape": {"op": "box", "size": [0.4, 0.4, 0.4]}, "collision": "box"},
        {"name": "ball", "transform": {"translate": [1, 0, 0], "scale": [1, 2, 1]}, "shape": {"op": "sphere", "radius": 0.2}, "collision": "sphere"},
        {"name": "rock", "transform": {"translate": [2, 0, 0]}, "shape": {"op": "sphere", "radius": 0.1}, "collision": "hull",
         "scatter": {"count": 3, "area": [-1, 2, 1, 3], "gap": 0.05}},
        {"name": "floor", "transform": {"translate": [0, -0.05, 0]}, "shape": {"op": "box", "size": [4, 0.1, 4]}, "collision": "mesh"},
        {"name": "ghost", "transform": {"translate": [3, 0, 0]}, "shape": {"op": "sphere", "radius": 0.1}}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let d = glb_json(&core::build_glb(&s).unwrap());
    let used: Vec<&str> = d["extensionsUsed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(used.contains(&"KHR_physics_rigid_bodies") && used.contains(&"KHR_implicit_shapes"), "{used:?}");
    // Physics is optional for a viewer; only the packed vertex data is required.
    assert_eq!(d["extensionsRequired"], json!(["KHR_mesh_quantization"]));
    let nodes = d["nodes"].as_array().unwrap();
    let node = |n: &str| nodes.iter().find(|x| x["name"] == n).unwrap_or_else(|| panic!("no node {n}"));
    let collider = |n: &str| node(n)["extensions"]["KHR_physics_rigid_bodies"]["collider"]["geometry"].clone();
    let shapes = d["extensions"]["KHR_implicit_shapes"]["shapes"].as_array().unwrap();
    // The crate: a box shape on a child node, no mesh drawn.
    let g = collider("crate_collider");
    assert_eq!(shapes[g["shape"].as_u64().unwrap() as usize]["type"], "box");
    assert!(node("crate_collider").get("mesh").is_none());
    let crate_children = node("crate")["children"].as_array().unwrap();
    assert!(crate_children.iter().any(|c| nodes[c.as_u64().unwrap() as usize]["name"] == "crate_collider"));
    // A ball stretched unevenly is no ball: it becomes the hull.
    let g = collider("ball_collider");
    assert_eq!(g["convexHull"], true);
    // Scattered rocks share one hull mesh.
    let rocks: Vec<u64> = nodes
        .iter()
        .filter(|n| n["name"].as_str().unwrap().starts_with("rock_") && n["name"].as_str().unwrap().ends_with("_collider"))
        .map(|n| n["extensions"]["KHR_physics_rigid_bodies"]["collider"]["geometry"]["mesh"].as_u64().unwrap())
        .collect();
    assert_eq!(rocks.len(), 3);
    assert!(rocks.iter().all(|&m| m == rocks[0]));
    // The floor: its own triangles.
    assert_eq!(collider("floor_collider")["convexHull"], false);
    // No collision asked: none written.
    assert!(nodes.iter().all(|n| n["name"] != "ghost_collider"));
}

#[test]
fn none_and_bad_names_and_skeletons() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02, "collision": "auto"}, "objects": [
        {"name": "a", "shape": {"op": "sphere", "radius": 0.2}},
        {"name": "b", "transform": {"translate": [1, 0, 0]}, "shape": {"op": "sphere", "radius": 0.2}, "collision": "none"}
    ]});
    let b = built(&doc);
    assert!(b[0].collider.is_some());
    assert!(b[1].collider.is_none());

    let doc = json!({"version": 2, "objects": [{"name": "a", "shape": {"op": "sphere", "radius": 0.2}, "collision": "cube"}]});
    // Caught when the scene is read, by the object's name.
    let e = core::parse_scene(&doc.to_string()).err().unwrap().to_string();
    assert!(e.contains("a: collision must be"), "{e}");
    let doc = json!({"version": 2, "settings": {"collision": "cube", "lods": [0.5, 0.6]}, "objects": []});
    let e = core::parse_scene(&doc.to_string()).err().unwrap().to_string();
    assert!(e.contains("settings: lods"), "{e}");
}

#[test]
fn hulls_of_basic_shapes_are_sound() {
    let shapes = [
        ("cyl", json!({"op": "cylinder", "radius": 0.15, "height": 0.4})),
        ("cone", json!({"op": "cone", "bottomRadius": 0.2, "topRadius": 0.0, "height": 0.4})),
        ("frustum", json!({"op": "cone", "bottomRadius": 0.2, "topRadius": 0.1, "height": 0.3})),
        ("disc", json!({"op": "cylinder", "radius": 0.3, "height": 0.02})),
        ("torus", json!({"op": "torus", "majorRadius": 0.2, "minorRadius": 0.04})),
        ("rbox", json!({"op": "box", "size": [0.3, 0.2, 0.4], "round": 0.05})),
        ("ball", json!({"op": "sphere", "radius": 0.15})),
    ];
    for voxel in [0.006, 0.0047, 0.01] {
        let objects: Vec<Value> = shapes
            .iter()
            .enumerate()
            .map(|(i, (n, s))| json!({"name": n, "transform": {"translate": [i as f32 * 0.8, 0.3, 0]}, "shape": s, "collision": "hull"}))
            .collect();
        let b = built(&json!({"version": 2, "settings": {"voxelSize": voxel}, "objects": objects}));
        for o in &b {
            let Some(Shape::Hull { points, triangles }) = &o.collider.as_ref().unwrap().shape.clone().into() else { panic!() };
            if let Err(e) = core::collide::hull_is_sound(points, triangles) {
                panic!("{} at voxel {voxel}: {e}", o.name);
            }
        }
    }
}

#[test]
fn inspect_says_what_the_file_holds() {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.02}, "objects": [
        {"name": "ball", "transform": {"scale": [1, 2, 1]}, "shape": {"op": "sphere", "radius": 0.2}, "collision": "sphere"},
        {"name": "plank", "transform": {"translate": [1, 0, 0], "scale": [3, 1, 1]}, "shape": {"op": "box", "size": [0.2, 0.2, 0.2]}, "collision": "box"},
        {"name": "group", "transform": {"translate": [2, 0, 0]}, "collision": "box", "children": [
            {"name": "leg", "shape": {"op": "box", "size": [0.1, 0.4, 0.1]}}
        ]}
    ]});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    let r: Value = serde_json::from_str(&core::inspect_json(&s).unwrap()).unwrap();
    let objs = r["objects"].as_array().unwrap();
    let obj = |n: &str| objs.iter().find(|o| o["path"] == n).unwrap_or_else(|| panic!("no {n}"));
    let warns = |n: &str| obj(n)["warnings"].to_string();
    // The stretched ball is written as a hull, and inspect says so.
    assert_eq!(obj("ball")["collision"]["shape"], "hull");
    assert_eq!(obj("ball")["collision"]["fitted"], "sphere");
    assert!(warns("ball").contains("became a hull"));
    // A box stretched along its own sides is still a box.
    assert_eq!(obj("plank")["collision"]["shape"], "box");
    let d = glb_json(&core::build_glb(&s).unwrap());
    let plank = d["nodes"].as_array().unwrap().iter().find(|n| n["name"] == "plank_collider").unwrap();
    assert!(plank["extensions"]["KHR_physics_rigid_bodies"]["collider"]["geometry"].get("shape").is_some());
    // Collision on a group is not silently dropped.
    assert!(warns("group").contains("no shape of its own"), "{}", warns("group"));
}
