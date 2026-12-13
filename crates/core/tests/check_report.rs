//! The whole-scene check's report: what counts as meant, held or floating,
//! and how many overlaps with one object are said.

use codeto3d_core as core;
use serde_json::{json, Value};

fn check(objects: Vec<Value>) -> Value {
    let doc = json!({"version": 2, "settings": {"voxelSize": 0.005}, "objects": objects});
    let s = core::parse_scene(&doc.to_string()).unwrap();
    serde_json::from_str(&core::check_json(&s, None, None).unwrap()).unwrap()
}

fn bx(name: &str, size: [f32; 3], at: [f32; 3]) -> Value {
    json!({"name": name, "transform": {"translate": at}, "shape": {"op": "box", "size": size}})
}

#[test]
fn a_thing_a_hair_under_what_holds_it_is_held_not_floating() {
    // A post, an arm off it, a weight 3 mm under the arm: held, not floating.
    // One 3 cm under it floats.
    let r = check(vec![
        bx("post", [0.05, 2.0, 0.05], [0.0, 1.0, 0.0]),
        bx("arm", [0.6, 0.04, 0.04], [0.3, 1.9, 0.0]),
        bx("weight", [0.06, 0.1, 0.06], [0.5, 1.9 - 0.02 - 0.003 - 0.05, 0.0]),
        bx("far", [0.06, 0.1, 0.06], [0.2, 1.9 - 0.02 - 0.03 - 0.05, 0.0]),
    ]);
    let floating: Vec<&str> = r["floating"].as_array().unwrap().iter().map(|f| f["object"].as_str().unwrap()).collect();
    assert_eq!(floating, vec!["far"], "{}", r["summary"]);
    let held = r["nearlyHeld"].as_array().unwrap();
    assert_eq!(held.len(), 1, "{}", r["summary"]);
    assert_eq!(held[0]["object"], "weight");
    assert_eq!(held[0]["by"], "arm");
}

