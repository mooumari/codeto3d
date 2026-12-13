//! Helper checks for better models: real-world sizes ("a chair 4.5 m long?") and
//! left/right symmetry ("ear_l is 3 mm higher than ear_r").

use crate::bounds::Aabb;
use glam::Vec3;

/// Usual longest side (meters) of everyday things, by the word that names them.
/// Ranges are wide on purpose: the check is for clear mistakes (centimeters typed
/// as meters, a cup the size of a chair), not for taste.
const USUAL: &[(&[&str], f32, f32)] = &[
    (&["door"], 1.7, 3.2),
    (&["window"], 0.3, 4.0),
    (&["chair", "armchair"], 0.5, 1.4),
    (&["stool"], 0.3, 1.1),
    (&["table"], 0.4, 4.0),
    (&["desk"], 0.7, 2.6),
    (&["bed"], 1.3, 2.7),
    (&["sofa", "couch"], 1.0, 3.6),
    (&["bench"], 0.6, 3.5),
    (&["shelf", "bookshelf", "bookcase"], 0.3, 3.5),
    (&["cabinet", "cupboard", "wardrobe", "dresser"], 0.4, 2.7),
    (&["fridge", "refrigerator"], 0.5, 2.2),
    (&["lamp"], 0.15, 2.2),
    (&["cup", "teacup"], 0.04, 0.16),
    (&["mug"], 0.06, 0.18),
    (&["bottle"], 0.08, 0.5),
    (&["plate"], 0.1, 0.4),
    (&["bowl"], 0.06, 0.45),
    (&["fork", "spoon", "knife"], 0.09, 0.4),
    (&["book"], 0.08, 0.5),
    (&["phone", "smartphone"], 0.08, 0.22),
    (&["laptop"], 0.22, 0.5),
    (&["keyboard"], 0.25, 0.55),
    (&["monitor"], 0.25, 1.0),
    (&["tv", "television"], 0.4, 2.2),
    (&["car"], 2.5, 6.0),
    (&["truck", "lorry"], 4.5, 20.0),
    (&["bicycle", "bike"], 1.3, 2.1),
    (&["person", "human", "man", "woman"], 1.3, 2.2),
    (&["child", "kid"], 0.6, 1.7),
    (&["cat"], 0.25, 0.9),
    (&["dog"], 0.25, 1.4),
    (&["horse"], 1.6, 3.2),
    (&["tree"], 1.5, 60.0),
    (&["house"], 4.0, 40.0),
    (&["apple", "orange", "peach", "lemon"], 0.04, 0.13),
    (&["banana"], 0.1, 0.3),
    (&["pencil", "pen"], 0.08, 0.22),
    (&["key"], 0.025, 0.12),
    (&["coin"], 0.01, 0.045),
    (&["barrel"], 0.4, 1.3),
    (&["crate"], 0.2, 1.6),
    (&["toilet"], 0.5, 1.0),
    (&["sink"], 0.3, 1.3),
    (&["bathtub", "bath"], 1.3, 2.1),
    (&["guitar"], 0.8, 1.3),
    (&["piano"], 1.2, 3.0),
    (&["candle"], 0.04, 0.45),
    (&["teapot", "kettle"], 0.12, 0.4),
    (&["pan", "frypan", "skillet"], 0.2, 0.65),
    (&["hammer"], 0.2, 0.5),
    (&["screwdriver"], 0.1, 0.4),
    (&["toolbox"], 0.25, 0.9),
    (&["sword"], 0.5, 1.6),
    (&["spear"], 1.4, 3.2),
    (&["shield"], 0.3, 1.3),
    (&["umbrella"], 0.5, 1.3),
    (&["bag", "backpack"], 0.2, 0.9),
    (&["helmet"], 0.2, 0.45),
    (&["shoe", "boot", "sneaker"], 0.18, 0.45),
];

/// The word an object's name ends with, lowercased: "dining_chair_2" and
/// "diningChair2" give "chair". The last word names the thing ("chair_leg" is a
/// leg, not a chair).
fn last_word(name: &str) -> String {
    words(name).pop().unwrap_or_default()
}

