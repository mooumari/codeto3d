//! Scatter: an object marked as a pattern is replaced by copies spread at random
//! over a surface, each resting on it and none overlapping anything (nor each
//! other). Runs after placement, so copies land on the placed scene. The same
//! seed always gives the same copies.

use glam::{EulerRot, Quat, Vec3};

use crate::bounds::Aabb;
use crate::check::{self, World};
use crate::ir::{Object, Scatter, Scene};
use crate::material::Materials;
use crate::kept_steps::{self, Bodies, Sig};
use crate::place::{flatten, get, get_mut, object_sdf, own_sdf, parent_world, subtree_sdf, within, Entry};
use crate::sdf::{self, Sdf};
use crate::spatial::{self, fmt_len, Body};
use crate::{euler_quat, object_path, Error, Result};

/// A small, fixed random number source (splitmix64).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// How many turns a copy may take (evenly spaced around up).
const TURNS: usize = 24;
/// Failed tries in a row before deciding there is no more room. (No limit on
/// tries in all: with one, asking for fewer copies gave up sooner, and could
/// find room for fewer than a bigger count found.)
const MISSES: u32 = 400;

/// A pattern's copies as kept: where each went and how it was turned, and why
/// there was room for fewer than asked ("" when all fit).
type Kept = (Vec<([f32; 3], [f32; 3])>, String);

/// Why spots were turned down, counted per reason.
#[derive(Default)]
struct Refused(Vec<(String, u32)>);

impl Refused {
    fn add(&mut self, why: String) {
        match self.0.iter_mut().find(|(w, _)| *w == why) {
            Some((_, n)) => *n += 1,
            None => self.0.push((why, 1)),
        }
    }

    /// The reasons, most often first (at most four), after `lead`; "" for none.
    fn told(&self, lead: &str) -> String {
        if self.0.is_empty() {
            return String::new();
        }
        let mut r: Vec<&(String, u32)> = self.0.iter().collect();
        r.sort_by(|a, b| b.1.cmp(&a.1));
        let mut t: Vec<String> = r.iter().take(4).map(|(w, n)| format!("{n} {w}")).collect();
        if r.len() > 4 {
            t.push(format!("{} other", r[4..].iter().map(|(_, n)| n).sum::<u32>()));
        }
        format!("{lead}{}", t.join(", "))
    }
}

/// Says how long a pattern took (with CODETO3D_TIMES).
struct ScatterTime(crate::Watch, String, bool);

impl Drop for ScatterTime {
    fn drop(&mut self) {
        if std::env::var_os("CODETO3D_TIMES").is_some() {
            eprintln!("    scattered {} in {:.2} s{}", self.1, self.0.secs(), if self.2 { " (kept from before)" } else { "" });
        }
    }
}

/// A hint when `name` looks like a copy of a scatter pattern not made yet.
pub(crate) fn copy_hint(entries: &[Entry], scene: &Scene, name: &str) -> String {
    let obj = name.split_once('#').map_or(name, |(o, _)| o);
    let last = obj.rsplit('/').next().unwrap_or(obj);
    let Some((base, n)) = last.rsplit_once('_') else { return String::new() };
    if n.parse::<u32>().is_err() {
        return String::new();
    }
    match entries.iter().find(|e| {
        let o = get(&scene.objects, &e.chain);
        o.scatter.is_some() && o.name == base
    }) {
        Some(p) => format!(
            " ({obj} would be a copy of the scatter pattern {}, made after placing and after the patterns before it; scatter onto copies only from a pattern later in the file, and place things against what the copies rest on)",
            p.path
        ),
        None => String::new(),
    }
}

/// Replaces every scatter pattern by its copies, in scene order (later patterns
/// avoid earlier copies). Returns one sentence per pattern.
pub fn resolve(scene: &mut Scene, _mats: &Materials, keep: bool) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    // Bodies made so far (most of the scene is the same for every pattern), and
    // the copies each pattern made (another pattern may rest on them).
    let mut bodies = Bodies::default();
    let mut done: Vec<(String, Vec<String>)> = Vec::new();
    // The scene's cell size, measured once before any copies are made: every
    // pattern measured the whole scene again with the copies before it (4 s
    // a pattern in a tree house with 40 ferns).
    let mut voxel = None;
    loop {
        // Inline materials are listed by object path: list them again, so the
        // copies made so far have theirs.
        let mats = &Materials::from_scene(scene)?;
        let mut entries = Vec::new();
        flatten(&scene.objects, "", &mut Vec::new(), &mut entries);
        let Some(i) = entries.iter().position(|e| get(&scene.objects, &e.chain).scatter.is_some()) else { break };
        let voxel = match voxel {
            Some(v) => v,
            None => *voxel.insert(crate::scene_voxel_size(scene, mats)?),
        };
        notes.push(one(scene, mats, &entries, i, keep, voxel, &mut bodies, &mut done)?);
    }
    Ok(notes)
}

