//! Placing steps kept one by one.
//!
//! Each placing step (an object's `place` steps, a layer of objects dropped
//! together) and each scatter is kept on disk on its own, under a key made from
//! what it moves: the moving object's own shape, settings and where it starts,
//! and the step's options. What it was placed against is checked when it is
//! loaded: while working it out, every question asked of the other shapes is
//! noted as a box in space (a shape outside every such box gives no answer that
//! could change anything, so it cannot matter). The kept result is used only
//! when every shape that reaches into those boxes, and every shape it named, is
//! the same as then, and where it was. So an edit far away (a sticker on a body
//! across the scene) keeps it; an edit near it, or to what it stands on, works
//! it out again. Steps run in their usual order, each from where the earlier
//! ones put things, so a step after a changed one sees the change.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use glam::Vec3;

use crate::bounds::Aabb;
use crate::ir::{Object, Scene};
use crate::place::get;
use crate::spatial::Body;

/// A fingerprint of some inputs.
pub(crate) type Sig = u128;

/// The fingerprint of `parts` (in order).
pub(crate) fn sig(parts: &[&[u8]]) -> Sig {
    let one = |salt: u8| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        salt.hash(&mut h);
        for p in parts {
            p.hash(&mut h);
        }
        h.finish()
    };
    ((one(1) as u128) << 64) | one(2) as u128
}

/// What shapes draw from the scene besides their own object: the scene's
/// settings, and each shared shape and picture by what it holds (not the
/// materials: a color never moves anything). An object's fingerprint takes
/// only the shared shapes and pictures it uses, so an edit to a shared rock
/// keeps what only stands near other rocks.
pub(crate) struct Shared {
    pub(crate) sig: Sig,
    /// Per shared shape and per picture (by its id): a fingerprint of what it
    /// holds (a shape: None when missing or it refers to itself).
    defs: HashMap<String, Option<String>>,
    images: HashMap<String, String>,
}

pub(crate) fn shared(scene: &Scene) -> Shared {
    let b = serde_json::to_vec(&(scene.version, &scene.settings)).unwrap_or_default();
    let images: HashMap<String, String> = scene.images.iter().map(|(id, img)| (id.clone(), format!("image:{:032x}", sig(&[img.as_bytes()])))).collect();
    let mut defs = HashMap::new();
    for name in scene.defs.keys() {
        def_text(scene, name, &mut defs, &images);
    }
    Shared { sig: sig(&[&b]), defs, images }
}

/// A shared shape's fingerprint, by what it holds (worked out once).
fn def_text(scene: &Scene, name: &str, defs: &mut HashMap<String, Option<String>>, images: &HashMap<String, String>) -> Option<String> {
    if let Some(d) = defs.get(name) {
        return d.clone();
    }
    // Being worked out: a shape that refers to itself gets None.
    defs.insert(name.to_string(), None);
    let mut v = serde_json::to_value(scene.defs.get(name)?).ok()?;
    let ok = resolve(&mut v, &mut |d| def_text(scene, d, defs, images), images);
    let d = ok.then(|| format!("def:{:032x}", sig(&[&serde_json::to_vec(&v).unwrap_or_default()])));
    defs.insert(name.to_string(), d.clone());
    d
}

/// `v` with each shared shape's and picture's id put as what it holds; false
/// when one is missing.
fn resolve(v: &mut serde_json::Value, def: &mut dyn FnMut(&str) -> Option<String>, images: &HashMap<String, String>) -> bool {
    use serde_json::Value;
    let mut ok = true;
    match v {
        Value::Object(m) => {
            if m.get("op").and_then(Value::as_str) == Some("ref") {
                if let Some(Value::String(d)) = m.get_mut("def") {
                    match def(d) {
                        Some(x) => *d = x,
                        None => ok = false,
                    }
                }
            }
            for (k, c) in m.iter_mut() {
                match (k.as_str(), c) {
                    ("views", Value::Array(views)) => {
                        for view in views.iter_mut() {
                            if let Some(Value::String(id)) = view.get_mut("image") {
                                match images.get(id.as_str()) {
                                    Some(x) => *id = x.clone(),
                                    None => ok = false,
                                }
                            }
                        }
                    }
                    (_, c) => ok &= resolve(c, def, images),
                }
            }
        }
        Value::Array(a) => {
            for c in a.iter_mut() {
                ok &= resolve(c, def, images);
            }
        }
        _ => {}
    }
    ok
}

