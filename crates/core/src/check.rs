//! The scene as a world of bodies for spatial questions, and the scene check: what
//! overlaps, what touches, what nearly touches, and what floats.

use std::collections::HashMap;

use glam::Vec3;
use serde_json::{json, Value};

use crate::bounds::Aabb;
use crate::ir::{Object, Scene};
use crate::material::Materials;
use crate::sdf::{self, Sdf};
use crate::spatial::{self, fmt_dir, fmt_len, Body, Relation};
use crate::{object_path, Error, Result};

/// Every object's own shape, and optionally every named part, in world space.
pub struct World {
    pub bodies: Vec<Body>,
}

/// The most a default tolerance can be: closer than 1 mm is touching.
pub const TOUCH: f32 = 0.001;
/// The least any tolerance can be (finer would only make the searches endless).
pub const MIN_TOL: f32 = 1e-5;

/// The default tolerance for a body: half its voxel, at most [`TOUCH`].
pub fn default_tol(voxel: f32) -> f32 {
    (voxel * 0.5).min(TOUCH).max(MIN_TOL)
}

/// A tolerance someone asked for, kept within what the searches can do.
pub fn clamp_tol(t: f32) -> f32 {
    if t.is_finite() { t.max(MIN_TOL) } else { TOUCH }
}

/// A shape node with one child, rebuilt around a new child.
fn rewrap(node: &Sdf, child: Sdf) -> Sdf {
    let c = Box::new(child);
    match node {
        Sdf::Named { name, .. } => Sdf::Named { name: name.clone(), child: c },
        Sdf::Transform { t, rot, inv_rot, s, s_min, .. } => Sdf::Transform { t: *t, rot: *rot, inv_rot: *inv_rot, s: *s, s_min: *s_min, child: c },
        Sdf::Mirror { axes, .. } => Sdf::Mirror { axes: *axes, child: c },
        Sdf::Repeat { spacing, count, .. } => Sdf::Repeat { spacing: *spacing, count: *count, child: c },
        Sdf::RadialRepeat { count, phase, .. } => Sdf::RadialRepeat { count: *count, phase: *phase, child: c },
        Sdf::Slice { n, off, .. } => Sdf::Slice { n: *n, off: *off, child: c },
        Sdf::Twist { k, .. } => Sdf::Twist { k: *k, child: c },
        Sdf::Bend { k, .. } => Sdf::Bend { k: *k, child: c },
        Sdf::Lift { map, .. } => Sdf::Lift { map: map.clone(), child: c },
        Sdf::Warp { warp, .. } => Sdf::Warp { warp: warp.clone(), child: c },
        Sdf::Round { r, .. } => Sdf::Round { r: *r, child: c },
        Sdf::Shell { t, .. } => Sdf::Shell { t: *t, child: c },
        Sdf::Displace { amp, freq, seed, .. } => Sdf::Displace { amp: *amp, freq: *freq, seed: *seed, child: c },
        Sdf::Band { band, .. } => Sdf::Band { band: band.clone(), child: c },
        // A paint never changes the shape: its base is the shape.
        Sdf::Paint { .. } => *c,
        _ => *c,
    }
}

/// Every named part of `sdf` as its own shape (in `sdf`'s space), in the same order
/// as [`crate::bounds::named_parts`], so `[i]` labels match `inspect`.
pub fn named_shapes(sdf: &Sdf) -> Vec<(String, Sdf)> {
    match sdf {
        Sdf::Empty | Sdf::Prim { .. } => Vec::new(),
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().flat_map(named_shapes).collect(),
        Sdf::Subtract { base, cut, .. } => {
            let mut v = named_shapes(base);
            v.extend(named_shapes(cut));
            v
        }
        Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => named_shapes(base),
        Sdf::Named { name, child } => {
            let mut v = named_shapes(child);
            v.push((name.clone(), (**child).clone()));
            v
        }
        _ => {
            let child = match sdf {
                Sdf::Transform { child, .. }
                | Sdf::Mirror { child, .. }
                | Sdf::Repeat { child, .. }
                | Sdf::RadialRepeat { child, .. }
                | Sdf::Slice { child, .. }
                | Sdf::Twist { child, .. }
                | Sdf::Bend { child, .. }
                | Sdf::Lift { child, .. }
                | Sdf::Warp { child, .. }
                | Sdf::Round { child, .. }
                | Sdf::Shell { child, .. }
                | Sdf::Displace { child, .. }
                | Sdf::Band { child, .. } => child,
                _ => return Vec::new(),
            };
            named_shapes(child).into_iter().map(|(n, s)| (n, rewrap(sdf, s))).collect()
        }
    }
}

/// Labels for repeated names: "eye[0]", "eye[1]"; unique names stay as they are.
pub fn label_parts(names: &[String]) -> Vec<String> {
    let mut totals: HashMap<&str, usize> = HashMap::new();
    for n in names {
        *totals.entry(n).or_default() += 1;
    }
    let mut seen: HashMap<&str, usize> = HashMap::new();
    names
        .iter()
        .map(|n| {
            if totals[n.as_str()] > 1 {
                let c = seen.entry(n).or_default();
                *c += 1;
                format!("{n}[{}]", *c - 1)
            } else {
                n.clone()
            }
        })
        .collect()
}

impl World {
    /// What [`World::new`] makes its bodies from: per body its path, object,
    /// part, world-space shape and voxel size (nothing built yet).
    pub(crate) fn shapes(scene: &Scene, mats: &Materials, parts: bool) -> Result<Vec<(String, String, Option<String>, Sdf, f32)>> {
        let voxel = crate::scene_voxel_size(scene, mats)?;
        let mut ctx = sdf::Ctx::new(&scene.defs, mats);
        let mut raw: Vec<(String, String, Option<String>, Sdf, f32)> = Vec::new();
        fn walk(
            o: &Object,
            parent: &str,
            wrap: &dyn Fn(Sdf) -> Sdf,
            voxel: f32,
            parts: bool,
            ctx: &mut sdf::Ctx,
            out: &mut Vec<(String, String, Option<String>, Sdf, f32)>,
        ) -> Result<()> {
            if o.scatter.is_some() {
                // A scatter pattern: not in the scene itself, only its copies.
                return Ok(());
            }
            let path = object_path(parent, &o.name);
            let t = o.transform.clone();
            let here = move |s: Sdf| Sdf::transform(t.translate.into(), t.rotate, t.scale.into(), s);
            let voxel = o.voxel_size.unwrap_or(voxel);
            if o.shape.is_some() {
                let local = sdf::compile_object_shape(o, ctx, &path)?;
                if parts {
                    let named = named_shapes(&local);
                    let names: Vec<String> = named.iter().map(|(n, _)| n.clone()).collect();
                    let labels = label_parts(&names);
                    // A name used more than once also means all its copies together.
                    let mut copies: Vec<(String, Vec<Sdf>)> = Vec::new();
                    for ((n, s), l) in named.into_iter().zip(labels) {
                        if l != n {
                            match copies.iter_mut().find(|c| c.0 == n) {
                                Some(c) => c.1.push(s.clone()),
                                None => copies.push((n.clone(), vec![s.clone()])),
                            }
                        }
                        out.push((format!("{path}#{l}"), path.clone(), Some(l), wrap(here(s)), voxel));
                    }
                    for (n, all) in copies {
                        out.push((format!("{path}#{n}"), path.clone(), Some(n), wrap(here(Sdf::Union { children: all, k: 0.0 })), voxel));
                    }
                }
                out.push((path.clone(), path.clone(), None, wrap(here(local)), voxel));
            }
            let child_wrap = |s: Sdf| wrap(here(s));
            for c in &o.children {
                walk(c, &path, &child_wrap, voxel, parts, ctx, out)?;
            }
            Ok(())
        }
        for o in &scene.objects {
            walk(o, "", &|s| s, voxel, parts, &mut ctx, &mut raw)?;
        }
        Ok(raw)
    }

    /// The scene's objects (rest pose) as bodies; `parts`: named parts too.
    pub fn new(scene: &Scene, mats: &Materials, parts: bool) -> Result<World> {
        let raw = World::shapes(scene, mats, parts)?;

        // CODETO3D_TIMES=1: each body slower than a second, as it is done.
        let times = std::env::var_os("CODETO3D_TIMES").is_some();
        let bodies = crate::par::par_map(&raw, |(path, obj, part, s, v)| {
            let w = crate::Watch::start();
            let b = Body::new(path.clone(), obj.clone(), part.clone(), s, *v);
            if times && w.secs() >= 1.0 {
                eprintln!("  body {path}: {:.2}s", w.secs());
            }
            b
        });
        Ok(World { bodies })
    }

    /// The body a name means: an exact path ("room/floor", "boy#hand"), or an
    /// object or part name that is unique in the scene.
    pub fn find(&self, name: &str) -> Result<usize> {
        if let Some(i) = self.bodies.iter().position(|b| b.path == name) {
            return Ok(i);
        }
        let hits: Vec<usize> = self
            .bodies
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                let last = b.object.rsplit('/').next().unwrap_or(&b.object);
                match (&b.part, name.split_once('#')) {
                    (None, None) => last == name,
                    (Some(p), Some((o, q))) => q == p && (o.is_empty() || o == last || b.object.ends_with(&format!("/{o}"))),
                    _ => false,
                }
            })
            .map(|(i, _)| i)
            .collect();
        match hits.as_slice() {
            [i] => Ok(*i),
            [] => {
                let some: Vec<&str> = self.bodies.iter().take(40).map(|b| b.path.as_str()).collect();
                Err(Error(format!("no object or part {name:?} (there are: {})", some.join(", "))))
            }
            many => {
                let names: Vec<&str> = many.iter().map(|&i| self.bodies[i].path.as_str()).collect();
                Err(Error(format!("{name:?} could mean {}: use the full path", names.join(" or "))))
            }
        }
    }

    /// The default tolerance for questions about two bodies: half the finer voxel,
    /// at most 1 mm.
    pub fn tol(&self, a: usize, b: usize) -> f32 {
        default_tol(self.bodies[a].voxel.min(self.bodies[b].voxel))
    }
}

fn v3(v: Vec3) -> Value {
    let r = |x: f32| (x as f64 * 1e5).round() / 1e5;
    json!([r(v.x), r(v.y), r(v.z)])
}