/// The scene's whole objects (not scatter patterns) as bodies, as `World::new`
/// makes them (in the same order), each with its fingerprint; made once per
/// fingerprint.
fn world_of(scene: &Scene, mats: &Materials, entries: &[Entry], voxel: f32, shared: &kept_steps::Shared, bodies: &mut Bodies) -> Result<(World, Vec<Sig>)> {
    let objs = &scene.objects;
    let list = world_list(scene, entries, voxel, shared);
    let mut ctx = sdf::Ctx::new(&scene.defs, mats);
    let mut new = Vec::new();
    for (e, v, s) in &list {
        if !bodies.has(*s) && !new.iter().any(|(x, ..): &(Sig, String, Sdf, f32)| x == s) {
            new.push((*s, e.path.clone(), own_sdf(objs, &e.chain, &e.path, &mut ctx)?, *v));
        }
    }
    let made = crate::par::par_map(&new, |(_, p, s, v)| Body::new(p.clone(), p.clone(), None, s, *v));
    for ((s, ..), b) in new.iter().zip(made) {
        kept_steps::keep_bounds(*s, &b.bounds);
        bodies.put(*s, b);
    }
    let w = World { bodies: list.iter().map(|(_, _, s)| bodies.get(*s).unwrap()).collect() };
    Ok((w, list.iter().map(|(_, _, s)| *s).collect()))
}