/// `o` with only what placing reads: not how it is meshed, colored or checked
/// (material, maxTriangles, lods, collision, textureSize, pieces, setInto,
/// tolerance), in everything in it too. A finer mesh on a tuft moves nothing.
fn placing_view(o: &Object) -> Object {
    Object {
        material: None,
        max_triangles: None,
        lods: None,
        collision: None,
        texture_size: None,
        textures: None,
        pieces: None,
        pieces_up_to: false,
        set_into: Vec::new(),
        layered: false,
        tolerance: None,
        strands: None,
        children: o.children.iter().map(placing_view).collect(),
        ..o.clone()
    }
}

impl Shared {
    /// An object's text with its shared shapes and pictures put as what they
    /// hold, and the scene's settings.
    pub(crate) fn text(&self, o: &Object) -> Vec<u8> {
        let mut v = serde_json::to_value(placing_view(o)).unwrap_or_default();
        let ok = resolve(&mut v, &mut |d| self.defs.get(d).cloned().flatten(), &self.images);
        let mut b = serde_json::to_vec(&v).unwrap_or_default();
        // Whether a shared shape was missing (an error when it is made).
        b.push(ok as u8);
        b.extend_from_slice(&self.sig.to_le_bytes());
        b
    }
}

/// The world transforms above and at `chain` (as text), which place an object's shape.
fn transforms(objs: &[Object], chain: &[usize]) -> Vec<u8> {
    let ts: Vec<&crate::ir::Transform> = (1..=chain.len()).map(|k| &get(objs, &chain[..k]).transform).collect();
    serde_json::to_vec(&ts).unwrap_or_default()
}

/// A fallen cloth's surface (not in the object's text), and with `deep` those
/// of the cloths inside it.
fn cloth_bytes(o: &Object, deep: bool, out: &mut Vec<u8>) {
    if let Some(c) = &o.cloth_surface {
        out.extend_from_slice(b"cloth");
        for p in &c.points {
            out.extend(p.to_array().iter().flat_map(|v| v.to_bits().to_le_bytes()));
        }
        out.extend(c.triangles.iter().flatten().flat_map(|i| i.to_le_bytes()));
        out.extend_from_slice(&c.half.to_bits().to_le_bytes());
    }
    if deep {
        for c in &o.children {
            out.push(b'/');
            cloth_bytes(c, true, out);
        }
    }
}

/// The fingerprint of the body of the object at `chain` (its own shape, without
/// its children) where it is now, made with cells of `voxel`.
pub(crate) fn body_sig(objs: &[Object], chain: &[usize], path: &str, voxel: f32, shared: &Shared) -> Sig {
    let o = get(objs, chain);
    let mut own = Object { children: Vec::new(), ..o.clone() };
    own.transform = Default::default();
    let mut cloth = Vec::new();
    cloth_bytes(o, false, &mut cloth);
    sig(&[b"body", path.as_bytes(), &shared.text(&own), &cloth, &transforms(objs, chain), &voxel.to_le_bytes()])
}

/// The fingerprint of the object at `chain` with everything in it (its shape,
/// children and steps) where it is now.
pub(crate) fn subtree_sig(objs: &[Object], chain: &[usize], path: &str, voxel: f32, shared: &Shared) -> Sig {
    let o = get(objs, chain);
    let mut cloth = Vec::new();
    cloth_bytes(o, true, &mut cloth);
    sig(&[b"subtree", path.as_bytes(), &shared.text(o), &cloth, &transforms(objs, chain), &voxel.to_le_bytes()])
}