fn bbox(b: &Aabb) -> Value {
    if b.is_empty() {
        Value::Null
    } else {
        json!({ "min": v3(b.min), "max": v3(b.max), "size": v3(b.size()), "center": v3(b.center()) })
    }
}

fn num(x: f32) -> Value {
    if x.is_finite() { json!((x as f64 * 1e6).round() / 1e6) } else { Value::Null }
}

/// A gap in words: "6 cm", "between 5.8 and 6.3 cm" when it is not exact.
fn gap_words(g: &spatial::Gap, tol: f32) -> String {
    if !g.upper.is_finite() {
        return format!("at least {}", fmt_len(g.lower.max(0.0)));
    }
    if g.upper - g.lower.max(0.0) <= tol.max(g.upper * 0.01) {
        fmt_len(g.upper)
    } else {
        format!("between {} and {}", fmt_len(g.lower.max(0.0)), fmt_len(g.upper))
    }
}

fn gap_json(g: &spatial::Gap, tol: f32) -> Value {
    let exact = g.upper.is_finite() && g.upper - g.lower.max(0.0) <= tol.max(g.upper * 0.01);
    json!({
        "gap": num(if g.upper.is_finite() { g.upper } else { g.lower }),
        "lower": num(g.lower.max(0.0)),
        "upper": num(g.upper),
        "exact": exact,
        "pointA": if g.point_a.is_finite() { v3(g.point_a) } else { Value::Null },
        "pointB": if g.point_b.is_finite() { v3(g.point_b) } else { Value::Null },
    })
}

/// A question about two bodies, as JSON and as one line of words.
pub fn relation_report(w: &World, a: usize, b: usize, tol: f32, with_push: bool) -> (Value, String) {
    let rel = spatial::relate(&w.bodies[a], &w.bodies[b], Vec3::ZERO, tol, with_push);
    report_relation(w, a, b, tol, rel)
}

/// [`relation_report`] for a relation already worked out.
fn report_relation(w: &World, a: usize, b: usize, tol: f32, rel: Relation) -> (Value, String) {
    let (ba, bb) = (&w.bodies[a], &w.bodies[b]);
    let estimate = if ba.exact() && bb.exact() { "" } else { " (estimate: a smooth join, bend, twist or noise makes the field inexact)" };
    match rel {
        Relation::Apart { gap } => (
            json!({ "a": ba.path, "b": bb.path, "relation": "apart", "tolerance": num(tol), "gap": gap_json(&gap, tol) }),
            format!("{} and {} are apart: {} between them{}", ba.path, bb.path, gap_words(&gap, tol), if gap.upper.is_finite() { "" } else { estimate }),
        ),
        Relation::Touching { gap, at } => (
            json!({ "a": ba.path, "b": bb.path, "relation": "touching", "tolerance": num(tol), "at": v3(at), "gap": gap_json(&gap, tol) }),
            format!("{} and {} touch (within {}) at {}", ba.path, bb.path, fmt_len(tol), fmt_point(at)),
        ),
        Relation::Overlapping { overlap, push } => {
            // Move the smaller one (the push is worked out for b; a goes the other way).
            // Smaller: by its longest side (a big thin rug stays, the chair moves); a
            // child moves before its parent.
            let len = |x: &Body| x.bounds.size().max_element();
            let child_of = |x: &Body, y: &Body| x.object.starts_with(&format!("{}/", y.object));
            let flip = child_of(ba, bb) || (!child_of(bb, ba) && len(ba) < len(bb));
            let (mover, still) = if flip { (ba, bb) } else { (bb, ba) };
            let way = |d: Vec3| if flip { -d } else { d };
            let pushes: Vec<Value> = push.iter().map(|(d, t)| json!({ "direction": v3(way(*d)), "distance": num(*t) })).collect();
            let fix = push
                .first()
                .map(|(d, t)| format!("; the shortest way apart: move {} {} {} (or {} the other way)", mover.path, fmt_dir(way(*d)), fmt_len(*t), still.path))
                .unwrap_or_default();
            (
                json!({ "a": ba.path, "b": bb.path, "relation": "overlapping", "tolerance": num(tol),
                    "thickness": num(overlap.thickness), "volume": num(overlap.volume), "deepest": v3(overlap.deepest),
                    "region": bbox(&overlap.bounds), "move": mover.path, "push": pushes }),
                format!(
                    "{} and {} overlap around {} (a region {}){fix}{estimate}",
                    ba.path,
                    bb.path,
                    fmt_point(overlap.deepest),
                    fmt_size(&overlap.bounds),
                ),
            )
        }
    }
}

/// A direction in words, snapped to the nearest axis when it is close to one
/// (a gap measured between two round surfaces leans a little).
fn fmt_near_dir(d: Vec3) -> String {
    for a in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z] {
        if d.dot(a) > 0.97 {
            return fmt_dir(a);
        }
    }
    fmt_dir(d)
}

fn fmt_point(p: Vec3) -> String {
    format!("[{:.3}, {:.3}, {:.3}]", p.x, p.y, p.z)
}

fn fmt_size(b: &Aabb) -> String {
    let s = b.size();
    format!("{} x {} x {}", fmt_len(s.x), fmt_len(s.y), fmt_len(s.z))
}

/// How far `mover` (moved by `off`) can slide along `dir` (unit) before it touches
/// `target`: None when it never does within `max`. The answer is within a tenth of
/// `tol` of first contact, never past it. A negative answer: it already overlaps,
/// and must back up that far along `-dir` to only touch.
pub fn slide(target: &Body, mover: &Body, off: Vec3, dir: Vec3, max: f32, tol: f32) -> Option<f32> {
    let t = slide_on(target, mover, off, dir, max, tol)?;
    // Bumpy shapes can end a little in each other (their gaps proven only
    // roughly near contact): then back up to where it just stops overlapping,
    // as when it starts inside.
    if t > 0.0 && spatial::overlapping(target, mover, off + dir * t, tol) {
        return Some(t - spatial::separate_along(target, mover, off + dir * t, -dir, tol));
    }
    Some(t)
}

/// [`slide`] for placing things (onTop, drop, scatter, settle): where either
/// shape is bumpy (an inexact field: noise, smooth joins), a grid of rays finds
/// the contact (see `spatial::slide_rays`), then the end is checked for overlap
/// and backed out of as `slide` does. Exact shapes, and what the rays cannot
/// settle, take the exact search.
pub fn slide_placing(target: &Body, mover: &Body, off: Vec3, dir: Vec3, max: f32, tol: f32) -> Option<f32> {
    if (target.exact() && mover.exact()) || target.bounds.is_empty() || mover.bounds.is_empty() {
        return slide(target, mover, off, dir, max, tol);
    }
    if spatial::overlapping(target, mover, off, tol) {
        return slide(target, mover, off, dir, max, tol);
    }
    match spatial::slide_rays(target, mover, off, dir, max, tol) {
        None => slide(target, mover, off, dir, max, tol),
        Some(None) => None,
        Some(Some(t)) => {
            if t > 0.0 && spatial::overlapping(target, mover, off + dir * t, tol) {
                return Some(t - spatial::separate_along(target, mover, off + dir * t, -dir, tol));
            }
            Some(t)
        }
    }
}

fn slide_on(target: &Body, mover: &Body, off: Vec3, dir: Vec3, max: f32, tol: f32) -> Option<f32> {
    if target.bounds.is_empty() || mover.bounds.is_empty() {
        return None;
    }
    // Starts inside: back up to where it just stops overlapping.
    if spatial::overlapping(target, mover, off, tol) {
        let back = spatial::separate_along(target, mover, off, -dir, tol);
        return Some(-back);
    }
    // While the boxes meet along the way: the moving box's low corner inside the
    // target's box grown by the mover's size.
    let tb = target.bounds.expand(tol);
    let grown = Aabb::new(tb.min - mover.bounds.size(), tb.max);
    let (enter, leave) = spatial::ray_box(&grown, mover.bounds.min + off, dir)?;
    if enter > max {
        return None;
    }
    let leave = leave.min(max);
    // Conservative advancement: the gap's lower bound is a safe step in any
    // direction. Where it is small (a sideways touch, or faces sliding past each
    // other close together), swept steps instead: proven clear, doubling.
    let fine = tol * 0.1;
    let mut t = enter;
    let mut h = 0.0f32;
    for _ in 0..2000 {
        if t > leave {
            return None;
        }
        if h > 0.0 {
            let step = h.min(leave - t + tol);
            if spatial::clear_sweep(target, mover, off + dir * t, dir * step, tol) {
                t += step;
                h = step * 2.0;
                continue;
            }
            h = if step > tol * 0.5 { step * 0.5 } else { 0.0 };
            if h > 0.0 {
                continue;
            }
        }
        let g = spatial::gap_rough(target, mover, off + dir * t, tol);
        // Touching: real surface points within a tenth of the tolerance, or (for
        // inexact fields, whose lower bound stays loose near contact) within half
        // the tolerance with no gap proven.
        if g.upper <= fine || (g.upper <= tol * 0.5 && g.lower <= fine) {
            // The last safe bit of the way: the gap's lower bound never passes contact.
            let at = t + g.lower.max(0.0);
            // Blocked when going a little further would make them overlap; otherwise
            // only a sideways touch, and the move goes on.
            if !spatial::clear_sweep(target, mover, off + dir * at, dir * tol, tol) {
                return Some(at);
            }
            t = at.max(t);
            h = 4.0 * tol;
            continue;
        }
        // Then try swept steps as long as the last safe one (doubling while clear):
        // coming down onto a slanted or curved surface, safe steps only shrink by a
        // fraction each time, and a swept step costs much less than a gap.
        // (Close to the surface, plain safe steps: a swept step longer than what is
        // left would only fail.) But when the lower bound is far below what is
        // surely left (bumpy shapes, whose fields understate the gap), safe steps
        // creep: a tenth of a millimeter at a time, each a costly gap. Then a
        // swept step of half of what is surely left first (proven clear, or halved).
        h = if g.lower >= 4.0 * tol {
            g.lower
        } else if g.upper.is_finite() && g.upper - tol > 4.0 * g.lower.max(fine) && g.upper - tol > 2.0 * tol {
            (g.upper - tol) * 0.5
        } else {
            0.0
        };
        // Real surface points close (an inexact field's lower bound stays
        // loose, near 0, there): straight on to where those would touch. (In
        // steps of a twentieth of the tolerance, a cup with smoothed edges onto
        // a saucer's flat middle took 25 s, each gap there costing seconds.)
        let near = if g.upper <= tol * 2.0 { g.upper - tol * 0.5 } else { 0.0 };
        let step = if g.upper.is_finite() && g.upper > tol * 2.0 && g.lower < tol * 0.5 && near < tol * 0.25 {
            // Bumpy shapes (displaced, smoothly joined) close together: the
            // gap's lower bound stays near 0 and the surface points found stay
            // far apart, so safe steps of the lower bound crept a tenth of a
            // millimeter at a time, a costly gap each (a rock onto a cratered
            // ground: minutes). Instead: if half a tolerance further on they
            // surely reach into each other, they touch here; otherwise on as
            // far as is surely not in it, doubling (at most a quarter of the
            // mover's height a step, so nothing is jumped over).
            let probe = tol * 0.5;
            if spatial::overlapping(target, mover, off + dir * (t + probe), tol) {
                return Some(t + g.lower.max(0.0));
            }
            let cap = (g.upper * 0.5).min(mover.bounds.size().dot(dir.abs()) * 0.25).max(probe);
            let mut s = probe;
            while s * 2.0 <= cap && !spatial::overlapping(target, mover, off + dir * (t + s * 2.0), tol) {
                s *= 2.0;
            }
            s
        } else if g.lower >= fine * 0.5 || !g.upper.is_finite() || near >= tol * 0.25 {
            g.lower.max(fine * 0.5)
        } else {
            // Nothing proven clear (close to bumpy shapes neither the gap nor a
            // swept step can be proven): a step of a twentieth of a tolerance
            // at a time crept millimeters in hundreds of costly gaps. Up to a
            // quarter tolerance (no more than half of what is surely left), as
            // long as it does not end in it; a smaller one if it does.
            let mut s = (g.upper * 0.5).min(tol * 0.25).max(fine * 0.5);
            while s > fine * 0.5 && spatial::overlapping(target, mover, off + dir * (t + s), tol) {
                s *= 0.5;
            }
            // In it even the least step on: it touches here.
            if s <= fine * 0.5 && spatial::overlapping(target, mover, off + dir * (t + fine * 0.5), tol) {
                return Some(t);
            }
            s.max(fine * 0.5)
        };
        t += step.max(near);
    }
    Some(t)
}