/// The words of a name, lowercased ("diningChair2" -> ["dining", "chair"]). A run
/// of capitals is one word ("LEDLamp" -> ["led", "lamp"], "TVStand" -> ["tv", "stand"]).
fn words(name: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    let chars: Vec<char> = name.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_alphabetic() {
            let next_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
            let prev_upper = i > 0 && chars[i - 1].is_ascii_uppercase();
            if ch.is_ascii_uppercase() && !cur.is_empty() && (prev_lower || (prev_upper && next_lower)) {
                words.push(std::mem::take(&mut cur));
            }
            cur.push(ch.to_ascii_lowercase());
            prev_lower = ch.is_ascii_lowercase();
        } else {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// Whether a name says there are many of a thing ("sparks", "coals_glow",
/// "roof_planks", "piano_keys"): a word of it in the plural. Such an object is
/// many pieces on purpose.
pub fn plural_name(name: &str) -> bool {
    const NOT: &[&str] = &["lens", "bellows", "chassis", "canvas", "atlas", "harness", "mattress", "cutlass", "species", "series", "news", "gas"];
    words(name).iter().any(|w| {
        let not_plural = ["ss", "us", "is"].iter().any(|e| w.ends_with(e)) || (w.ends_with("ys") && !["eys", "ays", "oys"].iter().any(|e| w.ends_with(e)));
        w.len() >= 4 && w.ends_with('s') && !not_plural && !NOT.contains(&w.as_str())
    })
}

/// What `name` is (by its last word, as written there) and that thing's usual
/// longest side.
pub fn usual_size(name: &str) -> Option<(&'static str, f32, f32)> {
    let w = last_word(name);
    // No plurals: "chairs" is usually a group of many.
    USUAL.iter().find_map(|(words, lo, hi)| words.iter().find(|&&x| x == w).map(|x| (*x, *lo, *hi)))
}

/// Words that are also colors: "maple_leaves_orange" is orange leaves, not an
/// orange. Only a name of that one word is the fruit.
const COLORS: &[&str] = &["orange", "peach", "lemon"];

/// Other meanings of a thing's word, told by words elsewhere in the scene: a
/// "fork" on a motorcycle holds the front wheel, a camera's "bed" carries the
/// lens, a piano's "plate" is its iron frame.
const OTHER_MEANINGS: &[(&str, &[&str])] = &[
    ("fork", &["wheel", "tire", "tyre", "handlebar", "handlebars", "spoke", "spokes", "motorcycle", "motorbike", "bike", "bicycle", "forklift"]),
    ("bed", &["camera", "lens", "bellows", "lathe", "printer", "truck", "trailer", "rail", "rails", "river", "flower", "flowers", "garden"]),
    ("plate", &["piano", "armor", "armour", "rivet", "rivets", "boiler", "hull", "license", "licence", "strings"]),
    ("keyboard", &["piano", "organ", "harpsichord"]),
    ("key", &["piano", "organ", "keyboard", "lock"]),
];

/// Names of groups that hold whole things (a chair in a "kitchen" is a chair,
/// not a part of the kitchen).
const HOLDERS: &[&str] = &[
    "scene", "world", "level", "room", "kitchen", "bedroom", "bathroom", "living", "dining", "office", "interior", "house", "home", "set", "group",
    "props", "prop", "furniture", "decor", "table", "shop", "store", "stall", "street", "garden", "yard", "shelf", "items", "things", "objects",
];

/// How a name is read in its place: the thing itself, a part of something
/// bigger (a camera's "bed"), or not that thing at all (a color, a fork
/// on a motorcycle).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    Whole,
    Part,
    NotIt,
}

/// How `name` is read, given its parents' names (outermost first) and the
/// words of every object name in the scene.
pub fn reading(name: &str, parents: &[&str], scene_words: &std::collections::BTreeSet<String>) -> Reading {
    let Some((thing, _, _)) = usual_size(name) else { return Reading::NotIt };
    if COLORS.contains(&thing) && words(name).len() > 1 {
        return Reading::NotIt;
    }
    let own = words(name);
    if let Some((_, hints)) = OTHER_MEANINGS.iter().find(|(w, _)| *w == thing) {
        if hints.iter().any(|h| scene_words.contains(*h) && !own.iter().any(|o| o == h)) {
            return Reading::NotIt;
        }
    }
    // Under a parent that is a thing of its own (not a room or a set, and not
    // another of the same), the name is one of its parts.
    let part = parents.iter().any(|p| {
        let w = last_word(p);
        let plural = format!("{thing}s");
        !w.is_empty() && !HOLDERS.contains(&w.as_str()) && !words(p).iter().any(|x| x == thing || *x == plural)
    });
    if part { Reading::Part } else { Reading::Whole }
}

/// Every word of every name, lowercased.
pub fn name_words<'a>(names: impl IntoIterator<Item = &'a str>) -> std::collections::BTreeSet<String> {
    names.into_iter().flat_map(words).collect()
}