#[allow(clippy::too_many_arguments)]
fn one(scene: &mut Scene, mats: &Materials, entries: &[Entry], pi: usize, keep: bool, voxel: f32, bodies: &mut Bodies, done: &mut Vec<(String, Vec<String>)>) -> Result<String> {
    let path = entries[pi].path.clone();
    let chain = entries[pi].chain.clone();
    let pattern = get(&scene.objects, &chain).clone();
    let mut time = ScatterTime(crate::Watch::start(), path.clone(), false);
    let sc: Scatter = pattern.scatter.clone().unwrap();
    let who = format!("{path}: scatter");
    // Mistakes first.
    if sc.count == 0 || sc.count > 10_000 {
        return Err(Error(format!("{who}: count must be 1 to 10000 (got {})", sc.count)));
    }
    if !sc.gap.is_finite() {
        return Err(Error(format!("{who}: gap must be a number (got {})", sc.gap)));
    }
    // Below 0: each copy sinks that far into what it rests on (as onTop's gap),
    // and copies may touch.
    let (gap, sink) = (sc.gap.max(0.0), (-sc.gap).max(0.0));
    if !pattern.place.is_empty() {
        return Err(Error(format!("{who}: a pattern cannot also have place steps; scatter places its copies")));
    }
    for e in entries.iter().filter(|e| within(&e.path, &path) && e.path != path) {
        let o = get(&scene.objects, &e.chain);
        if o.scatter.is_some() || !o.place.is_empty() {
            return Err(Error(format!("{who}: {} inside the pattern has its own scatter or place steps; the copies move as a whole", e.path)));
        }
    }
    let parent_path = path.rsplit_once('/').map_or("", |(p, _)| p).to_string();
    let siblings: Vec<String> = match chain.len() {
        1 => scene.objects.iter().map(|o| o.name.clone()).collect(),
        _ => get(&scene.objects, &chain[..chain.len() - 1]).children.iter().map(|o| o.name.clone()).collect(),
    };
    let name_of = |k: usize| format!("{}_{}", pattern.name, k + 1);
    for k in 0..sc.count as usize {
        if siblings.contains(&name_of(k)) {
            return Err(Error(format!("{who}: a copy would be named {}, which is already taken", object_path(&parent_path, &name_of(k)))));
        }
    }

    let parent = parent_world(&scene.objects, &chain);
    let wants_parts = sc.on.as_deref().is_some_and(|n| n.contains('#'));
    let shared = &kept_steps::shared(scene);
    let (placed, why): (Vec<(Vec3, [f32; 3])>, String) = 'placed: {
        // Kept from before, and nothing near changed: no need to make any shape.
        if keep && !wants_parts {
            if let Some(p) = quick_kept(scene, mats, entries, &chain, &path, &sc, voxel, shared, bodies)? {
                time.2 = true;
                break 'placed p;
            }
        }
        // What the copies rest on, and everything they must keep clear of.
        let (mut world, mut sigs) = if wants_parts {
            let w = World::new(scene, mats, true)?;
            let s = w
                .bodies
                .iter()
                .map(|b| {
                    let e = entries.iter().find(|e| e.path == b.object).expect("a body of an object in the scene");
                    let v = (1..=e.chain.len()).rev().find_map(|k| get(&scene.objects, &e.chain[..k]).voxel_size).unwrap_or(voxel);
                    Ok(kept_steps::part_sig(kept_steps::body_sig(&scene.objects, &e.chain, &e.path, v, shared), b.part.as_deref()))
                })
                .collect::<Result<Vec<Sig>>>()?;
            (w, s)
        } else {
            world_of(scene, mats, entries, voxel, shared, bodies)?
        };
        // What the copies rest on (an object, or with "/*" everything in it: these
        // need no gap), and its fingerprint.
        let (support, rests, support_sig): (Body, Vec<String>, Sig) = match &sc.on {
            Some(n) => match world.find(n) {
                Ok(i) => (world.bodies[i].clone(), vec![world.bodies[i].object.clone()], sigs[i]),
                Err(e) => match crate::place::group_body(scene, mats, n)? {
                    Some(b) => {
                        let obj = n.strip_suffix("/*").unwrap_or(n);
                        let gi = crate::place::find(entries, obj, "query")?;
                        let v = (1..=entries[gi].chain.len()).rev().find_map(|k| get(&scene.objects, &entries[gi].chain[..k]).voxel_size).unwrap_or(voxel);
                        let s = kept_steps::sig(&[n.as_bytes(), &kept_steps::subtree_sig(&scene.objects, &entries[gi].chain, &entries[gi].path, v, shared).to_le_bytes()]);
                        (b.clone(), vec![format!("{}/*", b.object.trim_end_matches("/*"))], s)
                    }
                    None => match copies_body(scene, mats, entries, done, n, voxel, shared)? {
                        Some(x) => x,
                        None => return Err(Error(format!("{who}: on: {e}{}", copy_hint(entries, scene, n)))),
                    },
                },
            },
            None => {
                let a = sc.area.ok_or_else(|| Error(format!("{who}: give `on` (what they rest on) or an `area` on the ground")))?;
                (ground(a, voxel), Vec::new(), ground_sig(a, voxel))
            }
        };
        if support.bounds.is_empty() {
            return Err(Error(format!("{who}: {} has no shape to rest on", support.path)));
        }
        // Only whole objects keep clear (parts are pieces of them).
        let mut k = 0;
        sigs.retain(|_| {
            k += 1;
            world.bodies[k - 1].part.is_none()
        });
        world.bodies.retain(|b| b.part.is_none());
        // What the copies rest on needs no gap: the surface itself (all of a group).
        let rests_on = |b: &Body| {
            rests.iter().any(|r| match r.strip_suffix("/*") {
                Some(root) => within(&b.object, root),
                None => &b.object == r,
            })
        };
        let area = {
            let sb = support.bounds;
            let (mut x0, mut z0, mut x1, mut z1) = (sb.min.x, sb.min.z, sb.max.x, sb.max.z);
            if let Some([ax0, az0, ax1, az1]) = sc.area {
                let (ax0, ax1, az0, az1) = (ax0.min(ax1), ax0.max(ax1), az0.min(az1), az0.max(az1));
                x0 = x0.max(ax0);
                x1 = x1.min(ax1);
                z0 = z0.max(az0);
                z1 = z1.min(az1);
            }
            if !(x0 <= x1 && z0 <= z1) {
                return Err(Error(format!("{who}: the area does not cover any of {}", support.path)));
            }
            (x0, z0, x1, z1)
        };

        // The pattern turned each way, as a body where the pattern stands.
        let objs = scene.objects.clone();
        let mut ctx = sdf::Ctx::new(&scene.defs, mats);
        // What they rest on, when it is a whole cloth: its sheet.
        let ci = (rests.len() == 1 && rests[0] == support.object && support.part.is_none())
            .then(|| entries.iter().position(|e| e.path == support.object))
            .flatten()
            .filter(|&ci| get(&scene.objects, &entries[ci].chain).cloth.is_some());
        let cloth: Option<Sdf> = match ci {
            Some(ci) => Some(own_sdf(&scene.objects, &entries[ci].chain, &entries[ci].path, &mut ctx)?),
            None => None,
        };
        let turns = if sc.turn { TURNS } else { 1 };
        let mut shapes: Vec<Option<(Body, [f32; 3], Sdf)>> = vec![None; turns];
        // The pattern at turn `k` where it stands: its turn and its shape.
        let turned = |k: usize, ctx: &mut sdf::Ctx| -> Result<([f32; 3], Sdf)> {
            let yaw = k as f32 * std::f32::consts::TAU / turns as f32;
            let r = pattern.transform.rotate;
            let rotate = if r[0] == 0.0 && r[2] == 0.0 {
                // Only turned around up: keep the numbers simple.
                let y = (r[1] + yaw.to_degrees() + 180.0).rem_euclid(360.0) - 180.0;
                [0.0, (y * 1000.0).round() / 1000.0, 0.0]
            } else {
                let q = Quat::from_rotation_y(yaw) * euler_quat(r);
                let (z, y, x) = q.to_euler(EulerRot::ZYX);
                [x.to_degrees(), y.to_degrees(), z.to_degrees()]
            };
            let mut o = pattern.clone();
            o.scatter = None;
            o.transform.rotate = rotate;
            let mut s = object_sdf(&o, &path, ctx)?;
            for k in (1..chain.len()).rev() {
                let t = &get(&objs, &chain[..k]).transform;
                s = Sdf::transform(t.translate.into(), t.rotate, t.scale.into(), s);
            }
            Ok((rotate, s))
        };
        // Keeps `gap` clear of `b` (moved by `o`), for a copy `body` moved by
        // `d` to `moved`; only must not go into it when it is what the copy
        // rests on, or anything under the copy's bottom.
        let clear = |b: &Body, o: Vec3, gap: f32, body: &Body, d: Vec3, moved: &Aabb, tol: f32| -> bool {
            let bb = Aabb::new(b.bounds.min + o, b.bounds.max + o);
            if bb.is_empty() || bb.expand(gap + tol).intersect(moved).is_empty() {
                return true;
            }
            let gap = if bb.max.y <= moved.min.y + tol { 0.0 } else { gap };
            if gap > 0.0 {
                spatial::at_least(b, body, d - o, gap, tol)
            } else {
                !spatial::overlapping(b, body, d - o, tol)
            }
        };
        // One spot (x, z) for the pattern turned as `body`: where the copy
        // lands on the support (its move, its box), the box questions were
        // asked in and the first of the rest of the scene it does not keep
        // clear of; or why the spot is turned down. Apart from the other
        // copies: those are asked after, in order.
        #[allow(clippy::type_complexity)]
        let try_spot = |body: &Body, body_sdf: &Sdf, x: f32, z: f32| -> Result<std::result::Result<(Vec3, Aabb, Aabb, Option<usize>), String>> {
            if body.bounds.is_empty() {
                return Err(Error(format!("{who}: the pattern has no shape")));
            }
            let tol = 0.5 * check::default_tol(body.voxel.min(support.voxel));
            // Quick: is there any surface under that spot at all (a grate's holes)?
            let sb = support.bounds;
            if spatial::ray(&support, Vec3::new(x, sb.max.y + tol, z), -Vec3::Y, sb.size().y + 2.0 * tol, tol).is_none() {
                return Ok(Err(format!("nothing of {} under the spot", support.path)));
            }
            // Over (x, z), just above the support, then down onto it.
            let c = body.bounds.center();
            let mut d = Vec3::new(x - c.x, support.bounds.max.y + body.voxel - body.bounds.min.y, z - c.z);
            // Start just above the surface under its footprint (rays down at its middle
            // and corners), not above the whole support: far less to fall. If a bump
            // between the rays is higher, the slide backs up out of it.
            let foot = Aabb::new(body.bounds.min + d, body.bounds.max + d);
            let top = [(0.0, 0.0), (1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)]
                .iter()
                .filter_map(|(sx, sz)| {
                    let p = Vec3::new(x + sx * foot.size().x * 0.5, sb.max.y + tol, z + sz * foot.size().z * 0.5);
                    spatial::ray(&support, p, -Vec3::Y, sb.size().y + 2.0 * tol, tol).map(|h| h.point.y)
                })
                .fold(f32::NEG_INFINITY, f32::max);
            if top.is_finite() {
                d.y = d.y.min(top + body.voxel - body.bounds.min.y);
            }
            let reach = d.y + body.bounds.min.y - support.bounds.min.y + body.voxel;
            let fall = match &cloth {
                // Onto a cloth: as `onTop` a cloth, on a grid of spots (the
                // exact slide onto thousands of triangles took seconds a spot).
                Some(c) => {
                    let moved = Sdf::transform(d, [0.0; 3], Vec3::ONE, body_sdf.clone());
                    let size = body.bounds.size();
                    let n = ((size.x.max(size.z) / body.voxel).ceil() as usize).clamp(16, 120);
                    crate::surface::lift_onto(c, &moved, crate::surface::Frame::new(-Vec3::Y).unwrap(), n).map(|l| -l)
                }
                None => check::slide_placing(&support, body, d, -Vec3::Y, reach, tol),
            };
            let Some(fall) = fall else {
                return Ok(Err(format!("nothing of {} under the spot", support.path)));
            };
            d.y -= fall;
            let moved = Aabb::new(body.bounds.min + d, body.bounds.max + d);
            // Steady: the surface is right under its middle and under points halfway
            // from the middle to its sides (not hanging off, nor balanced on an edge).
            let (c, h) = (moved.center(), moved.size() * 0.25);
            // Under a slope up to 45 degrees the surface there is lower by up to the
            // distance out.
            let drop = moved.size().y * 0.5 + h.x.max(h.z) + 2.0 * tol;
            let under = |dx: f32, dz: f32| spatial::ray(&support, Vec3::new(c.x + dx, moved.min.y + tol, c.z + dz), -Vec3::Y, drop, tol).is_some();
            if !(under(0.0, 0.0) && under(h.x, h.z) && under(-h.x, h.z) && under(h.x, -h.z) && under(-h.x, -h.z)) {
                return Ok(Err("hanging off an edge or too steep".into()));
            }
            d.y -= sink;
            let moved = Aabb::new(moved.min - Vec3::Y * sink, moved.max - Vec3::Y * sink);
            // Only what reaches near the copy can stop it (see `clear`), and
            // only up to the first that does (in the order of `world.bodies`).
            let near = moved.expand(gap + tol);
            // On a cloth it lies on the sheet as measured: no more asked of
            // it; sunk on purpose into what it rests on, neither. Slid onto
            // what it rests on: the slide ends where it is not in it
            // (checked there, the same question).
            let asked = |b: &Body| if cloth.is_some() || sink > 0.0 { rests_on(b) } else { b.path == support.path && support.part.is_none() };
            let stop = world.bodies.iter().position(|b| !asked(b) && !clear(b, Vec3::ZERO, if rests_on(b) { 0.0 } else { gap }, body, d, &moved, tol));
            Ok(Ok((d, moved, near, stop)))
        };

        // Kept from before: keyed by the pattern (with its options) and what it rests
        // on, checked against what is near where the copies were tried.
        let kept_at = keep.then(|| kept_key(scene, &chain, &path, voxel, shared, support_sig, wants_parts)).flatten();
        let deps = |seen: &[kept_steps::Seen]| kept_steps::deps_sig(&[], world.bodies.iter().zip(&sigs).map(|(b, s)| kept_steps::Dep { bounds: b.bounds, sig: *s, shift: Vec3::ZERO, waiting: false }), seen);
        let kept: Option<Kept> = kept_at.as_deref().and_then(|at| kept_steps::load(at, deps));
        match kept {
            Some((k, why)) => {
                time.2 = true;
                (k.into_iter().map(|(d, r)| (Vec3::from(d), r)).collect(), why)
            }
            None => {
                let (worked, seen) = kept_steps::noting(|| -> Result<(Vec<(Vec3, [f32; 3])>, String)> {
                    let mut rng = Rng(sc.seed as u64 ^ 0x5CA7_7E25);
                    let mut placed: Vec<(Body, Vec3, [f32; 3])> = Vec::new();
                    let mut tries = 0u32;
                    let mut misses = 0u32;
                    // Why spots were turned down, most often first when told.
                    let mut refused = Refused::default();
                    let started = crate::Watch::start();
                    let mut told = 0.0;
                    // CODETO3D_TIMES: where the time goes (the turned shapes, the
                    // spots tried at once, the other copies).
                    let mut spent = [0.0f64; 3];
                    // Spots are tried a batch at a time on all cores (the fall onto
                    // the support and the rest of the scene do not depend on the
                    // copies), then taken in order as one at a time would: the
                    // other copies, then the rest. The same copies come out as
                    // trying one spot after another (40 ferns on a bumpy ground
                    // took 13 to 34 s that way).
                    let batch = (crate::par::threads() * 2).max(1);
                    'tries: while placed.len() < sc.count as usize && misses < MISSES {
                        // A slow pattern says how far it has got, and why spots fail.
                        if started.secs() - told > 10.0 {
                            told = started.secs();
                            eprintln!("  scatter {path}: {} of {} placed so far ({tries} spots tried{}, {told:.0} s)", placed.len(), sc.count, refused.told(", "));
                        }
                        let lap = crate::Watch::start();
                        let spots: Vec<(usize, f32, f32)> = (0..batch)
                            .map(|_| {
                                let k = if turns > 1 { ((rng.next() * turns as f32) as usize).min(turns - 1) } else { 0 };
                                let x = area.0 + rng.next() * (area.2 - area.0);
                                (k, x, area.1 + rng.next() * (area.3 - area.1))
                            })
                            .collect();
                        // The turns these need, made at once.
                        let mut need: Vec<usize> = spots.iter().map(|s| s.0).filter(|&k| shapes[k].is_none()).collect();
                        need.sort_unstable();
                        need.dedup();
                        let mut sdfs = Vec::new();
                        for &k in &need {
                            sdfs.push((k, turned(k, &mut ctx)?));
                        }
                        let made = crate::par::par_map(&sdfs, |(_, (_, s))| Body::new(path.clone(), path.clone(), None, s, pattern.voxel_size.unwrap_or(voxel)));
                        for ((k, (rotate, s)), b) in sdfs.into_iter().zip(made) {
                            shapes[k] = Some((b, rotate, s));
                        }
                        spent[0] += lap.secs();
                        let lap = crate::Watch::start();
                        let shapes = &shapes;
                        let found = crate::par::par_map(&spots, |&(k, x, z)| try_spot(&shapes[k].as_ref().expect("made above").0, &shapes[k].as_ref().expect("made above").2, x, z));
                        spent[1] += lap.secs();
                        let lap = crate::Watch::start();
                        for (f, &(k, ..)) in found.into_iter().zip(&spots) {
                            if placed.len() >= sc.count as usize || misses >= MISSES {
                                break 'tries;
                            }
                            tries += 1;
                            misses += 1;
                            let (d, moved, near, stop) = match f? {
                                Err(why) => {
                                    refused.add(why);
                                    continue;
                                }
                                Ok(fits) => fits,
                            };
                            let (body, rotate, _) = shapes[k].as_ref().expect("made above");
                            let tol = 0.5 * check::default_tol(body.voxel.min(support.voxel));
                            // Other copies first: most tries fail there.
                            if !placed.iter().all(|(b, o, _)| clear(b, *o, gap, body, d, &moved, tol)) {
                                refused.add(if gap > 0.0 { format!("within {} of another copy", fmt_len(gap)) } else { "in another copy".into() });
                                continue;
                            }
                            kept_steps::note_upto(near, stop.map_or(u32::MAX, |i| i as u32 + 1));
                            if let Some(b) = stop.map(|i| &world.bodies[i]) {
                                refused.add(if rests_on(b) || gap <= 0.0 { format!("in {}", b.path) } else { format!("in or within {} of {}", fmt_len(gap), b.path) });
                                continue;
                            }
                            placed.push((body.clone(), d, *rotate));
                            misses = 0;
                        }
                        spent[2] += lap.secs();
                    }
                    if std::env::var_os("CODETO3D_TIMES").is_some() {
                        eprintln!("    scatter {path}: {tries} spots tried: shapes {:.2} s, spots (onto {} and clear of the rest, at once) {:.2} s, clear of the copies {:.2} s", spent[0], support.path, spent[1], spent[2]);
                    }
                    let n = placed.len();
                    let why = if n < sc.count as usize { format!("tried {tries} spots{}", refused.told(": ")) } else { String::new() };
                    if n < sc.count as usize && !sc.fill {
                        return Err(Error(format!(
                            "{who}: room for only {n} of {} on {} ({why}{}); lower the count or the gap, give a bigger area, or set fill to place as many as fit",
                            sc.count,
                            support.path,
                            if gap > 0.0 { format!("; {} apart", fmt_len(gap)) } else { String::new() }
                        )));
                    }
                    Ok((placed.into_iter().map(|(_, d, r)| (d, r)).collect(), why))
                });
                let worked = worked?;
                if let Some(at) = &kept_at {
                    let out: Kept = (worked.0.iter().map(|(d, r)| (d.to_array(), *r)).collect(), worked.1.clone());
                    kept_steps::save(at, &seen, deps(&seen), &out);
                }
                worked
            }
        }
    };
    let n = placed.len();

    // The copies replace the pattern, in its place among its siblings.
    let inv = parent.inverse();
    let copies: Vec<Object> = placed
        .iter()
        .enumerate()
        .map(|(k, (d, rotate))| {
            let mut o = pattern.clone();
            o.scatter = None;
            o.name = name_of(k);
            o.transform.rotate = *rotate;
            // Sunk on purpose (a negative gap): into what they rest on and
            // into each other, as `setInto` says (the check counts it as meant).
            if sc.gap < 0.0 {
                if let Some(on) = &sc.on {
                    let on = on.split('#').next().unwrap_or(on).to_string();
                    if !o.set_into.contains(&on) {
                        o.set_into.push(on);
                    }
                }
                let siblings = format!("{}_*", pattern.name);
                if !o.set_into.contains(&siblings) {
                    o.set_into.push(siblings);
                }
            }
            let t = Vec3::from(o.transform.translate) + inv.transform_vector3(*d);
            o.transform.translate = t.into();
            o
        })
        .collect();
    let at = *chain.last().unwrap();
    let list = match chain.len() {
        1 => &mut scene.objects,
        _ => &mut get_mut(&mut scene.objects, &chain[..chain.len() - 1]).children,
    };
    let made: Vec<String> = copies.iter().map(|o| object_path(&parent_path, &o.name)).collect();
    list.splice(at..at + 1, copies);
    done.push((path.clone(), made));
    let on = sc.on.clone().unwrap_or_else(|| "the ground".into());
    Ok(format!(
        "{path}: scattered {n} {} on {on}{}",
        if n == 1 { "copy" } else { "copies" },
        if n < sc.count as usize { format!(" (room for only {n} of {}{})", sc.count, if why.is_empty() { String::new() } else { format!("; {why}") }) } else { String::new() }
    ))
}