/// Whether `name` is one of the copies a scatter pattern made, named by
/// `pattern_*` (its copies set into each other when sunk by a negative gap).
fn copies_of(t: &str, name: &str) -> bool {
    t.strip_suffix("_*").is_some_and(|base| name.strip_prefix(base).and_then(|r| r.strip_prefix('_')).is_some_and(|k| !k.is_empty() && k.bytes().all(|c| c.is_ascii_digit())))
}

/// What overlaps on purpose, from the objects' `setInto` and `layered`.
struct Marks {
    of: HashMap<String, Mark>,
    /// Each rope's (or chain's) ends and how far it reaches from its middle
    /// line, by path: an end sits in what it hangs from on purpose.
    ropes: HashMap<String, ([Vec3; 2], f32)>,
}

/// One object's marks.
struct Mark {
    /// Its name and path, then its groups' (nearest first).
    chain: Vec<(String, String)>,
    /// What it is set into: its own `setInto` and its groups'.
    into: Vec<String>,
    /// Its own `setInto` alone.
    own: Vec<String>,
    /// The `layered` groups it is in (paths).
    layers: Vec<String>,
}

impl Marks {
    fn new(scene: &Scene) -> Marks {
        let mut ropes = HashMap::new();
        fn paths(objs: &[Object], parent: &str, out: &mut std::collections::HashSet<String>) {
            for o in objs {
                let path = object_path(parent, &o.name);
                paths(&o.children, &path, out);
                out.insert(path);
            }
        }
        let mut all = std::collections::HashSet::new();
        paths(&scene.objects, "", &mut all);
        // A plain name in `setInto` is the nearest object of that name: a
        // sibling in the same group first (a jar's content into its own glass,
        // not the next jar's), then its group's siblings, and so on up. A
        // name found nowhere that way keeps matching any object of that name.
        let resolve = |t: &str, owner: &str| -> String {
            // "group/*": the group and everything in it, as "group" is.
            let t = t.strip_suffix("/*").filter(|g| !g.is_empty()).unwrap_or(t);
            if t == "*" || t.ends_with("_*") || t.contains('/') {
                return t.to_string();
            }
            let mut scope = owner;
            loop {
                scope = scope.rsplit_once('/').map_or("", |(p, _)| p);
                let at = object_path(scope, t);
                if all.contains(&at) {
                    return at;
                }
                if scope.is_empty() {
                    return t.to_string();
                }
            }
        };
        #[allow(clippy::type_complexity)]
        fn walk(objs: &[Object], parent: &str, up: &Mark, out: &mut HashMap<String, Mark>, ropes: &mut HashMap<String, ([Vec3; 2], f32)>, resolve: &dyn Fn(&str, &str) -> String) {
            for o in objs {
                let path = object_path(parent, &o.name);
                let mut set_into: Vec<String> = o.set_into.iter().map(|t| resolve(t, &path)).collect();
                // Sunk in on purpose by a negative gap (`onTop` or `against`):
                // into what it is placed on, as a scatter's negative gap is.
                for step in &o.place {
                    if let crate::ir::Place::OnTop { target, gap, .. } | crate::ir::Place::Against { target, gap, .. } = step {
                        if *gap < 0.0 {
                            let t = target.split_once('#').map_or(target.as_str(), |(t, _)| t);
                            if !t.is_empty() {
                                set_into.push(resolve(t, &path));
                            }
                        }
                    }
                }
                if let Some(r) = &o.rope {
                    // A chain's links reach out further than the wire.
                    let reach = r.links.map_or(r.radius, |l| l * 0.5);
                    ropes.insert(path.clone(), ([Vec3::from(r.from), Vec3::from(r.to)], reach));
                }
                let mut m = Mark { chain: vec![(o.name.clone(), path.clone())], into: up.into.clone(), own: set_into.clone(), layers: up.layers.clone() };
                m.chain.extend(up.chain.iter().cloned());
                m.into.extend(set_into);
                if o.layered {
                    m.layers.push(path.clone());
                }
                walk(&o.children, &path, &m, out, ropes, resolve);
                out.insert(path, m);
            }
        }
        let mut of = HashMap::new();
        walk(&scene.objects, "", &Mark { chain: Vec::new(), into: Vec::new(), own: Vec::new(), layers: Vec::new() }, &mut of, &mut ropes, &resolve);
        Marks { of, ropes }
    }

    /// Whether an overlap of `a` and `b` deepest at `at` is a rope's end in what
    /// it hangs from (the deepest point within a few of its thicknesses of an end).
    fn rope_end(&self, a: &str, b: &str, at: Vec3) -> bool {
        [a, b].iter().any(|p| self.ropes.get(*p).is_some_and(|(ends, reach)| ends.iter().any(|e| e.distance(at) <= reach * 4.0)))
    }

    /// Whether objects `a` and `b` (paths) overlap on purpose: one (or a
    /// group it is in) set into the other or a group it is in, or into
    /// anything ("*"), or both in one `layered` group. `named`: only one set
    /// into the other itself, by name, with its own `setInto`.
    fn meant(&self, a: &str, b: &str, named: bool) -> bool {
        let (Some(ma), Some(mb)) = (self.of.get(a), self.of.get(b)) else { return false };
        let one = |x: &Mark, y: &Mark| {
            if named {
                let (name, path) = &y.chain[0];
                x.own.iter().any(|t| crate::focus_matches(t, name, path))
            } else {
                x.into.iter().any(|t| t == "*" || y.chain.iter().any(|(name, path)| crate::focus_matches(t, name, path) || copies_of(t, name)))
            }
        };
        one(ma, mb) || one(mb, ma) || (!named && ma.layers.iter().any(|g| mb.layers.contains(g)))
    }
}

/// How many of the things one object overlaps are said one by one.
const SHOW_FIRST: usize = 4;
/// How many names a suggested `setInto` call says in the sentence.
const SHOW_NAMES: usize = 8;

/// A copy's pattern: "king_12" -> "king" (a name ending in _ and digits).
fn copy_base(n: &str) -> Option<&str> {
    n.rsplit_once('_').filter(|(b, k)| !b.is_empty() && !k.is_empty() && k.bytes().all(|c| c.is_ascii_digit())).map(|(b, _)| b)
}

/// Names for one `setInto` call, quoted: two or more copies of one pattern
/// ("pinnacle_5", "pinnacle_6", ...) as the one pattern ("pinnacle_*"), where
/// it first appears, when they are all the objects of that pattern in the
/// scene (`all`: every object's path), so the call means just the same.
fn set_into_names(names: &[String], all: &[String]) -> Vec<String> {
    fn base(n: &str) -> Option<&str> {
        if n.contains('/') { None } else { copy_base(n) }
    }
    let mut count: HashMap<&str, usize> = HashMap::new();
    for n in names {
        if let Some(b) = base(n) {
            *count.entry(b).or_default() += 1;
        }
    }
    // Copies of each pattern anywhere (`name_*` matches by name, at any depth).
    let mut every: HashMap<&str, usize> = HashMap::new();
    for p in all {
        let last = p.rsplit('/').next().unwrap_or(p);
        if let Some(b) = copy_base(last) {
            *every.entry(b).or_default() += 1;
        }
    }
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let said = match base(n) {
            Some(b) if count[b] > 1 && every.get(b) == Some(&count[b]) => format!("{b}_*"),
            _ => n.clone(),
        };
        let q = format!("{said:?}");
        if !out.contains(&q) {
            out.push(q);
        }
    }
    out
}