/// A body's fingerprint with a named part's.
pub(crate) fn part_sig(body: Sig, part: Option<&str>) -> Sig {
    match part {
        None => body,
        Some(p) => sig(&[&body.to_le_bytes(), p.as_bytes()]),
    }
}

thread_local! {
    static SEEN: RefCell<Option<Vec<Seen>>> = const { RefCell::new(None) };
}

/// A box questions were asked in, and how many of the shapes (in the order they
/// are asked) were asked: the first that answered ends the asking (all: `u32::MAX`).
pub(crate) type Seen = (Aabb, u32);

/// Notes that a question was asked of the shapes within `b` (while a step is
/// worked out under [`noting`]).
pub(crate) fn note(b: Aabb) {
    note_upto(b, u32::MAX)
}

/// As [`note`], when only the first `upto` shapes were asked (the next ones
/// could not change the answer).
pub(crate) fn note_upto(b: Aabb, upto: u32) {
    if b.is_empty() {
        return;
    }
    SEEN.with(|s| {
        if let Some(a) = s.borrow_mut().as_mut() {
            // Kept as separate boxes (one around them all would cover a whole
            // scattered floor, and everything on it). The same box asked about
            // again, or one inside the last, adds nothing.
            match a.last_mut() {
                Some(l) if inside(&b, &l.0) && upto <= l.1 => {}
                Some(l) if inside(&l.0, &b) && upto >= l.1 => *l = (b, upto),
                _ => a.push((b, upto)),
            }
        }
    });
}

/// Whether box `a` is inside box `b`.
fn inside(a: &Aabb, b: &Aabb) -> bool {
    a.min.cmpge(b.min).all() && a.max.cmple(b.max).all()
}

/// Runs `f`, returning what it gave and the boxes of every question it asked
/// (see [`note`]). Nested: the outer one sees the inner one's questions too.
pub(crate) fn noting<T>(f: impl FnOnce() -> T) -> (T, Vec<Seen>) {
    let outer = SEEN.with(|s| s.borrow_mut().replace(Vec::new()));
    let out = f();
    let seen = SEEN.with(|s| s.borrow_mut().take()).unwrap_or_default();
    SEEN.with(|s| {
        *s.borrow_mut() = outer.map(|mut o| {
            o.extend_from_slice(&seen);
            o
        })
    });
    (out, seen)
}

/// Questions reach this much past a mover's box at most (more than any touching
/// distance; see `check::default_tol`).
pub(crate) const REACH: f32 = 0.005;

/// One shape a step may have looked at: its fingerprint, how far it has moved
/// since its body was made, and whether it was left out (still to fall).
pub(crate) struct Dep {
    pub bounds: Aabb,
    pub sig: Sig,
    pub shift: Vec3,
    pub waiting: bool,
}