/// A warning when something named like an everyday thing is a strange size.
/// `longest` is its longest side in meters, measured along its own axes.
pub fn size_warning(name: &str, longest: f32) -> Option<(&'static str, f32, f32, String)> {
    size_warning_as(name, longest, Reading::Whole)
}

/// `size_warning`, for a name read as `how`: a part of something bigger is
/// only warned about for clear unit mistakes (centimeters typed as meters).
pub fn size_warning_as(name: &str, longest: f32, how: Reading) -> Option<(&'static str, f32, f32, String)> {
    if how == Reading::NotIt {
        return None;
    }
    let (thing, lo, hi) = usual_size(name)?;
    // Within a tenth of the usual sizes is no news (a coin 4.6 cm across a
    // usual 1 to 4.5 cm was said to be 4.5 cm, which looked in range).
    if !(longest > 0.0) || (longest >= lo / 1.1 && longest <= hi * 1.1) {
        return None;
    }
    let fits = |f: f32| (lo..=hi).contains(&(longest * f));
    let hint = if fits(0.01) {
        " It is about 100 times too big: were centimeters typed as meters?"
    } else if fits(0.001) {
        " It is about 1000 times too big: were millimeters typed as meters?"
    } else if fits(100.0) {
        " It is about 100 times too small: were meters divided by 100?"
    } else if fits(1000.0) {
        " It is about 1000 times too small: were meters divided by 1000?"
    } else {
        ""
    };
    // A name of more words ("car_door", "street_lamp", "bird_house") is often a
    // part or a kind with its own size: only centimeters or millimeters typed as
    // meters are worth a word (a small kind, like a bird house, is common).
    if (words(name).len() > 1 || how == Reading::Part) && !hint.contains("too big") {
        return None;
    }
    let shown = if thing == "tv" { "TV" } else { thing };
    let a = if shown.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" };
    let msg = format!(
        "size: {a} {shown} is usually {} to {} across its longest side, but this one is {}.{hint} Sizes are in meters. If it is meant (a toy, a giant), ignore this, or name it differently",
        crate::spatial::fmt_len(lo),
        crate::spatial::fmt_len(hi),
        crate::spatial::fmt_len(longest)
    );
    Some((thing, lo, hi, msg))
}

/// Which side a part name is on, and a key shared by its other side: "ear_l",
/// "ear.L", "earLeft", "left_ear" and "l_ear" are all ("ear", Left). A number at
/// the end stays in the key ("hand.L.001", "claw_l_1", "fin_L1": "hand#001"...).
pub fn side_of(name: &str) -> Option<(String, bool)> {
    // Take off a number at the end (and the separator before it).
    let stem_len = name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (stem, num) = name.split_at(stem_len);
    let stem = if num.is_empty() { stem } else { stem.trim_end_matches(['_', '.', '-', ' ']) };
    if stem.is_empty() {
        return None;
    }
    let key = |rest: &str| {
        let base: String = rest.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        if num.is_empty() { base } else { format!("{base}#{num}") }
    };
    let lower = stem.to_ascii_lowercase();
    for (tag, left) in [("left", true), ("right", false)] {
        if let Some(rest) = lower.strip_suffix(tag).filter(|r| !r.is_empty()) {
            return Some((key(rest), left));
        }
        if let Some(rest) = lower.strip_prefix(tag).filter(|r| !r.is_empty()) {
            return Some((key(rest), left));
        }
    }
    for (tag, left) in [('l', true), ('r', false)] {
        // A one-letter side needs a separator ("ear_l", "ear.L") or a capital
        // after a small letter ("earL"), so "bowl" and "car" are not sides.
        let b = stem.as_bytes();
        if b.len() >= 3 {
            let last = b[b.len() - 1] as char;
            let before = b[b.len() - 2] as char;
            if last.to_ascii_lowercase() == tag && (matches!(before, '_' | '.' | '-') || (last.is_ascii_uppercase() && before.is_ascii_lowercase())) {
                return Some((key(&lower[..lower.len() - 1]), left));
            }
            let first = b[0] as char;
            if first.to_ascii_lowercase() == tag && matches!(b[1] as char, '_' | '.' | '-') {
                return Some((key(&lower[1..]), left));
            }
        }
    }
    None
}