/// Lines that differ only in which copy they are about ("king_1 touches
/// nothing: it floats 2.9 cm above facade", the same for king_2 ... king_28)
/// said once, for the pattern ("king_* (28 copies: king_1 to king_28) ...").
/// Three or more alike are joined; the others stay as they are, in order.
pub fn grouped_copies(lines: &[String]) -> Vec<String> {
    // Each line with every copy name in it replaced by its pattern.
    let key = |l: &str| -> (String, Vec<String>) {
        let mut k = String::with_capacity(l.len());
        let mut copies = Vec::new();
        let mut word = String::new();
        let flush = |word: &mut String, k: &mut String, copies: &mut Vec<String>| {
            match copy_base(word) {
                Some(b) => {
                    k.push_str(b);
                    k.push_str("_*");
                    copies.push(word.clone());
                }
                None => k.push_str(word),
            }
            word.clear();
        };
        for c in l.chars() {
            if c.is_alphanumeric() || c == '_' || c == '/' {
                word.push(c);
            } else {
                flush(&mut word, &mut k, &mut copies);
                k.push(c);
            }
        }
        flush(&mut word, &mut k, &mut copies);
        (k, copies)
    };
    let keyed: Vec<(String, Vec<String>)> = lines.iter().map(|l| key(l)).collect();
    let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, (k, copies)) in keyed.iter().enumerate() {
        if !copies.is_empty() {
            groups.entry(k.as_str()).or_default().push(i);
        }
    }
    let mut out = Vec::new();
    let mut said = vec![false; lines.len()];
    for i in 0..lines.len() {
        if said[i] {
            continue;
        }
        let (k, copies) = &keyed[i];
        let group = groups.get(k.as_str()).filter(|g| g.len() >= 3);
        match group {
            Some(g) => {
                for &j in g {
                    said[j] = true;
                }
                // The first copy name stands for them all.
                let first = &copies[0];
                let last = &keyed[*g.last().unwrap()].1[0];
                let base = copy_base(first).unwrap_or(first);
                let pat = format!("{base}_*");
                let at = k.find(&pat).unwrap_or(0);
                out.push(format!("{}{pat} ({} copies: {first} to {last}){}", &k[..at], g.len(), &k[at + pat.len()..]));
            }
            None => {
                said[i] = true;
                out.push(lines[i].clone());
            }
        }
    }
    out
}

/// The parts of the report `check --only` can pick, with each part's title in
/// the summary.
pub const SECTIONS: [(&str, &str); 10] = [
    ("overlaps", "overlaps"),
    ("builtin", "overlaps that look built in (one goes into or through the other: a frame in a wall, a shaft through a bearing; not mistakes if meant: mark them with setInto)"),
    ("near", "near misses (gaps smaller than a sixth of the smaller object, up to 10 cm)"),
    ("floating", "floating"),
    ("below", "below the ground"),
    ("nested", "a child object overlapping its parent (often on purpose: eyes in a head)"),
    ("setinto", "set into on purpose (setInto, a scatter's negative gap, a rope's ends)"),
    ("inside", "held inside another without touching it (counts as resting there)"),
    ("hair", "a hair from what holds it up (up to 5 mm, and a 25th of its size: counts as held, not floating)"),
    ("touching", "touching"),
];

/// The summary with only some parts (`only`: names from [`SECTIONS`], or
/// "problems": overlaps, near misses, floating and below the ground). The
/// first line (the counts) always stays. `report`: a check report as JSON.
pub fn summary_only(report: &Value, only: &str) -> std::result::Result<Vec<String>, String> {
    let mut keys: Vec<&str> = Vec::new();
    for w in only.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        let w = w.to_ascii_lowercase();
        match w.as_str() {
            "problems" => keys.extend(["overlaps", "near", "floating", "below"]),
            "near-misses" | "nearmisses" | "near-miss" => keys.push("near"),
            "float" | "floats" => keys.push("floating"),
            "overlap" => keys.push("overlaps"),
            _ => match SECTIONS.iter().find(|s| s.0 == w) {
                Some(s) => keys.push(s.0),
                None => {
                    let names: Vec<&str> = SECTIONS.iter().map(|s| s.0).collect();
                    return Err(format!("check --only {w:?}: not a part of the report (parts: problems, {})", names.join(", ")));
                }
            },
        }
    }
    let summary: Vec<String> = report["summary"].as_array().into_iter().flatten().map(|l| l.as_str().unwrap_or("").to_string()).collect();
    // The lines before the first part: the counts (and the pose checked in).
    let head = |l: &str| l.starts_with("touching: ") || SECTIONS.iter().any(|s| l.strip_suffix(':') == Some(s.1));
    let mut out: Vec<String> = summary.iter().take_while(|l| !head(l)).cloned().collect();
    let lead = out.len();
    for part in report["sections"].as_array().into_iter().flatten() {
        let key = part["key"].as_str().unwrap_or("");
        if !keys.contains(&key) {
            continue;
        }
        let lines: Vec<&str> = part["lines"].as_array().into_iter().flatten().filter_map(|l| l.as_str()).collect();
        if key == "touching" {
            out.push(format!("touching: {}", lines.join(", ")));
        } else {
            out.push(format!("{}:", part["title"].as_str().unwrap_or(key)));
            out.extend(lines.iter().map(|l| format!("- {l}")));
        }
    }
    if out.len() == lead {
        out.push(format!("nothing of that kind ({only})"));
    }
    Ok(out)
}

/// The overlap lines, with each object that overlaps many others (a wall
/// with beams, a door and a dial set into it; a frame with axles through it)
/// said in one line, with the one `setInto` that marks them all as meant.
/// Also each such call in full (object, names), for `setIntoCalls`.
fn grouped_overlaps(overlaps: &[Value], lines: Vec<String>, all: &[String]) -> (Vec<String>, Vec<Value>) {
    const MANY: usize = 3;
    let mut calls = Vec::new();
    let pair = |v: &Value| (v["a"].as_str().unwrap_or("").to_string(), v["b"].as_str().unwrap_or("").to_string());
    let mut left: Vec<bool> = vec![true; overlaps.len()];
    let mut out = Vec::new();
    loop {
        // The object in the most overlaps still unsaid.
        let mut count: HashMap<String, usize> = HashMap::new();
        for (k, v) in overlaps.iter().enumerate() {
            if left[k] {
                let (a, b) = pair(v);
                *count.entry(a).or_default() += 1;
                *count.entry(b).or_default() += 1;
            }
        }
        let Some((host, n)) = count.into_iter().max_by(|x, y| x.1.cmp(&y.1).then(y.0.cmp(&x.0))) else { break };
        if n < MANY {
            break;
        }
        let mut items = Vec::new();
        let mut names = Vec::new();
        for (k, v) in overlaps.iter().enumerate() {
            if !left[k] {
                continue;
            }
            let (a, b) = pair(v);
            let other = if a == host { b } else if b == host { a } else { continue };
            left[k] = false;
            let size = v["region"]["size"].as_array().map(|s| s.iter().map(|x| fmt_len(x.as_f64().unwrap_or(0.0) as f32)).collect::<Vec<_>>().join(" x ")).unwrap_or_default();
            let free = match (v["move"].as_str(), v["push"].get(0)) {
                (Some(m), Some(p)) => {
                    let d = p["direction"].as_array().map(|d| Vec3::new(d[0].as_f64().unwrap_or(0.0) as f32, d[1].as_f64().unwrap_or(0.0) as f32, d[2].as_f64().unwrap_or(0.0) as f32)).unwrap_or(Vec3::ZERO);
                    let t = p["distance"].as_f64().unwrap_or(0.0) as f32;
                    // The push is for `move`; said for the other one.
                    let d = if m == other { d } else { -d };
                    format!("; free: move it {} {}", fmt_dir(d), fmt_len(t))
                }
                _ => String::new(),
            };
            items.push(format!("{other} ({size}{free})"));
            names.push(other);
        }
        // The first few with their sizes and ways apart, then only a count
        // (`check --json` has them all): a wall with 43 things in it made a
        // line of 2,500 characters that hid the real problems below it.
        let shown = items.len().min(SHOW_FIRST);
        let more = if items.len() > shown { format!(" and {} more (all in check --json)", items.len() - shown) } else { String::new() };
        let call = set_into_names(&names, all);
        // A long call in full in check --json, not in the sentence.
        let said = if call.len() > SHOW_NAMES {
            format!("{}, ... {} more; the whole call is in check --json, setIntoCalls", call[..SHOW_NAMES].join(", "), call.len() - SHOW_NAMES)
        } else {
            call.join(", ")
        };
        out.push(format!(
            "{host} overlaps {} things: {}{more}. If they are set in on purpose (beams in a wall, axles through a frame, a door in its doorway), one call says so: .setInto({said}) on {host}",
            items.len(),
            items[..shown].join(", "),
        ));
        let names: Vec<String> = call.iter().map(|q| serde_json::from_str::<String>(q).unwrap_or_default()).collect();
        calls.push(json!({ "object": host, "setInto": names }));
    }
    out.extend(lines.into_iter().enumerate().filter(|(k, _)| left[*k]).map(|(_, l)| l));
    (out, calls)
}

/// Whether an overlap (its region `r`) of two objects (boxes `a`, `b`) looks
/// built in: one goes into or through the other. Across its thinnest side the
/// region goes all the way through one of them (a frame's beam through a
/// wall's thickness, a floor resting in the frame, a shaft through a pinion),
/// or along every axis it spans one of them (a hoop round a tub, grain in a
/// hopper). A sack sunk 3 cm into a floor goes through neither: that one may
/// be a mistake.
pub fn built_in(r: &crate::bounds::Aabb, a: &crate::bounds::Aabb, b: &crate::bounds::Aabb) -> bool {
    if r.is_empty() || a.is_empty() || b.is_empty() {
        return false;
    }
    let (rs, sa, sb) = (r.size(), a.size(), b.size());
    let spans = |k: usize| rs[k] >= sa[k] * 0.9 || rs[k] >= sb[k] * 0.9;
    let thin = (0..3).min_by(|&x, &y| rs[x].total_cmp(&rs[y])).unwrap_or(0);
    spans(thin) || (0..3).all(spans)
}