/// Where a pattern's copies are kept: keyed by the pattern with everything in it
/// (its options too), what they rest on, and the scene's cell size.
fn kept_key(scene: &Scene, chain: &[usize], path: &str, voxel: f32, shared: &kept_steps::Shared, support: Sig, wants_parts: bool) -> Option<std::path::PathBuf> {
    let v = (1..=chain.len()).rev().find_map(|k| get(&scene.objects, &chain[..k]).voxel_size).unwrap_or(voxel);
    let p = kept_steps::subtree_sig(&scene.objects, chain, path, v, shared);
    let b: Vec<u8> = [p, support].iter().flat_map(|s| s.to_le_bytes()).chain(voxel.to_le_bytes()).chain([wants_parts as u8]).collect();
    kept_steps::at(b"scattered", kept_steps::sig(&[&b]))
}

fn ground_sig(a: [f32; 4], voxel: f32) -> Sig {
    let b: Vec<u8> = a.iter().chain([voxel].iter()).flat_map(|v| v.to_bits().to_le_bytes()).collect();
    kept_steps::sig(&[b"ground", &b])
}

/// The scene's whole objects (not in scatter patterns): each with its cell size
/// and fingerprint, in the order `World::new` makes their bodies.
fn world_list<'a>(scene: &Scene, entries: &'a [Entry], voxel: f32, shared: &kept_steps::Shared) -> Vec<(&'a Entry, f32, Sig)> {
    let objs = &scene.objects;
    let mut list = Vec::new();
    for e in entries {
        // In a pattern: not in the scene itself.
        if (1..=e.chain.len()).any(|k| get(objs, &e.chain[..k]).scatter.is_some()) || get(objs, &e.chain).shape.is_none() {
            continue;
        }
        let v = (1..=e.chain.len()).rev().find_map(|k| get(objs, &e.chain[..k]).voxel_size).unwrap_or(voxel);
        list.push((e, v, kept_steps::body_sig(objs, &e.chain, &e.path, v, shared)));
    }
    list
}