/// The clear left/right pairs among `parts` (one of each side by one key), as
/// index pairs (left, right).
pub fn pairs(parts: &[(String, Aabb)]) -> Vec<(usize, usize)> {
    use std::collections::BTreeMap;
    let mut sides: BTreeMap<String, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    for (i, (n, b)) in parts.iter().enumerate() {
        if b.is_empty() {
            continue;
        }
        if let Some((key, left)) = side_of(n) {
            let e = sides.entry(key).or_default();
            if left { e.0.push(i) } else { e.1.push(i) }
        }
    }
    sides.values().filter(|(l, r)| l.len() == 1 && r.len() == 1).map(|(l, r)| (l[0], r[0])).collect()
}

/// Where the middle of `parts` is along x: x = 0 (where models are usually built
/// around), `other` (the middle by the mesh), or where the named pairs agree (the
/// middle of their middles, with two pairs or more), whichever leaves the pairs
/// most even.
pub fn pair_middle(parts: &[(String, Aabb)], other: Option<f32>) -> f32 {
    let ps = pairs(parts);
    let mids: Vec<f32> = ps.iter().map(|&(l, r)| (parts[l].1.center().x + parts[r].1.center().x) * 0.5).collect();
    let mut cands = vec![0.0f32];
    cands.extend(other);
    if mids.len() >= 2 {
        let mut m = mids.clone();
        m.sort_by(f32::total_cmp);
        cands.push(m[m.len() / 2]);
    }
    let worst = |c: f32| mids.iter().map(|m| (m - c).abs()).fold(0.0f32, f32::max);
    // Ties keep the earlier (x = 0 first).
    cands.iter().copied().fold((f32::INFINITY, 0.0), |best, c| if worst(c) < best.0 - 1e-6 { (worst(c), c) } else { best }).1
}