/// The overlaps that look built in, short: each object in two or more of them
/// in one line with the others' names and the one `setInto` call that marks
/// them all meant; at most a dozen lines, the rest counted. Also the calls.
fn grouped_built_in(built: &[Value], lines: &[String], all: &[String]) -> (Vec<String>, Vec<Value>) {
    const MOST: usize = 12;
    let pair = |v: &Value| (v["a"].as_str().unwrap_or("").to_string(), v["b"].as_str().unwrap_or("").to_string());
    let mut left = vec![true; built.len()];
    let mut out = Vec::new();
    let mut calls = Vec::new();
    loop {
        let mut count: HashMap<String, usize> = HashMap::new();
        for (k, v) in built.iter().enumerate() {
            if left[k] {
                let (a, b) = pair(v);
                *count.entry(a).or_default() += 1;
                *count.entry(b).or_default() += 1;
            }
        }
        let Some((host, n)) = count.into_iter().max_by(|x, y| x.1.cmp(&y.1).then(y.0.cmp(&x.0))) else { break };
        if n < 2 {
            break;
        }
        let mut names = Vec::new();
        for (k, v) in built.iter().enumerate() {
            if !left[k] {
                continue;
            }
            let (a, b) = pair(v);
            let other = if a == host { b } else if b == host { a } else { continue };
            left[k] = false;
            names.push(other);
        }
        let call = set_into_names(&names, all);
        let said = if call.len() > SHOW_NAMES { format!("{}, ... {} more (check --json, setIntoCalls)", call[..SHOW_NAMES].join(", "), call.len() - SHOW_NAMES) } else { call.join(", ") };
        out.push(format!("{host}: {n} things go into or through it; if meant: .setInto({said}) on {host}"));
        calls.push(json!({ "object": host, "setInto": call.iter().map(|q| serde_json::from_str::<String>(q).unwrap_or_default()).collect::<Vec<_>>() }));
    }
    for (k, v) in built.iter().enumerate() {
        if left[k] {
            let (a, b) = pair(v);
            let _ = &lines[k];
            out.push(format!("{a} and {b}; if meant: .setInto({b:?}) on {a}"));
            calls.push(json!({ "object": a, "setInto": [b] }));
        }
    }
    if out.len() > MOST {
        let more = out.len() - MOST;
        out.truncate(MOST);
        out.push(format!("and {more} more (all in check --json: overlaps with builtIn, setIntoCalls)"));
    }
    (out, calls)
}

/// The overlaps on purpose, with each object in three or more of them said in
/// one line by names alone (they need no fixing), and a scatter's copies as
/// one name ("pebble_* (40 copies)": a ground with 80 pebbles sunk into it
/// took 80 lines).
fn grouped_meant(meant: &[Value], lines: Vec<String>) -> Vec<String> {
    const MANY: usize = 3;
    let pair = |v: &Value| (v["a"].as_str().unwrap_or("").to_string(), v["b"].as_str().unwrap_or("").to_string());
    // "pebble_12" -> "pebble" (a copy's pattern), else None.
    let base = |n: &str| n.rsplit_once('_').filter(|(_, k)| !k.is_empty() && k.bytes().all(|c| c.is_ascii_digit())).map(|(b, _)| b.to_string());
    let mut left = vec![true; meant.len()];
    let mut out = Vec::new();
    loop {
        let mut count: HashMap<String, usize> = HashMap::new();
        for (k, v) in meant.iter().enumerate() {
            if left[k] {
                let (a, b) = pair(v);
                *count.entry(a).or_default() += 1;
                *count.entry(b).or_default() += 1;
            }
        }
        let Some((host, n)) = count.into_iter().max_by(|x, y| x.1.cmp(&y.1).then(y.0.cmp(&x.0))) else { break };
        if n < MANY {
            break;
        }
        // The others, copies of one pattern counted together, in order.
        let mut names: Vec<(String, usize, String)> = Vec::new();
        for (k, v) in meant.iter().enumerate() {
            if !left[k] {
                continue;
            }
            let (a, b) = pair(v);
            let other = if a == host { b } else if b == host { a } else { continue };
            left[k] = false;
            let key = base(&other).map_or(other.clone(), |b| format!("{b}_*"));
            match names.iter_mut().find(|x| x.0 == key) {
                Some(x) => x.1 += 1,
                None => names.push((key, 1, other)),
            }
        }
        let said: Vec<String> = names.into_iter().map(|(k, c, first)| if c > 1 { format!("{k} ({c})") } else { first }).collect();
        out.push(format!("{host} and {n} others: {}", said.join(", ")));
    }
    out.extend(lines.into_iter().enumerate().filter(|(k, _)| left[*k]).map(|(_, l)| l));
    out
}

/// A body's own fingerprint: what its field works out (not how its registers
/// are numbered, so the same object in a changed scene gives the same one),
/// its box and how exact its field is.
fn body_id(b: &Body) -> [u8; 16] {
    use std::hash::{Hash, Hasher};
    let one = |salt: u8| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        salt.hash(&mut h);
        b.tape.fingerprint(None, &mut h);
        for v in [b.bounds.min.to_array(), b.bounds.max.to_array()].concat().into_iter().chain([b.lip, b.lip_in, b.stretch, b.voxel]) {
            v.to_bits().hash(&mut h);
        }
        h.finish()
    };
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&one(1).to_le_bytes());
    out[8..].copy_from_slice(&one(2).to_le_bytes());
    out
}

/// A pair's relation as bytes, to keep (see `relation_from`).
fn relation_bytes(r: &Relation) -> Vec<u8> {
    let mut f: Vec<f32> = Vec::new();
    let gap = |f: &mut Vec<f32>, g: &spatial::Gap| {
        f.extend([g.lower, g.upper]);
        f.extend(g.point_a.to_array());
        f.extend(g.point_b.to_array());
    };
    let tag = match r {
        Relation::Apart { gap: g } => {
            gap(&mut f, g);
            0u8
        }
        Relation::Touching { gap: g, at } => {
            gap(&mut f, g);
            f.extend(at.to_array());
            1
        }
        Relation::Overlapping { overlap, push } => {
            f.push(overlap.thickness);
            f.extend(overlap.deepest.to_array());
            f.push(overlap.volume);
            f.extend(overlap.bounds.min.to_array());
            f.extend(overlap.bounds.max.to_array());
            for (d, t) in push {
                f.extend(d.to_array());
                f.push(*t);
            }
            2
        }
    };
    let mut out = vec![tag];
    for v in f {
        out.extend(v.to_le_bytes());
    }
    out
}