/// The copies kept from before, when what they rest on is a whole object (or
/// the ground) and nothing near where they were tried has changed: found from
/// the shapes' kept boxes alone (making every shape again only to see where it
/// is took most of the time).
#[allow(clippy::too_many_arguments)]
fn quick_kept(scene: &Scene, mats: &Materials, entries: &[Entry], chain: &[usize], path: &str, sc: &Scatter, voxel: f32, shared: &kept_steps::Shared, bodies: &mut Bodies) -> Result<Option<(Vec<(Vec3, [f32; 3])>, String)>> {
    let list = world_list(scene, entries, voxel, shared);
    // What `World::find` would pick (anything else: the long way).
    let support = match &sc.on {
        None => match sc.area {
            Some(a) => ground_sig(a, voxel),
            None => return Ok(None),
        },
        Some(n) => match list.iter().find(|(e, ..)| &e.path == n) {
            Some((.., s)) => *s,
            None => {
                let hits: Vec<Sig> = list.iter().filter(|(e, ..)| e.path.rsplit('/').next() == Some(n.as_str())).map(|(.., s)| *s).collect();
                match hits.as_slice() {
                    [s] => *s,
                    _ => return Ok(None),
                }
            }
        },
    };
    let Some(at) = kept_key(scene, chain, path, voxel, shared, support, false) else { return Ok(None) };
    let mut ctx = sdf::Ctx::new(&scene.defs, mats);
    let mut boxes = Vec::with_capacity(list.len());
    for (e, v, s) in &list {
        boxes.push(kept_steps::bounds_of(*s, bodies, || Ok(Body::new(e.path.clone(), e.path.clone(), None, &own_sdf(&scene.objects, &e.chain, &e.path, &mut ctx)?, *v)))?);
    }
    let deps = |seen: &[kept_steps::Seen]| kept_steps::deps_sig(&[], boxes.iter().zip(&list).map(|(b, (.., s))| kept_steps::Dep { bounds: *b, sig: *s, shift: Vec3::ZERO, waiting: false }), seen);
    let kept: Option<Kept> = kept_steps::load(&at, deps);
    Ok(kept.map(|(k, why)| (k.into_iter().map(|(d, r)| (Vec3::from(d), r)).collect(), why)))
}