/// Left/right part pairs that are not mirror images of each other across the
/// plane x = `mid` (object space): one higher, further forward, further out, or
/// bigger. `parts` are (name, object-space bounds); `tol` is the smallest
/// difference worth saying.
pub fn pair_differences(parts: &[(String, Aabb)], mid: f32, tol: f32) -> Vec<String> {
    let mid_s = if mid.abs() < 1e-6 { "0".to_string() } else { crate::spatial::fmt_len(mid) };
    let mut out = Vec::new();
    for (l, r) in pairs(parts) {
        let ((ln, lb), (rn, rb)) = (&parts[l], &parts[r]);
        let (lc, rc) = (lb.center(), rb.center());
        let (ls, rs) = (lb.size(), rb.size());
        let t = tol.max(ls.max(rs).max_element() * 0.01);
        // Not mirror copies of each other (two trees grown apart, one 15%
        // taller): where each one stands is no mistake either. Only a pair
        // about the same size is compared.
        // (A mirror copy is the same size to a few percent; more is a pose or
        // a different build: cranks set 90° apart, a door open on one side.)
        let unlike = (0..3).map(|k| (ls[k] - rs[k]).abs() / ls[k].max(rs[k]).max(1e-6)).fold(0.0f32, f32::max);
        if unlike > 0.03 && (0..3).any(|k| (ls[k] - rs[k]).abs() > t) {
            continue;
        }
        // Only a pair that is nearly mirrored but off by a little: one moved by
        // more than a quarter of its own size (a pair set front and back, one
        // weight hung lower) is placed that way on purpose.
        let (lx, rx) = (lc.x - mid, rc.x - mid);
        let big = ls.max(rs).max_element() * 0.25;
        if (lc.y - rc.y).abs() > big || (lc.z - rc.z).abs() > big || (lx.abs() - rx.abs()).abs() > big {
            continue;
        }
        // Both on one side of the middle: a copy that was not mirrored.
        if lx * rx > 0.0 && lx.abs() > t && rx.abs() > t {
            out.push(format!(
                "{ln} and {rn} are both on the same side of the middle (x = {mid_s}): was one copied without mirroring?"
            ));
            continue;
        }
        let mut says = Vec::new();
        let more = |d: f32, yes: &str, no: &str| if d > 0.0 { yes.to_string() } else { no.to_string() };
        let dy = lc.y - rc.y;
        if dy.abs() > t {
            says.push(format!("{} {}", crate::spatial::fmt_len(dy.abs()), more(dy, "higher", "lower")));
        }
        let dz = lc.z - rc.z;
        if dz.abs() > t {
            says.push(format!("{} further {} (z)", crate::spatial::fmt_len(dz.abs()), more(dz, "forward", "back")));
        }
        let dx = lx.abs() - rx.abs();
        if dx.abs() > t {
            says.push(format!("{} {} the middle (x = {mid_s})", crate::spatial::fmt_len(dx.abs()), more(dx, "further from", "closer to")));
        }
        for (k, (big, small)) in [(0, ("wider", "narrower")), (1, ("taller", "shorter")), (2, ("deeper", "shallower"))] {
            let d = ls[k] - rs[k];
            if d.abs() > t {
                says.push(format!("{} {}", crate::spatial::fmt_len(d.abs()), more(d, big, small)));
            }
        }
        if !says.is_empty() {
            out.push(format!("{ln} is {} than {rn}", says.join(", ")));
        }
    }
    out
}