/// A relation kept by `relation_bytes`.
fn relation_from(b: &[u8]) -> Option<Relation> {
    let (&tag, rest) = b.split_first()?;
    if rest.len() % 4 != 0 {
        return None;
    }
    let f: Vec<f32> = rest.chunks(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let v = |k: usize| Vec3::new(f[k], f[k + 1], f[k + 2]);
    let gap = || spatial::Gap { lower: f[0], upper: f[1], point_a: v(2), point_b: v(5) };
    Some(match tag {
        0 if f.len() == 8 => Relation::Apart { gap: gap() },
        1 if f.len() == 11 => Relation::Touching { gap: gap(), at: v(8) },
        2 if f.len() >= 11 && (f.len() - 11) % 4 == 0 => Relation::Overlapping {
            overlap: spatial::Overlap { thickness: f[0], deepest: v(1), volume: f[4], bounds: Aabb::new(v(5), v(8)) },
            push: (11..f.len()).step_by(4).map(|k| (v(k), f[k + 3])).collect(),
        },
        _ => return None,
    })
}

/// CODETO3D_TIMES=1: a pair whose "held inside" took over a second, said when done.
struct Said(bool, crate::Watch, String);

impl Drop for Said {
    fn drop(&mut self) {
        if self.0 && self.1.secs() >= 1.0 {
            eprintln!("check:   held inside? {}: {:.2}s", self.2, self.1.secs());
        }
    }
}

/// A gap this small to something held up counts as held (hanging or resting
/// there), not floating.
const HAIR: f32 = 0.005;
/// ... and at most this much of the thing's size.
const HAIR_OF_SIZE: f32 = 0.04;
/// A rope or pinned cloth this near something held up hangs from it (its
/// ends and pins are fixed in the air where they were given).
const PIN_REACH: f32 = 0.02;

pub struct CheckOptions {
    /// Touching distance (default: half the finer voxel of each pair).
    pub tolerance: Option<f32>,
    /// Gaps up to this are reported as near misses (default: a sixth of the
    /// smaller object's size, at most 10 cm).
    pub near: Option<f32>,
}

/// The whole-scene check: every pair of objects close enough to matter, and
/// every object that touches nothing.
pub fn check(scene: &Scene, mats: &Materials, opts: &CheckOptions) -> Result<Value> {
    let times = std::env::var_os("CODETO3D_TIMES").is_some();
    let watch = crate::Watch::start();
    let mut last = 0.0;
    let mut lap = |what: &str| {
        if times {
            let now = watch.secs();
            eprintln!("check: {what}: {:.2}s", now - last);
            last = now;
        }
    };
    let w = World::new(scene, mats, false)?;
    lap(&format!("{} bodies", w.bodies.len()));
    // A floor at y = 0 (`ground: false` in the scene's settings: none).
    let ground = scene.settings.has_ground();
    let n = w.bodies.len();
    let size = |i: usize| {
        let b = &w.bodies[i].bounds;
        if b.is_empty() { 0.0 } else { b.size().max_element() }
    };
    let near_of = |i: usize, j: usize| opts.near.unwrap_or_else(|| (size(i).min(size(j)) / 6.0).min(0.1));
    let tol_of = |i: usize, j: usize| opts.tolerance.map(clamp_tol).unwrap_or_else(|| w.tol(i, j));
    // Pairs whose boxes come within their near distance.
    let mut pairs = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            let (a, b) = (&w.bodies[i].bounds, &w.bodies[j].bounds);
            if a.is_empty() || b.is_empty() {
                continue;
            }
            if !a.expand(near_of(i, j) + tol_of(i, j)).intersect(b).is_empty() {
                pairs.push((i, j));
            }
        }
    }
    let nested = |i: usize, j: usize| {
        let (a, b) = (&w.bodies[i].object, &w.bodies[j].object);
        b.starts_with(&format!("{a}/")) || a.starts_with(&format!("{b}/"))
    };
    // Overlaps on purpose: `setInto` (an object's own, or a group's for all in
    // it; "*": into anything), and the objects in one `layered` group with
    // each other. `named`: only those set into a thing by its name (a pair
    // set into each other that ends up just apart counts as joined; not one
    // set into everything).
    let marks = Marks::new(scene);
    let meant = |i: usize, j: usize| marks.meant(&w.bodies[i].object, &w.bodies[j].object, false);
    let meant_named = |i: usize, j: usize| marks.meant(&w.bodies[i].object, &w.bodies[j].object, true);
    if times {
        eprintln!("check: {} pairs close enough to check, measuring", pairs.len());
    }
    // The biggest first (by the room the two boxes share), so one slow pair
    // does not run alone at the end.
    let cost = |&(i, j): &(usize, usize)| {
        let (a, b) = (&w.bodies[i].bounds, &w.bodies[j].bounds);
        let s = a.expand(near_of(i, j) + tol_of(i, j)).intersect(b).size();
        (w.bodies[i].tape.len() + w.bodies[j].tape.len()) as f32 * (s.x * s.y + s.y * s.z + s.z * s.x)
    };
    let mut order: Vec<usize> = (0..pairs.len()).collect();
    order.sort_by(|&x, &y| cost(&pairs[y]).total_cmp(&cost(&pairs[x])));
    // CODETO3D_TIMES=1: each pair slower than a second as it is done, with its steps.
    let done = std::sync::atomic::AtomicUsize::new(0);
    // Each pair is kept on disk under both bodies' own fingerprints and how it
    // is measured: a check again after an edit (or after `inspect`) measures
    // only the pairs where something changed.
    let used: Vec<bool> = {
        let mut u = vec![false; n];
        for &(i, j) in &pairs {
            u[i] = true;
            u[j] = true;
        }
        u
    };
    let ids: Vec<Option<[u8; 16]>> = crate::par::par_map(&(0..n).collect::<Vec<_>>(), |&i| used[i].then(|| body_id(&w.bodies[i])));
    let kept_hits = std::sync::atomic::AtomicUsize::new(0);
    let measured = crate::par::par_map_in_order(&order, |&o| {
        let (i, j) = pairs[o];
        let w0 = crate::Watch::start();
        // The ways apart only for overlaps that may be mistakes; gaps only up
        // to where they would be news.
        let push = !nested(i, j) && !meant(i, j);
        let (tol, far) = (tol_of(i, j), near_of(i, j) + tol_of(i, j));
        let at = match (ids[i], ids[j]) {
            (Some(a), Some(b)) => crate::kept::key(&[b"check pair 2", &a, &b, &tol.to_le_bytes(), &far.to_le_bytes(), &[push as u8]]),
            _ => None,
        };
        if let Some(r) = at.as_deref().and_then(crate::kept::load_bytes).and_then(|b| relation_from(&b)) {
            kept_hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return (o, r, [0.0; 4]);
        }
        let busy = crate::par::Busy::start();
        // (No ways apart for one plainly set into the other: they would not be said.)
        let (bi, bj) = (w.bodies[i].bounds, w.bodies[j].bounds);
        let (r, t) = spatial::relate_within_if(&w.bodies[i], &w.bodies[j], Vec3::ZERO, tol, &|ov| push && !built_in(&ov.bounds, &bi, &bj), far);
        drop(busy);
        if let Some(at) = &at {
            crate::kept::save_bytes(at, &relation_bytes(&r));
        }
        let k = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if times && w0.secs() >= 1.0 {
            let kind = match r { Relation::Apart { .. } => "apart", Relation::Touching { .. } => "touching", Relation::Overlapping { .. } => "overlapping" };
            eprintln!(
                "check:   [{k}/{}] {} + {} ({kind}): {:.2}s (gap {:.2}, deepest {:.2}, volume {:.2}, ways apart {:.2})",
                pairs.len(), w.bodies[i].path, w.bodies[j].path, w0.secs(), t[0], t[1], t[2], t[3]
            );
        }
        (o, r, t)
    });
    let mut rels: Vec<Option<(Relation, spatial::RelateTimes)>> = vec![None; pairs.len()];
    for (o, r, t) in measured {
        rels[o] = Some((r, t));
    }
    let rels: Vec<(Relation, spatial::RelateTimes)> = rels.into_iter().map(|r| r.expect("every pair measured")).collect();
    if times {
        let sum = rels.iter().fold([0.0f64; 4], |s, r| std::array::from_fn(|k| s[k] + r.1[k]));
        eprintln!(
            "check:   all pairs, summed over cores: gap {:.2}s, deepest {:.2}s, volume {:.2}s, ways apart {:.2}s ({} kept from before)",
            sum[0],
            sum[1],
            sum[2],
            sum[3],
            kept_hits.load(std::sync::atomic::Ordering::Relaxed)
        );
    }
    let rels: Vec<Relation> = rels.into_iter().map(|r| r.0).collect();
    lap(&format!("{} pairs", pairs.len()));
    let (mut meant_overlaps, mut meant_lines) = (Vec::new(), Vec::new());
    // Who touches (or reaches into) whom.
    let mut contact = vec![Vec::new(); n];
    let (mut overlaps, mut nested_overlaps, mut touches) = (Vec::new(), Vec::new(), Vec::new());
    // Overlaps that look built in (one goes into or through the other), apart
    // from those that look like mistakes.
    let (mut built, mut built_lines) = (Vec::new(), Vec::new());
    let mut near: Vec<(usize, usize, f32, Value)> = Vec::new();
    let mut lines = Vec::new();
    let mut nested_lines = Vec::new();
    let mut touch_names = Vec::new();
    // Objects with a skeleton, by path, and the overlaps between their
    // children (how many, and which children).
    let rigged: std::collections::HashSet<String> = {
        fn walk(objs: &[Object], parent: &str, out: &mut std::collections::HashSet<String>) {
            for o in objs {
                let path = object_path(parent, &o.name);
                if o.skeleton.is_some() && !o.layered {
                    out.insert(path.clone());
                }
                walk(&o.children, &path, out);
            }
        }
        let mut out = std::collections::HashSet::new();
        walk(&scene.objects, "", &mut out);
        out
    };
    let mut in_rigged: std::collections::BTreeMap<String, (usize, Vec<String>)> = Default::default();
    for (&(i, j), rel) in pairs.iter().zip(&rels) {
        let tol = tol_of(i, j);
        match rel {
            Relation::Overlapping { .. } => {
                contact[i].push(j);
                contact[j].push(i);
                let (mut v, s) = report_relation(&w, i, j, tol, rel.clone());
                v["says"] = json!(s);
                let rope_end = matches!(rel, Relation::Overlapping { overlap, .. } if marks.rope_end(&w.bodies[i].object, &w.bodies[j].object, overlap.deepest));
                if nested(i, j) {
                    nested_overlaps.push(v);
                    nested_lines.push(s);
                } else if meant(i, j) {
                    meant_overlaps.push(v);
                    meant_lines.push(s);
                } else if rope_end {
                    // (The ways apart are no use here.)
                    let s = format!("{} and {} overlap where the rope ends (an end in what it hangs from)", w.bodies[i].path, w.bodies[j].path);
                    v["says"] = json!(s);
                    v["ropeEnd"] = json!(true);
                    meant_overlaps.push(v);
                    meant_lines.push(s);
                } else if matches!(rel, Relation::Overlapping { overlap, .. } if built_in(&overlap.bounds, &w.bodies[i].bounds, &w.bodies[j].bounds)) {
                    v["builtIn"] = json!(true);
                    built.push(v);
                    built_lines.push(s);
                } else {
                    overlaps.push(v);
                    lines.push(s);
                    // Parts of one rigged object (a robot's hips, thighs and
                    // rods) set into each other: counted for a hint.
                    let parent = |k: usize| w.bodies[k].object.rsplit_once('/').map(|(p, _)| p.to_string());
                    if let (Some(p), Some(q)) = (parent(i), parent(j)) {
                        if p == q && rigged.contains(&p) {
                            let e = in_rigged.entry(p).or_default();
                            for k in [i, j] {
                                let name = w.bodies[k].object.rsplit('/').next().unwrap_or_default().to_string();
                                if !e.1.contains(&name) {
                                    e.1.push(name);
                                }
                            }
                            e.0 += 1;
                        }
                    }
                }
            }
            Relation::Touching { at, .. } => {
                contact[i].push(j);
                contact[j].push(i);
                touch_names.push(format!("{} + {}", w.bodies[i].path, w.bodies[j].path));
                touches.push(json!({ "a": w.bodies[i].path, "b": w.bodies[j].path, "at": v3(*at),
                    "says": format!("{} and {} touch at {}", w.bodies[i].path, w.bodies[j].path, fmt_point(*at)) }));
            }
            Relation::Apart { gap } => {
                // The best estimate of the gap: the real surface points when found.
                let g = if gap.upper.is_finite() { gap.upper } else { gap.lower };
                if g <= near_of(i, j) {
                    near.push((i, j, g, gap_json(gap, tol)));
                }
            }
        }
    }
    // Held inside another without touching it: a liquid in its glass, sand in an
    // hourglass. It sits wholly within the other's box and, moved down or
    // sideways, meets it within the near-miss distance. Also a pair set into each other
    // on purpose (`setInto`) that ends up just apart. Both count as joined: not
    // floating, not a near miss.
    lap("overlaps and touches");
    let (mut inside, mut inside_lines) = (Vec::new(), Vec::new());
    let within = |a: usize, b: usize| {
        let (ia, ob) = (&w.bodies[a].bounds, w.bodies[b].bounds.expand(tol_of(a, b)));
        ia.min.cmpge(ob.min).all() && ia.max.cmple(ob.max).all()
    };
    // Walled in: moved down, or sideways along X or Z either way, it meets
    // the other within the near-miss distance (a liquid in a glass; not a
    // crystal on a table, nor a jar's contents in the shelf around the jar).
    // `quick_only`: only the quick answers (a pair set into each other on
    // purpose is joined anyway; only the words differ).
    let held_in = |a: usize, b: usize, quick_only: bool| {
        let reach = near_of(a, b);
        let tol = tol_of(a, b);
        // Quick answers first (the exact slides of a saddle against a horse
        // in five ways took 3.5 minutes): moved all the way it is in it, so it
        // met it on the way; or the way is proven clear, so it never does.
        let quick = |dir: Vec3| {
            if spatial::overlapping(&w.bodies[b], &w.bodies[a], dir * reach, tol) {
                return Some(true);
            }
            if spatial::clear_sweep(&w.bodies[b], &w.bodies[a], Vec3::ZERO, dir * reach, tol) {
                return Some(false);
            }
            None
        };
        if !within(a, b) {
            return false;
        }
        // Every way's quick answer before any exact slide: one way proven clear
        // settles it.
        let ways = [-Vec3::Y, Vec3::X, -Vec3::X, Vec3::Z, -Vec3::Z];
        let mut open = Vec::new();
        for dir in ways {
            match quick(dir) {
                Some(false) => return false,
                Some(true) => {}
                None => open.push(dir),
            }
        }
        // Exact slides sideways first: down along a wall that stands beside it
        // is the slow one (a bookcase 5 mm from a tower wall: 20 s), and one
        // way sideways that never meets it settles it.
        if quick_only && !open.is_empty() {
            return false;
        }
        open.sort_by_key(|d| d.y != 0.0);
        // Each way on its own core, and a grid of rays first where a shape is
        // bumpy (`slide_placing`).
        let meets = |dir: &Vec3| slide_placing(&w.bodies[b], &w.bodies[a], Vec3::ZERO, *dir, reach, tol).is_some_and(|t| t >= 0.0 && t <= reach);
        match open.split_first() {
            None => true,
            Some((first, rest)) => meets(first) && crate::par::par_map(rest, meets).into_iter().all(|x| x),
        }
    };
    // (Each pair's slides on its own core: one at a time they were most of
    // a big scene's check after the pairs.)
    let joined: Vec<Option<((usize, usize), String)>> = crate::par::par_map(&near, |&(i, j, g, _)| {
        let wh = crate::Watch::start();
        let _said = Said(times, wh, format!("{} + {}", w.bodies[i].path, w.bodies[j].path));
        // Kept like the pairs: by both bodies (a slow one took 5 s).
        let quick_only = meant_named(i, j);
        let held_in = |a: usize, b: usize| {
            let at = match (ids[a], ids[b]) {
                (Some(x), Some(y)) => crate::kept::key(&[b"check held in 2", &x, &y, &near_of(a, b).to_le_bytes(), &tol_of(a, b).to_le_bytes(), &[quick_only as u8]]),
                _ => None,
            };
            if let Some(&[k]) = at.as_deref().and_then(crate::kept::load_bytes).as_deref() {
                return k == 1;
            }
            let r = held_in(a, b, quick_only);
            if let Some(at) = &at {
                crate::kept::save_bytes(at, &[r as u8]);
            }
            r
        };
        if held_in(i, j) {
            Some(((i, j), format!("{} sits inside {}, {} from it", w.bodies[i].path, w.bodies[j].path, fmt_len(g))))
        } else if held_in(j, i) {
            Some(((j, i), format!("{} sits inside {}, {} from it", w.bodies[j].path, w.bodies[i].path, fmt_len(g))))
        } else if meant_named(i, j) {
            Some(((i, j), format!("{} and {} are set into each other on purpose but {} apart", w.bodies[i].path, w.bodies[j].path, fmt_len(g))))
        } else {
            None
        }
    });
    let mut joined = joined.into_iter();
    near.retain(|&(i, j, g, _)| {
        let Some((pair, line)) = joined.next().flatten() else { return true };
        contact[i].push(j);
        contact[j].push(i);
        inside.push(json!({ "object": w.bodies[pair.0].path, "in": w.bodies[pair.1].path, "gap": num(g), "says": line }));
        inside_lines.push(line);
        false
    });
    lap("held inside");
    // A near miss is news only when nothing joins the two already: not when both
    // touch the same thing (a table and the floor, both on a rug), nor when a parent
    // or child of one is nearer the other (a flower in a vase, near the table).
    let gap_of = |i: usize, j: usize| near.iter().find(|x| (x.0, x.1) == (i, j) || (x.0, x.1) == (j, i)).map(|x| x.2);
    // Resting on the ground (or below it): a floor, a wall. Chains through those
    // join everything, so they do not count.
    let grounded = |i: usize| ground && !w.bodies[i].bounds.is_empty() && w.bodies[i].bounds.min.y <= tol_of(i, i);
    // Joined through a chain of things off the ground (a stack of plates).
    let chained = |i: usize, j: usize| {
        let mut seen = vec![false; n];
        let mut todo = vec![i];
        seen[i] = true;
        while let Some(k) = todo.pop() {
            for &c in &contact[k] {
                if c == j {
                    return true;
                }
                if !seen[c] && !grounded(c) {
                    seen[c] = true;
                    todo.push(c);
                }
            }
        }
        false
    };
    let shadowed = |i: usize, j: usize, g: f32| {
        chained(i, j)
            || contact[i].iter().any(|c| contact[j].contains(c))
            || [(i, j), (j, i)].iter().any(|&(x, y)| {
                contact[x].iter().any(|&f| nested(x, f) && (contact[f].contains(&y) || gap_of(f, y).is_some_and(|h| h < g)))
            })
    };
    let keep: Vec<bool> = near.iter().map(|&(i, j, g, _)| !shadowed(i, j, g)).collect();
    let mut near: Vec<_> = near.into_iter().zip(keep).filter(|x| x.1).map(|x| x.0).collect();
    near.sort_by(|x, y| x.2.total_cmp(&y.2));
    let mut gap_lines = Vec::new();
    let mut gaps = Vec::new();
    for (i, j, d, g) in near {
        let exact = g["exact"].as_bool().unwrap_or(false);
        let line = format!("{} and {} almost touch: {}{} apart", w.bodies[i].path, w.bodies[j].path, if exact { "" } else { "about " }, fmt_len(d));
        gaps.push(json!({ "a": w.bodies[i].path, "b": w.bodies[j].path, "gap": g, "says": line }));
        gap_lines.push(line);
    }
    lap("near misses");

    // Floating: groups of things that touch each other, none of which reaches the
    // ground (y = 0) or anything that does. A table hanging in the air with cups on
    // it floats as one.
    let solid = |i: usize| !w.bodies[i].bounds.is_empty();
    let low_tol = |i: usize| opts.tolerance.map(clamp_tol).unwrap_or_else(|| default_tol(w.bodies[i].voxel));
    // With no ground (a space station), nothing floats: there is no down.
    let mut held = vec![!ground; n];
    let mut queue: Vec<usize> = (0..n).filter(|&i| ground && solid(i) && w.bodies[i].bounds.min.y <= low_tol(i)).collect();
    for &i in &queue {
        held[i] = true;
    }
    // A cloth pinned to something hangs from its pins: held, but it holds
    // nothing else up (a curtain does not carry its rod). Pinned to nothing
    // (in the air), it floats like anything else.
    let pinned: Vec<String> = {
        let mut entries = Vec::new();
        crate::place::flatten(&scene.objects, "", &mut Vec::new(), &mut entries);
        entries
            .iter()
            .filter(|e| crate::place::get(&scene.objects, &e.chain).cloth.as_ref().is_some_and(|c| c.pin.as_deref().is_some_and(|p| p != "none") || c.pin_points.is_some() || c.gather.is_some()))
            .map(|e| e.path.clone())
            .collect()
    };
    for i in 0..n {
        if pinned.contains(&w.bodies[i].object) && !contact[i].is_empty() {
            held[i] = true;
        }
    }
    // Ropes (held at both ends) and pinned cloths (held at their pins) a
    // little off what holds them hang there all the same: a curtain 5 mm in
    // front of its rod was said to float, one 3 mm off only "a hair" from it.
    let anchored: Vec<String> = {
        let mut entries = Vec::new();
        crate::place::flatten(&scene.objects, "", &mut Vec::new(), &mut entries);
        entries.iter().filter(|e| crate::place::get(&scene.objects, &e.chain).rope.is_some()).map(|e| e.path.clone()).chain(pinned.iter().cloned()).collect()
    };
    loop {
        while let Some(i) = queue.pop() {
            for &j in &contact[i] {
                if !held[j] {
                    held[j] = true;
                    queue.push(j);
                }
            }
        }
        let box_gap = |a: &Aabb, b: &Aabb| (a.min - b.max).max(b.min - a.max).max(Vec3::ZERO).length();
        let mut more = false;
        for i in 0..n {
            if held[i] || !solid(i) || !anchored.contains(&w.bodies[i].object) {
                continue;
            }
            let near = (0..n).any(|j| {
                j != i
                    && held[j]
                    && solid(j)
                    && w.bodies[j].object != w.bodies[i].object
                    && !pinned.contains(&w.bodies[j].object)
                    && box_gap(&w.bodies[i].bounds, &w.bodies[j].bounds) <= PIN_REACH
                    && spatial::gap(&w.bodies[i], &w.bodies[j], Vec3::ZERO, tol_of(i, j)).upper <= PIN_REACH
            });
            if near {
                held[i] = true;
                queue.push(i);
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    let mut floating = Vec::new();
    let mut float_lines = Vec::new();
    let (mut hair, mut hair_lines) = (Vec::new(), Vec::new());
    let mut grouped = vec![false; n];
    let mut by_top: Vec<usize> = (0..n).filter(|&j| solid(j)).collect();
    by_top.sort_by(|&x, &y| w.bodies[y].bounds.max.y.total_cmp(&w.bodies[x].bounds.max.y));
    for i0 in 0..n {
        if held[i0] || grouped[i0] || !solid(i0) {
            continue;
        }
        // The whole group that touches i0.
        let mut group = vec![i0];
        grouped[i0] = true;
        let mut k = 0;
        while k < group.len() {
            for &j in &contact[group[k]] {
                if !grouped[j] && !held[j] {
                    grouped[j] = true;
                    group.push(j);
                }
            }
            k += 1;
        }
        // Pinned cloths it touches (held up themselves, holding nothing up).
        let mut by_cloth: Vec<&str> = group.iter().flat_map(|&i| contact[i].iter().copied()).filter(|&j| held[j] && pinned.contains(&w.bodies[j].object)).map(|j| w.bodies[j].path.as_str()).collect();
        by_cloth.sort_unstable();
        by_cloth.dedup();
        group.sort();
        // Within `lim`.
        let nearest_within = |lim: f32| {
            let box_gap = |a: &Aabb, b: &Aabb| (a.min - b.max).max(b.min - a.max).max(Vec3::ZERO).length();
            let mut cands: Vec<(f32, usize, usize)> = Vec::new();
            for &i in &group {
                for j in 0..n {
                    if group.contains(&j) || !solid(j) || !held[j] || pinned.contains(&w.bodies[j].object) {
                        continue;
                    }
                    let d = box_gap(&w.bodies[i].bounds, &w.bodies[j].bounds);
                    if d < lim {
                        cands.push((d, i, j));
                    }
                }
            }
            cands.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut best: Option<(f32, usize, usize, Vec3)> = None;
            for &(d, i, j) in cands.iter().take(24) {
                if best.is_some_and(|b| d >= b.0) {
                    break;
                }
                let g = spatial::gap(&w.bodies[i], &w.bodies[j], Vec3::ZERO, tol_of(i, j));
                if g.upper.is_finite() && g.point_a.is_finite() && g.point_b.is_finite() && g.upper < lim && best.is_none_or(|b| g.upper < b.0) {
                    let dir = (g.point_b - g.point_a).normalize_or_zero();
                    if dir != Vec3::ZERO {
                        best = Some((g.upper, i, j, dir));
                    }
                }
            }
            best
        };
        // A hair from something held up (a weight 4.5 mm under its rope, a
        // cobweb 1 mm off a wall): it hangs or rests there, as near as the
        // model needs; said, but not floating.
        if let Some((g, i, j, _)) = nearest_within(HAIR * 1.01) {
            // (And small for its size: a ball 2 mm beside a glass floats.)
            if g <= HAIR.min(size(i) * HAIR_OF_SIZE) {
                let line = format!(
                    "{} is {} from {}, which holds it up (counts as held; move it {} closer if they should touch)",
                    w.bodies[i].path,
                    fmt_len(g),
                    w.bodies[j].path,
                    fmt_len(g)
                );
                let all: Vec<&str> = group.iter().map(|&i| w.bodies[i].path.as_str()).collect();
                hair.push(json!({ "object": w.bodies[i].path, "objects": all, "by": w.bodies[j].path, "gap": num(g), "says": line }));
                hair_lines.push(line);
                continue;
            }
        }
        // How far the group would drop straight down, and onto what.
        let bottom = group.iter().map(|&i| w.bodies[i].bounds.min.y).fold(f32::INFINITY, f32::min);
        let mut best: Option<(f32, usize, usize)> = None;
        let wg = crate::Watch::start();
        for &i in &group {
            let b = &w.bodies[i];
            // Highest first: the first thing it would land on usually rules out the rest.
            for &j in &by_top {
                if group.contains(&j) || !solid(j) || w.bodies[j].bounds.min.y >= b.bounds.max.y || pinned.contains(&w.bodies[j].object) {
                    continue;
                }
                let tol = tol_of(i, j);
                let limit = best.map_or(bottom + 1.0, |x| x.0);
                if let Some(t) = slide(&w.bodies[j], b, Vec3::ZERO, -Vec3::Y, limit, tol) {
                    if t >= 0.0 && best.is_none_or(|(bt, _, _)| t < bt) {
                        best = Some((t, i, j));
                    }
                }
            }
        }
        if times && wg.secs() >= 1.0 {
            eprintln!("check:   where {} would land: {:.2}s", w.bodies[i0].path, wg.secs());
        }
        let (drop, lands, on) = match best {
            // A floor whose top is at y = 0 ties with the ground: name the floor.
            Some((t, i, j)) if t <= bottom + tol_of(i, j) => (t, i, Some(w.bodies[j].path.clone())),
            _ => (bottom, *group.iter().min_by(|&&x, &&y| w.bodies[x].bounds.min.y.total_cmp(&w.bodies[y].bounds.min.y)).unwrap(), None),
        };
        let others: Vec<&str> = group.iter().filter(|&&i| i != lands).map(|&i| w.bodies[i].path.as_str()).collect();
        let mut who = if others.is_empty() {
            format!("{} touches nothing", w.bodies[lands].path)
        } else {
            format!("{} (with {} touching it) touches nothing else", w.bodies[lands].path, others.join(", "))
        };
        if !by_cloth.is_empty() {
            who = format!("{who} but {} (a pinned cloth, which holds nothing up)", by_cloth.join(", "));
        }
        // Something held up much nearer than the drop, another way (knobs
        // 6 mm in front of a jamb, 59 cm above the floor): the shortest fix
        // is to move it there.
        let nearest = nearest_within(drop * 0.5);
        let near_words = |(g, _, j, dir): (f32, usize, usize, Vec3)| {
            format!("move it {} {} to touch {}, the nearest thing held up", fmt_near_dir(dir), fmt_len(g), w.bodies[j].path)
        };
        let line = match (&on, nearest) {
            (Some(o), Some(nb)) => format!("{who}: it floats {} above {o}; the shortest fix: {} (or drop it {} to rest on {o})", fmt_len(drop), near_words(nb), fmt_len(drop)),
            (Some(o), None) => format!("{who}: it floats {} above {o} (drop it {} to rest on it)", fmt_len(drop), fmt_len(drop)),
            (None, Some(nb)) => format!("{who}: it floats {} above the ground (y = 0), with nothing under it; the shortest fix: {}", fmt_len(drop), near_words(nb)),
            (None, None) => format!("{who}: it floats {} above the ground (y = 0), with nothing under it", fmt_len(drop)),
        };
        let all: Vec<&str> = group.iter().map(|&i| w.bodies[i].path.as_str()).collect();
        let mut fl = json!({ "object": w.bodies[lands].path, "objects": all, "drop": num(drop), "onto": on, "says": line });
        if let Some((g, i, j, dir)) = nearest {
            fl["nearest"] = json!({ "object": w.bodies[i].path, "to": w.bodies[j].path, "gap": num(g), "direction": v3(dir) });
        }
        floating.push(fl);
        float_lines.push(line);
    }

    lap("floating");
    // Wholly under the ground.
    let mut below = Vec::new();
    let mut below_lines = Vec::new();
    for i in 0..n {
        let b = &w.bodies[i].bounds;
        if ground && solid(i) && b.max.y < -low_tol(i) {
            let line = format!("{} is entirely below the ground (y = 0): its top is {} under it", w.bodies[i].path, fmt_len(-b.max.y));
            below.push(json!({ "object": w.bodies[i].path, "top": num(b.max.y), "says": line }));
            below_lines.push(line);
        }
    }

    lap("below the ground");
    let tol_words = match opts.tolerance {
        Some(t) => format!("closer than {} counts as touching", fmt_len(clamp_tol(t))),
        None => {
            let ts: Vec<f32> = (0..n).filter(|&i| solid(i)).map(|i| default_tol(w.bodies[i].voxel)).collect();
            let (lo, hi) = ts.iter().fold((f32::INFINITY, 0.0f32), |(a, b), &t| (a.min(t), b.max(t)));
            if ts.is_empty() || hi - lo < 1e-7 {
                format!("closer than {} counts as touching", fmt_len(if ts.is_empty() { TOUCH } else { hi }))
            } else {
                format!("closer than {} to {} counts as touching (half the finer voxel, at most 1 mm)", fmt_len(lo), fmt_len(hi))
            }
        }
    };
    let mut text = vec![format!(
        "{} objects, {} pairs close enough to check ({tol_words}): {} overlap{}, {} touch, {} almost touch, {} float{}",
        n,
        pairs.len(),
        overlaps.len() + built.len(),
        if built.is_empty() { String::new() } else { format!(" ({} may be mistakes, {} look built in)", overlaps.len(), built.len()) },
        touches.len(),
        gaps.len(),
        floating.len(),
        if below.is_empty() { String::new() } else { format!(", {} below the ground", below.len()) }
    )];
    let all: Vec<String> = w.bodies.iter().map(|b| b.path.clone()).collect();
    let (mut lines, mut set_into_calls) = grouped_overlaps(&overlaps, lines, &all);
    // Many overlaps among one rigged object's parts are usually its joints
    // (hip into thigh into shin): one word says so for all of them.
    for (p, (count, names)) in &in_rigged {
        if *count >= 3 {
            let shown: Vec<&str> = names.iter().take(8).map(String::as_str).collect();
            let more = if names.len() > 8 { format!(" and {} more", names.len() - 8) } else { String::new() };
            lines.insert(0, format!(
                "{count} of these overlaps are between parts of {p} ({}{more}), which has a skeleton: if its parts sit into each other on purpose (joints, a hip into a thigh, a rod into its housing), say so once with .layered() on {p} (object(\"{}\", ...).layered()): overlaps among its parts are then fine, and only overlaps with other things are said",
                shown.join(", "),
                p.rsplit('/').next().unwrap_or(p)
            ));
        }
    }
    let (built_said, built_calls) = grouped_built_in(&built, &built_lines, &all);
    set_into_calls.extend(built_calls);
    let meant_lines = grouped_meant(&meant_overlaps, meant_lines);
    // The real problems first (what floats, what is lost under the ground,
    // near misses, overlaps that look like mistakes); overlaps that look
    // built in only summed up after them: 83 of them listed first buried a
    // floating door and lamp.
    let parts: [(&str, &[String]); 9] = [
        ("floating", &grouped_copies(&float_lines)),
        ("below", &grouped_copies(&below_lines)),
        ("near", &grouped_copies(&gap_lines)),
        ("overlaps", &lines),
        ("builtin", &built_said),
        ("nested", &nested_lines),
        ("setinto", &meant_lines),
        ("inside", &grouped_copies(&inside_lines)),
        ("hair", &grouped_copies(&hair_lines)),
    ];
    let mut sections = Vec::new();
    for (key, ls) in parts.iter() {
        let (key, title) = *SECTIONS.iter().find(|s| s.0 == *key).expect("a known section");
        if !ls.is_empty() {
            text.push(format!("{title}:"));
            // A long list of overlaps is cut short here (all of them with
            // --only overlaps, or in --json): the parts after it still show.
            const MOST: usize = 12;
            let shown = if key == "overlaps" && ls.len() > MOST + 2 { MOST } else { ls.len() };
            text.extend(ls[..shown].iter().map(|l| format!("- {l}")));
            if shown < ls.len() {
                text.push(format!("- and {} more lines of overlaps (all of them: check --only overlaps)", ls.len() - shown));
            }
            sections.push(json!({ "key": key, "title": title, "lines": ls }));
        }
    }
    let touch_names = grouped_copies(&touch_names);
    if !touch_names.is_empty() {
        text.push(format!("touching: {}", touch_names.join(", ")));
        sections.push(json!({ "key": "touching", "title": "touching", "lines": touch_names }));
    }
    Ok(json!({
        "objects": n,
        "pairsChecked": pairs.len(),
        "overlaps": overlaps.into_iter().chain(built).collect::<Vec<_>>(),
        "nestedOverlaps": nested_overlaps,
        "setInto": meant_overlaps,
        "inside": inside,
        "nearlyHeld": hair,
        "touching": touches,
        "nearMisses": gaps,
        "floating": floating,
        "belowGround": below,
        "summary": text,
        "sections": sections,
        "setIntoCalls": set_into_calls,
    }))
}