/// The fingerprint of what a step depended on: the `named` shapes (always), and
/// every one of `all` that reaches into any of the boxes `seen` (among the first
/// that box's count of them).
pub(crate) fn deps_sig(named: &[Sig], all: impl Iterator<Item = Dep>, seen: &[Seen]) -> Sig {
    let mut bytes = Vec::new();
    for s in named {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    bytes.push(0xff);
    if !seen.is_empty() {
        let seen: Vec<Seen> = seen.iter().map(|(b, n)| (b.expand(REACH), *n)).collect();
        let around = seen.iter().fold(Aabb::EMPTY, |a, (b, _)| a.union(b));
        for (i, d) in all.enumerate() {
            let b = d.bounds;
            if b.is_empty() {
                continue;
            }
            let b = Aabb::new(b.min + d.shift, b.max + d.shift);
            if b.intersect(&around).is_empty() || seen.iter().all(|(s, n)| i as u32 >= *n || s.intersect(&b).is_empty()) {
                continue;
            }
            bytes.extend_from_slice(&d.sig.to_le_bytes());
            for v in d.shift.to_array() {
                bytes.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            bytes.push(d.waiting as u8);
        }
    }
    sig(&[&bytes])
}

/// A step's kept result: the box it looked in, the fingerprint of what was
/// there, and what it worked out.
#[derive(serde::Serialize, serde::Deserialize)]
struct Entry<T> {
    seen: Vec<[f32; 6]>,
    upto: Vec<u32>,
    deps: String,
    out: T,
}

/// Where the step with this key is kept (none with CODETO3D_NO_CACHE or on the web).
pub(crate) fn at(what: &[u8], key: Sig) -> Option<std::path::PathBuf> {
    crate::kept::key(&[b"placing step", what, &key.to_le_bytes()])
}

/// A kept result, when what it depended on is the same now: `deps` gives the
/// fingerprint of what is in the box it looked in today.
pub(crate) fn load<T: serde::de::DeserializeOwned>(at: &std::path::Path, deps: impl FnOnce(&[Seen]) -> Sig) -> Option<T> {
    let e: Entry<T> = serde_json::from_slice(&crate::kept::load_bytes(at)?).ok()?;
    let seen: Vec<Seen> = e.seen.iter().zip(&e.upto).map(|(s, n)| (Aabb::new(Vec3::new(s[0], s[1], s[2]), Vec3::new(s[3], s[4], s[5])), *n)).collect();
    (format!("{:032x}", deps(&seen)) == e.deps).then_some(e.out)
}

pub(crate) fn save<T: serde::Serialize>(at: &std::path::Path, seen: &[Seen], deps: Sig, out: &T) {
    let upto = seen.iter().map(|(_, n)| *n).collect();
    let seen: Vec<[f32; 6]> = seen.iter().map(|(b, _)| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]).collect();
    if let Ok(b) = serde_json::to_vec(&Entry { seen, upto, deps: format!("{deps:032x}"), out }) {
        crate::kept::save_bytes(at, &b);
    }
}

/// Bodies made once per command, by fingerprint: scattering looks at the whole
/// scene again for every pattern, and most of it has not changed.
#[derive(Default)]
pub(crate) struct Bodies(HashMap<Sig, Body>);

impl Bodies {
    pub(crate) fn has(&self, s: Sig) -> bool {
        self.0.contains_key(&s)
    }
    pub(crate) fn get(&self, s: Sig) -> Option<Body> {
        self.0.get(&s).cloned()
    }
    pub(crate) fn put(&mut self, s: Sig, b: Body) {
        self.0.insert(s, b);
    }
}


fn bounds_at(s: Sig) -> Option<std::path::PathBuf> {
    crate::kept::key(&[b"body bounds", &s.to_le_bytes()])
}

/// Keeps a body's box for the next command (see [`bounds_of`]).
pub(crate) fn keep_bounds(s: Sig, b: &Aabb) {
    if let Some(at) = bounds_at(s) {
        let bytes: Vec<u8> = b.min.to_array().iter().chain(b.max.to_array().iter()).flat_map(|v| v.to_bits().to_le_bytes()).collect();
        crate::kept::save_bytes(&at, &bytes);
    }
}

/// The box kept for the body with fingerprint `s` (see [`keep_bounds`]).
pub(crate) fn kept_bounds(s: Sig) -> Option<Aabb> {
    let bytes = bounds_at(s).and_then(|at| crate::kept::load_bytes(&at)).filter(|b| b.len() == 24)?;
    let f: Vec<f32> = bytes.chunks_exact(4).map(|c| f32::from_bits(u32::from_le_bytes([c[0], c[1], c[2], c[3]]))).collect();
    Some(Aabb::new(Vec3::new(f[0], f[1], f[2]), Vec3::new(f[3], f[4], f[5])))
}

/// The box of the body with fingerprint `s`: made this command, kept from
/// before, or made now by `make` (and kept).
pub(crate) fn bounds_of(s: Sig, bodies: &mut Bodies, make: impl FnOnce() -> crate::Result<Body>) -> crate::Result<Aabb> {
    if let Some(b) = bodies.get(s) {
        return Ok(b.bounds);
    }
    if let Some(b) = kept_bounds(s) {
        return Ok(b);
    }
    let b = make()?;
    keep_bounds(s, &b.bounds);
    let bounds = b.bounds;
    bodies.put(s, b);
    Ok(bounds)
}