/// About `n` points spread evenly over a mesh's surface (by area), the same every
/// time.
pub fn surface_points(positions: &[[f32; 3]], indices: &[u32], n: usize) -> Vec<Vec3> {
    let tri = |t: &[u32]| t.iter().map(|&i| Vec3::from(positions[i as usize])).collect::<Vec<_>>();
    let area = |v: &[Vec3]| (v[1] - v[0]).cross(v[2] - v[0]).length() * 0.5;
    let total: f32 = indices.chunks_exact(3).map(|t| area(&tri(t))).sum();
    if !(total > 0.0) {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(n + 8);
    let mut owed = 0.0f32;
    let mut k = 0u32;
    for t in indices.chunks_exact(3) {
        let v = tri(t);
        owed += area(&v) / total * n as f32;
        while owed >= 1.0 {
            owed -= 1.0;
            // A fixed low-discrepancy spot inside the triangle.
            k += 1;
            let (mut u, mut w) = ((k as f32 * 0.618_034).fract(), (k as f32 * 0.754_877_7).fract());
            if u + w > 1.0 {
                (u, w) = (1.0 - u, 1.0 - w);
            }
            out.push(v[0] + (v[1] - v[0]) * u + (v[2] - v[0]) * w);
        }
    }
    out
}

/// How mirror-same an object is across x = `mid`: the share of mesh points whose
/// mirror image lies on the surface (within `tol`), and the points that stick out
/// further than their mirror image (with by how much).
pub fn mirror_match(points: &[Vec3], dist: &(dyn Fn(Vec3) -> f32 + Sync), mid: f32, tol: f32) -> (f32, Vec<(Vec3, f32)>) {
    if points.is_empty() {
        return (1.0, Vec::new());
    }
    let off: Vec<f32> = crate::par::par_map(points, |p| dist(Vec3::new(2.0 * mid - p.x, p.y, p.z)));
    let same = off.iter().filter(|&&d| d.abs() <= tol).count();
    // Only spots that stick out further than their mirror image (whose image
    // lands outside): a bump shows where it is, not also where it is missing.
    let bad = points.iter().zip(&off).filter(|(_, &d)| d > tol * 2.0).map(|(&p, &d)| (p, d)).collect();
    (same as f32 / points.len() as f32, bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_sides() {
        assert_eq!(last_word("dining_chair_2"), "chair");
        assert_eq!(last_word("diningChair2"), "chair");
        assert_eq!(usual_size("chair_leg"), None);
        assert_eq!(usual_size("BigMug").unwrap().0, "mug");
        assert_eq!(usual_size("chairs"), None);
        assert_eq!(last_word("LEDLamp"), "lamp");
        assert_eq!(words("TVStand"), ["tv", "stand"]);
        assert_eq!(side_of("ear_l"), Some(("ear".into(), true)));
        assert_eq!(side_of("ear.R"), Some(("ear".into(), false)));
        assert_eq!(side_of("earL"), Some(("ear".into(), true)));
        assert_eq!(side_of("left_ear"), Some(("ear".into(), true)));
        assert_eq!(side_of("r_ear"), Some(("ear".into(), false)));
        assert_eq!(side_of("right_ear"), side_of("ear_r"));
        assert_eq!(side_of("hand.L.001"), Some(("hand#001".into(), true)));
        assert_eq!(side_of("claw_r_1"), Some(("claw#1".into(), false)));
        assert_eq!(side_of("fin_L1"), Some(("fin#1".into(), true)));
        assert_eq!(side_of("leg2"), None);
        assert_eq!(side_of("bowl"), None);
        assert_eq!(side_of("car"), None);
    }

    #[test]
    fn sizes() {
        assert!(size_warning("chair", 0.9).is_none());
        let w = size_warning("chair", 90.0).unwrap().3;
        assert!(w.contains("centimeters"), "{w}");
        assert!(size_warning("door", 0.5).is_some());
        assert!(size_warning("thing", 99.0).is_none());
        // Two-word names: only clear unit mistakes.
        assert!(size_warning("car_door", 1.2).is_none());
        assert!(size_warning("hot_dog", 0.2).is_none());
        assert!(size_warning("bird_house", 0.3).is_none());
        assert!(size_warning("car_door", 200.0).is_some());
        // The hint whenever a unit fits, even for wide ranges.
        assert!(size_warning("tree", 3000.0).unwrap().3.contains("centimeters"));
        assert!(size_warning("lamp", 1700.0).unwrap().3.contains("millimeters"));
        assert!(size_warning("orange", 0.5).unwrap().3.starts_with("size: an orange"));
    }

    #[test]
    fn sizes_in_context() {
        let w = |names: &[&str]| name_words(names.iter().copied());
        // A camera's bed and a piano's plate are parts, not a bed and a plate.
        assert_eq!(reading("bed", &["camera"], &w(&["camera", "bed", "lens"])), Reading::NotIt);
        assert_eq!(reading("plate", &["piano"], &w(&["piano", "plate"])), Reading::NotIt);
        assert!(size_warning_as("bed", 0.354, reading("bed", &["camera"], &w(&["camera", "bed"]))).is_none());
        // Under a parent that is a thing of its own: a part.
        assert_eq!(reading("backpack", &["mech"], &w(&["mech", "backpack"])), Reading::Part);
        assert!(size_warning_as("backpack", 1.66, Reading::Part).is_none());
        // ... but centimeters typed as meters still show.
        assert!(size_warning_as("backpack", 50.0, Reading::Part).is_some());
        // A fork on a motorcycle, even at the top level.
        assert_eq!(reading("fork", &[], &w(&["fork", "front_wheel", "frame"])), Reading::NotIt);
        // A color: orange leaves are not an orange, at any size.
        assert_eq!(reading("maple_leaves_orange", &["maple"], &w(&["maple", "maple_leaves_orange"])), Reading::NotIt);
        assert!(size_warning_as("maple_leaves_orange", 5.83, Reading::NotIt).is_none());
        // Whole things are still checked: a chair in a kitchen, a lone bed.
        assert_eq!(reading("chair", &["kitchen"], &w(&["kitchen", "chair", "table"])), Reading::Whole);
        assert_eq!(reading("bed", &[], &w(&["bed", "pillow"])), Reading::Whole);
        assert!(size_warning_as("bed", 0.35, Reading::Whole).is_some());
        assert_eq!(reading("dining_chair", &["dining_chair_set"], &w(&[])), Reading::Whole);
        assert_eq!(reading("orange", &[], &w(&["orange", "bowl"])), Reading::Whole);
        assert_eq!(reading("chair_2", &["chairs"], &w(&[])), Reading::Whole);
    }

    #[test]
    fn pairs() {
        let b = |c: [f32; 3], s: f32| Aabb::new(Vec3::from(c) - s, Vec3::from(c) + s);
        let parts = vec![("ear_l".to_string(), b([0.1, 1.003, 0.0], 0.02)), ("ear_r".to_string(), b([-0.1, 1.0, 0.0], 0.02)), ("eye_l".to_string(), b([0.03, 0.9, 0.1], 0.01)), ("eye_r".to_string(), b([-0.03, 0.9, 0.1], 0.01))];
        let d = pair_differences(&parts, 0.0, 0.001);
        assert_eq!(d.len(), 1, "{d:?}");
        assert!(d[0].starts_with("ear_l is 3 mm higher than ear_r"), "{d:?}");
        // Both on one side: a copy not mirrored.
        let parts = vec![("ear_l".to_string(), b([0.1, 1.0, 0.0], 0.02)), ("ear_r".to_string(), b([0.1, 1.0, 0.0], 0.02))];
        assert!(pair_differences(&parts, 0.0, 0.001)[0].contains("same side"));
        // Built around x = 1: the pairs agree on the middle.
        let parts = vec![("ear_l".to_string(), b([1.1, 1.0, 0.0], 0.02)), ("ear_r".to_string(), b([0.9, 1.0, 0.0], 0.02)), ("leg_l".to_string(), b([1.2, 0.3, 0.0], 0.05)), ("leg_r".to_string(), b([0.8, 0.3, 0.0], 0.05))];
        assert_eq!(pair_middle(&parts, Some(1.3)), 1.0);
        assert!(pair_differences(&parts, 1.0, 0.001).is_empty());
        // Not mirror copies (one tree 15% taller, on higher ground): nothing to say.
        let bb = |c: [f32; 3], s: [f32; 3]| Aabb::new(Vec3::from(c) - Vec3::from(s), Vec3::from(c) + Vec3::from(s));
        let parts = vec![("tree_l".to_string(), bb([-7.6, 3.2, -6.9], [2.0, 3.1, 1.9])), ("tree_r".to_string(), bb([7.9, 3.7, -7.8], [2.3, 3.7, 2.2]))];
        assert!(pair_differences(&parts, 0.0, 0.001).is_empty());
        // The same size but standing a little apart: still said.
        let parts = vec![("tree_l".to_string(), bb([-7.6, 3.2, -6.9], [2.0, 3.1, 1.9])), ("tree_r".to_string(), bb([7.9, 3.7, -7.8], [2.0, 3.1, 1.9]))];
        assert_eq!(pair_differences(&parts, 0.0, 0.001).len(), 1);
        // Meant to differ: a locomotive's motion with the cranks 90° apart
        // (28 cm forward, 7 cm taller, 56 cm shallower).
        let parts = vec![("motion_l".to_string(), bb([0.893, 1.992, 1.768], [0.245, 0.657, 3.057])), ("motion_r".to_string(), bb([-0.892, 2.029, 1.487], [0.245, 0.621, 3.339]))];
        assert!(pair_differences(&parts, 0.0, 0.001).is_empty());
        // A pair set front and back (mirrored in z), and one hung much lower.
        let parts = vec![("lamp_l".to_string(), b([0.3, 1.0, 1.0], 0.05)), ("lamp_r".to_string(), b([0.3, 1.0, -1.0], 0.05))];
        assert!(pair_differences(&parts, 0.0, 0.001).is_empty());
        let parts = vec![("weight_l".to_string(), bb([0.1, 0.5, 0.0], [0.03, 0.1, 0.03])), ("weight_r".to_string(), bb([-0.1, 0.4, 0.0], [0.03, 0.1, 0.03]))];
        assert!(pair_differences(&parts, 0.0, 0.001).is_empty());
    }
}