#[test]
fn many_overlaps_with_one_object_are_said_in_one_line() {
    // Three beams set into a wall (and one into the floor) without setInto.
    let r = check(vec![
        bx("wall", [0.2, 2.0, 3.0], [0.0, 1.0, 0.0]),
        bx("beam_1", [1.0, 0.1, 0.1], [0.5, 1.5, -1.0]),
        bx("beam_2", [1.0, 0.1, 0.1], [0.5, 1.5, 0.0]),
        bx("beam_3", [1.0, 0.1, 0.1], [0.5, 1.5, 1.0]),
        bx("post", [0.1, 1.5, 0.1], [0.9, 0.75, 1.0]),
    ]);
    assert_eq!(r["overlaps"].as_array().unwrap().len(), 4, "{}", r["summary"]);
    let text: Vec<&str> = r["summary"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    let line = text.iter().find(|l| l.starts_with("- wall overlaps 3 things")).unwrap_or_else(|| panic!("{text:#?}"));
    // All the scene's beam_N copies: said as their pattern.
    assert!(line.contains(r#".setInto("beam_*") on wall"#), "{line}");
    // The other one on its own line.
    assert!(text.iter().any(|l| l.starts_with("- beam_3 and post overlap")), "{text:#?}");
}

#[test]
fn a_thin_overlap_in_a_big_box_has_a_size() {
    // A thin rod through a big slab: the overlap is told by its real size, not
    // "0 mm x 0 mm x 0 mm".
    let r = check(vec![
        bx("slab", [3.0, 0.4, 3.0], [0.0, 1.0, 0.0]),
        json!({"name": "rod", "shape": {"op": "capsule", "from": [-1.4, 1.1, 0], "to": [1.4, 1.1, 0.1], "radius": 0.004}}),
    ]);
    let o = &r["overlaps"][0];
    let size: Vec<f64> = o["region"]["size"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert!(size[0] > 1.0, "{}", r["summary"]);
}

#[test]
fn set_into_a_name_means_the_one_in_the_same_group() {
    // Two jars side by side, each a group of a glass and its content set into
    // "glass". The first jar's content (sticking out of its glass) comes 5 mm
    // from the second jar's glass: a near miss, not "set into on purpose".
    let jar = |name: &str, x: f32, content_x: f32| {
        let mut content = bx("content", [0.06, 0.06, 0.06], [content_x, 0.0, 0.0]);
        content["setInto"] = json!(["glass"]);
        json!({"name": name, "transform": {"translate": [x, 0.5, 0.0]}, "children": [bx("glass", [0.1, 0.1, 0.1], [0.0, 0.0, 0.0]), content]})
    };
    let r = check(vec![jar("jar1", 0.0, 0.035), jar("jar2", 0.12, 0.0)]);
    let text = r["summary"].to_string();
    assert!(!text.contains("jar1/content and jar2/glass are set into each other"), "{text}");
    assert!(text.contains("jar1/content") && text.contains("jar2/glass") && text.contains("almost touch"), "{text}");
    // Its own glass it is set into on purpose.
    let meant: Vec<String> = r["setInto"].as_array().unwrap().iter().map(|v| format!("{} {}", v["a"], v["b"])).collect();
    assert!(meant.iter().any(|m| m.contains("jar1/glass") && m.contains("jar1/content")), "{meant:?}");
}

#[test]
fn a_check_again_is_the_same_from_kept_pairs() {
    // A random spot, so nothing is kept from an earlier run.
    let x = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos() / 100 % 100_000) as f32 * 1e-5;
    let objs = || {
        vec![
            bx("table", [1.0, 0.05, 0.6], [x, 0.75, 0.0]),
            bx("cup", [0.08, 0.1, 0.08], [x + 0.2, 0.825, 0.0]),
            bx("plate", [0.2, 0.02, 0.2], [x - 0.2, 0.79, 0.0]),
            bx("leg", [0.05, 0.75, 0.05], [x, 0.37, 0.0]),
        ]
    };
    let first = check(objs());
    let second = check(objs());
    assert_eq!(first, second);
}

#[test]
fn a_wall_with_many_things_in_it_is_one_short_line() {
    // 40 pegs in a wall, plus one real problem (a box floating): the wall's
    // line names a few pegs and a count, not all 40 with their sizes.
    let mut objects = vec![bx("wall", [0.2, 2.0, 8.0], [0.0, 1.0, 0.0])];
    for k in 0..40 {
        objects.push(bx(&format!("peg_{k}"), [0.6, 0.05, 0.05], [0.2, 0.5 + (k % 4) as f32 * 0.4, -3.9 + (k / 4) as f32 * 0.8]));
    }
    objects.push(bx("crate", [0.3, 0.3, 0.3], [2.0, 1.0, 0.0]));
    let r = check(objects);
    let text: Vec<&str> = r["summary"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    // (Pegs right through the wall look built in: said after the real
    // problems, as one short line.)
    let line = text.iter().find(|l| l.starts_with("- wall: 40 things go into or through it")).unwrap_or_else(|| panic!("{text:#?}"));
    assert!(line.len() < 700, "{} characters: {line}", line.len());
    assert!(line.contains(r#".setInto("peg_*") on wall"#), "{line}");
    // The full call, for copying.
    assert_eq!(r["setIntoCalls"][0]["object"], "wall");
    assert_eq!(r["setIntoCalls"][0]["setInto"], json!(["peg_*"]));
    // The real problem is still said.
    assert!(text.iter().any(|l| l.starts_with("- crate touches nothing")), "{text:#?}");
}

#[test]
fn some_pegs_alone_are_named_not_their_pattern() {
    // Only two of the three pegs are in the wall: setInto("peg_*") would also
    // mark the third one, so the call names the two.
    let r = check(vec![
        bx("wall", [0.2, 2.0, 3.0], [0.0, 1.0, 0.0]),
        bx("peg_1", [1.0, 0.1, 0.1], [0.5, 1.5, -1.0]),
        bx("peg_2", [1.0, 0.1, 0.1], [0.5, 1.5, 0.0]),
        bx("beam", [1.0, 0.1, 0.1], [0.5, 1.5, 1.0]),
        bx("peg_3", [0.1, 0.1, 0.1], [3.0, 0.05, 0.0]),
    ]);
    let text: Vec<&str> = r["summary"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    let line = text.iter().find(|l| l.starts_with("- wall overlaps 3 things")).unwrap_or_else(|| panic!("{text:#?}"));
    assert!(line.contains(r#".setInto("peg_1", "peg_2", "beam") on wall"#), "{line}");
}

#[test]
fn copies_alike_are_said_once() {
    let lines: Vec<String> = (1..=28)
        .map(|k| format!("king_{k} touches nothing: it floats 2.9 cm above facade (drop it 2.9 cm to rest on it)"))
        .chain(["lamp touches nothing: it floats 1 m above the ground".to_string()])
        .collect();
    let out = core::check::grouped_copies(&lines);
    assert_eq!(
        out,
        vec![
            "king_* (28 copies: king_1 to king_28) touches nothing: it floats 2.9 cm above facade (drop it 2.9 cm to rest on it)".to_string(),
            "lamp touches nothing: it floats 1 m above the ground".to_string(),
        ]
    );
    // Two alike stay as they are.
    let two = vec!["a_1 floats".to_string(), "a_2 floats".to_string()];
    assert_eq!(core::check::grouped_copies(&two), two);
}

#[test]
fn only_some_parts_of_the_report() {
    let r = check(vec![
        bx("wall", [0.2, 2.0, 3.0], [0.0, 1.0, 0.0]),
        bx("beam", [1.0, 0.1, 0.1], [0.5, 1.5, 0.0]),
        bx("crate", [0.3, 0.3, 0.3], [2.0, 1.0, 0.0]),
    ]);
    let only = core::check::summary_only(&r, "floating").unwrap();
    assert_eq!(only[0], r["summary"][0].as_str().unwrap());
    assert_eq!(only[1], "floating:");
    assert!(only[2].starts_with("- crate touches nothing"), "{only:#?}");
    assert_eq!(only.len(), 3, "{only:#?}");
    let problems = core::check::summary_only(&r, "problems").unwrap();
    assert!(problems.contains(&"overlaps:".to_string()) && problems.contains(&"floating:".to_string()), "{problems:#?}");
    assert_eq!(core::check::summary_only(&r, "below").unwrap()[1], "nothing of that kind (below)");
    let e = core::check::summary_only(&r, "floaty").unwrap_err();
    assert!(e.contains("floaty") && e.contains("floating"), "{e}");
}