/// The ground under an area, as a slab with its top at y = 0.
fn ground(a: [f32; 4], voxel: f32) -> Body {
    let (x0, x1, z0, z1) = (a[0].min(a[2]), a[0].max(a[2]), a[1].min(a[3]), a[1].max(a[3]));
    let half = Vec3::new((x1 - x0) * 0.5 + 0.5, 0.5, (z1 - z0) * 0.5 + 0.5);
    let g = Sdf::Prim { prim: crate::prim::Prim::Box { half, round: 0.0 }, c: Vec3::ONE, m: 0 };
    let g = Sdf::transform(Vec3::new((x0 + x1) * 0.5, -0.5, (z0 + z1) * 0.5), [0.0; 3], Vec3::ONE, g);
    Body::new("the ground".into(), "the ground".into(), None, &g, voxel)
}

/// All the copies an earlier pattern made, as one body, when `name` names that
/// pattern (its path, or its name when only one pattern has it): with the
/// objects in it and its fingerprint.
fn copies_body(scene: &Scene, mats: &Materials, entries: &[Entry], done: &[(String, Vec<String>)], name: &str, voxel: f32, shared: &kept_steps::Shared) -> Result<Option<(Body, Vec<String>, Sig)>> {
    let hits: Vec<&(String, Vec<String>)> = match done.iter().find(|(p, _)| p == name) {
        Some(d) => vec![d],
        None => done.iter().filter(|(p, _)| p.rsplit('/').next() == Some(name)).collect(),
    };
    let [(path, made)] = hits.as_slice() else { return Ok(None) };
    let mut ctx = sdf::Ctx::new(&scene.defs, mats);
    let mut parts = Vec::new();
    let mut finest = f32::INFINITY;
    let mut b = Vec::new();
    for m in made {
        let Some(e) = entries.iter().find(|e| &e.path == m) else { return Ok(None) };
        let v = (1..=e.chain.len()).rev().find_map(|k| get(&scene.objects, &e.chain[..k]).voxel_size).unwrap_or(voxel);
        finest = finest.min(v);
        parts.push(subtree_sdf(&scene.objects, &e.chain, &e.path, &mut ctx)?);
        b.extend_from_slice(&kept_steps::subtree_sig(&scene.objects, &e.chain, &e.path, v, shared).to_le_bytes());
    }
    if parts.is_empty() {
        return Ok(None);
    }
    let s = Sdf::Union { children: parts, k: 0.0 };
    let body = Body::new(path.clone(), path.clone(), None, &s, finest);
    let rests = made.iter().map(|m| format!("{m}/*")).collect();
    Ok(Some((body, rests, kept_steps::sig(&[b"copies", &b]))))
}
