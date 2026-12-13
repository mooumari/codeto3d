//! Placement: objects positioned by what they touch ("on top of the table",
//! "against the wall", "out of the wall", "dropped onto whatever is below"),
//! resolved by the engine when the scene is read, so every command sees the same
//! placed scene.
//!
//! Each object's `place` steps run in order, each from where the last one left it.
//! The object moves with all its children; only its position changes. Objects are
//! placed after what they depend on: their parents, and what they are placed
//! against. A parent is placed with its children where they start; the children
//! are placed after it.

use glam::{Mat4, Vec3};

use crate::bounds::Aabb;
use crate::check::{label_parts, named_shapes, slide_placing, World};
use crate::ir::{Object, Place, Scene};
use crate::material::Materials;
use crate::sdf::{self, Sdf};
use crate::spatial::{self, fmt_dir, fmt_len, Body, Relation};
use crate::kept_steps::{self, Sig};
use crate::{object_path, transform_matrix, Error, Result};

pub(crate) struct Entry {
    pub(crate) path: String,
    /// Child indices from the top of the scene down to this object.
    pub(crate) chain: Vec<usize>,
    /// Index of this object's own-shape body in the world, if it has a shape.
    pub(crate) body: Option<usize>,
}

pub(crate) fn flatten(objs: &[Object], parent: &str, chain: &mut Vec<usize>, out: &mut Vec<Entry>) {
    for (i, o) in objs.iter().enumerate() {
        chain.push(i);
        let path = object_path(parent, &o.name);
        out.push(Entry { path: path.clone(), chain: chain.clone(), body: None });
        flatten(&o.children, &path, chain, out);
        chain.pop();
    }
}

pub(crate) fn get<'a>(objs: &'a [Object], chain: &[usize]) -> &'a Object {
    let o = &objs[chain[0]];
    if chain.len() == 1 { o } else { get(&o.children, &chain[1..]) }
}

pub(crate) fn get_mut<'a>(objs: &'a mut [Object], chain: &[usize]) -> &'a mut Object {
    let o = &mut objs[chain[0]];
    if chain.len() == 1 { o } else { get_mut(&mut o.children, &chain[1..]) }
}

/// The world matrix of the parent of the object at `chain` (identity at the top).
pub(crate) fn parent_world(objs: &[Object], chain: &[usize]) -> Mat4 {
    let mut m = Mat4::IDENTITY;
    for k in 1..chain.len() {
        m *= transform_matrix(&get(objs, &chain[..k]).transform);
    }
    m
}

/// Whether `path` is `root` or inside it.
pub(crate) fn within(path: &str, root: &str) -> bool {
    path == root || (path.len() > root.len() && path.starts_with(root) && path.as_bytes()[root.len()] == b'/')
}

/// The object a name means: an exact path, or a name unique in the scene.
pub(crate) fn find(entries: &[Entry], name: &str, who: &str) -> Result<usize> {
    if let Some(i) = entries.iter().position(|e| e.path == name) {
        return Ok(i);
    }
    let hits: Vec<usize> = (0..entries.len())
        .filter(|&i| {
            let p = &entries[i].path;
            p.rsplit('/').next() == Some(name) || p.ends_with(&format!("/{name}"))
        })
        .collect();
    match hits.as_slice() {
        [i] => Ok(*i),
        [] => {
            let all: Vec<&str> = entries.iter().take(40).map(|e| e.path.as_str()).collect();
            Err(Error(format!("{who}: no object {name:?} (there are: {})", all.join(", "))))
        }
        many => {
            let names: Vec<&str> = many.iter().map(|&i| entries[i].path.as_str()).collect();
            Err(Error(format!("{who}: {name:?} could mean {}: use the full path", names.join(" or "))))
        }
    }
}

/// The object a name means, said by the object `owner` (a path): an exact
/// path; else, for a plain name, the nearest object of that name (a sibling
/// in the same group first, then the group's siblings, and so on up), the
/// way `setInto` reads names (a table's own lamp onto its own table); else a
/// name unique in the scene.
pub(crate) fn find_from(entries: &[Entry], name: &str, owner: &str, who: &str) -> Result<usize> {
    // "hull/*": the hull (with everything in it, see `whole_target`).
    let name = name.strip_suffix("/*").filter(|n| !n.is_empty()).unwrap_or(name);
    if let Some(i) = entries.iter().position(|e| e.path == name) {
        return Ok(i);
    }
    if !name.contains('/') && !owner.is_empty() {
        let mut scope = owner;
        loop {
            scope = scope.rsplit_once('/').map_or("", |(p, _)| p);
            let at = object_path(scope, name);
            if let Some(i) = entries.iter().position(|e| e.path == at) {
                return Ok(i);
            }
            if scope.is_empty() {
                break;
            }
        }
    }
    find(entries, name, who)
}

/// Whether a placing target named `name` (found at entry `ti`) is the
/// object with everything in it: "hull/*", or a group (no shape of its
/// own). A plain name of an object with a shape is that shape only: a crate
/// put onTop("hull") lands on the hull, not on a mast or a cabin inside it.
fn whole_target(entries: &[Entry], name: &str, ti: usize) -> bool {
    name.ends_with("/*") || entries[ti].body.is_none()
}

/// The objects one step names, as (object, part) pairs.
fn step_targets(step: &Place) -> Vec<&str> {
    match step {
        Place::OnTop { target, .. } | Place::Against { target, .. } => vec![target.as_str()],
        Place::Apart { targets, .. } => targets.iter().map(|t| t.as_str()).collect(),
        Place::OnRope { rope, .. } => vec![rope.as_str()],
        Place::Drop { .. } | Place::Settle {} => Vec::new(),
    }
}

/// Objects placed on a cloth, rope or strap (which are worked out after
/// placing), or on something placed so, and what is inside them: placed after
/// those, in a second round. So are scatter patterns whose copies go on such
/// an object, and straps around one. Each as its chain.
pub(crate) fn after_cloth(scene: &Scene) -> Vec<Vec<usize>> {
    let mut entries = Vec::new();
    flatten(&scene.objects, "", &mut Vec::new(), &mut entries);
    let objs = &scene.objects;
    let worked_out = |i: usize| {
        let o = get(objs, &entries[i].chain);
        o.cloth.is_some() || o.rope.is_some() || o.strap.is_some()
    };
    let mut later = vec![false; entries.len()];
    loop {
        let mut grew = false;
        for x in 0..entries.len() {
            if later[x] {
                continue;
            }
            let path = &entries[x].path;
            let inside_later = (0..entries.len()).any(|p| later[p] && within(path, &entries[p].path));
            let o = get(objs, &entries[x].chain);
            // What it rests on or wraps: its place steps' targets, what its
            // copies are scattered on, what its strap goes around.
            let mut names: Vec<&str> = o.place.iter().flat_map(step_targets).collect();
            names.extend(o.scatter.as_ref().and_then(|s| s.on.as_deref()));
            names.extend(o.strap.as_ref().map(|s| s.around.as_str()));
            let on_later = names.into_iter().any(|t| {
                let name = t.split_once('#').map_or(t, |(o, _)| o);
                find_from(&entries, name, path, "").is_ok_and(|ti| {
                    (ti != x && worked_out(ti))
                        || (0..entries.len()).any(|p| later[p] && (within(&entries[ti].path, &entries[p].path) || within(&entries[p].path, &entries[ti].path)))
                })
            });
            if inside_later || on_later {
                later[x] = true;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    (0..entries.len()).filter(|&i| later[i]).map(|i| entries[i].chain.clone()).collect()
}

/// Mistakes found before any slow work starts (placing, cloth, ropes,
/// meshing): every name a place step, scatter or strap uses must be an object
/// in the scene (or a copy a scatter will make), and a part must be one of
/// that object's named parts; and the shapes of `later` objects (put aside
/// until a cloth has fallen) must compile (an outline crossing itself).
pub(crate) fn precheck(scene: &Scene, mats: &Materials, later: &[Vec<usize>]) -> Result<()> {
    let mut entries = Vec::new();
    flatten(&scene.objects, "", &mut Vec::new(), &mut entries);
    let objs = &scene.objects;
    let real = entries.len();
    // Copies a scatter will make can be named too (by patterns later in the file).
    for i in 0..real {
        if let Some(s) = &get(objs, &entries[i].chain).scatter {
            let parent = entries[i].path.clone();
            let parent = parent.rsplit_once('/').map_or("", |(p, _)| p);
            let name = &get(objs, &entries[i].chain).name;
            for k in 1..=s.count.min(10_000) {
                entries.push(Entry { path: object_path(parent, &format!("{name}_{k}")), chain: Vec::new(), body: None });
            }
        }
    }
    // A cloth's own settings, before minutes of placing and scattering.
    for e in &entries[..real] {
        if let Some(c) = &get(objs, &e.chain).cloth {
            crate::cloth::settings(c, &format!("{}: cloth", e.path))?;
        }
    }
    // Every shape must compile (an outline crossing itself), found now and not
    // after minutes of meshing other objects (a ski rack's outline failed 35 s
    // into a build). Each pattern of copies once.
    let _ = later;
    let shaped: Vec<usize> = (0..real).filter(|&i| get(objs, &entries[i].chain).shape.is_some()).collect();
    let errors = crate::par::par_map(&shaped, |&i| {
        let mut ctx = sdf::Ctx::new(&scene.defs, mats);
        sdf::compile_object_shape(get(objs, &entries[i].chain), &mut ctx, &entries[i].path).err()
    });
    if let Some(e) = errors.into_iter().flatten().next() {
        return Err(e);
    }
    let mut ctx = sdf::Ctx::new(&scene.defs, mats);
    let check = |name: &str, owner: &str, who: &str, ctx: &mut sdf::Ctx| -> Result<()> {
        let (obj, part) = match name.split_once('#') {
            Some((o, p)) => (o, Some(p)),
            None => (name, None),
        };
        if obj.is_empty() {
            return Ok(()); // "#part": any object's part, looked up when used
        }
        let i = match find_from(&entries, obj, owner, who) {
            Ok(i) => i,
            // Several could be meant: what uses it says which it takes.
            Err(e) if !e.0.contains(": no object ") => return Ok(()),
            Err(e) => return Err(Error(format!("{e}{}", crate::scatter::copy_hint(&entries[..real], scene, obj)))),
        };
        let (Some(part), true) = (part, i < real) else { return Ok(()) };
        let o = get(objs, &entries[i].chain);
        if o.shape.is_none() {
            // A rope, strap or cloth gets its shape later (and no named parts).
            if o.rope.is_none() && o.strap.is_none() && o.cloth.is_none() {
                return Err(Error(format!("{who}: {} has no shape of its own, so no part {part:?}", entries[i].path)));
            }
            return Ok(());
        }
        let named = named_shapes(&sdf::compile_object_shape(o, ctx, &entries[i].path)?);
        let labels = label_parts(&named.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>());
        if !labels.iter().any(|l| l == part) {
            let path = &entries[i].path;
            return Err(Error(if labels.is_empty() {
                format!("{who}: {path} has no named parts (name them with .name() on a shape)")
            } else {
                format!("{who}: {path} has no part {part:?} (it has: {})", labels.join(", "))
            }));
        }
        Ok(())
    };
    for e in &entries[..real] {
        let o = get(objs, &e.chain);
        for step in &o.place {
            for t in step_targets(step) {
                check(t, &e.path, &format!("{}: place", e.path), &mut ctx)?;
            }
        }
        // A `setInto` name that matches nothing would quietly mark nothing
        // as meant (`setInto("deck_a/*")` read as a name): said now, as a
        // place step's is.
        for t in &o.set_into {
            let t = t.strip_suffix("/*").unwrap_or(t);
            if t == "*" || t.is_empty() {
                continue;
            }
            let hit = entries.iter().any(|x| {
                let name = x.path.rsplit('/').next().unwrap_or(&x.path);
                crate::focus_matches(t, name, &x.path)
                    || t.strip_suffix("_*").is_some_and(|base| name.strip_prefix(base).and_then(|r| r.strip_prefix('_')).is_some_and(|k| !k.is_empty() && k.bytes().all(|c| c.is_ascii_digit())))
            });
            if !hit {
                let all: Vec<&str> = entries[..real].iter().take(40).map(|e| e.path.as_str()).collect();
                return Err(Error(format!(
                    "{}: setInto({t:?}): no object {t:?} (names are an object's name or path, \"group\" or \"group/*\" for a group and everything in it, \"name_*\" for a scatter's copies, \"*\" for anything; there are: {}){}",
                    e.path,
                    all.join(", "),
                    crate::scatter::copy_hint(&entries[..real], scene, t)
                )));
            }
        }
        if let Some(on) = o.scatter.as_ref().and_then(|s| s.on.as_deref()) {
            check(on, "", &format!("{}: scatter: on", e.path), &mut ctx)?;
        }
        if let Some(s) = &o.strap {
            let who = format!("{}: strap", e.path);
            crate::rope::strap_numbers(s, &who)?;
            check(&s.around, "", &format!("{who}: around"), &mut ctx)?;
        }
    }
    Ok(())
}

/// The whole object at `chain` with its children, in world space.
/// An object with its children, in its parent's space.
pub(crate) fn object_sdf(o: &Object, path: &str, ctx: &mut sdf::Ctx) -> Result<Sdf> {
    let mut parts = Vec::new();
    if o.shape.is_some() {
        parts.push(sdf::compile_object_shape(o, ctx, path)?);
    }
    for c in &o.children {
        parts.push(object_sdf(c, &object_path(path, &c.name), ctx)?);
    }
    let body = match parts.len() {
        0 => Sdf::Empty,
        1 => parts.pop().unwrap(),
        _ => Sdf::Union { children: parts, k: 0.0 },
    };
    let t = &o.transform;
    Ok(Sdf::transform(t.translate.into(), t.rotate, t.scale.into(), body))
}

pub(crate) fn subtree_sdf(objs: &[Object], chain: &[usize], path: &str, ctx: &mut sdf::Ctx) -> Result<Sdf> {
    fn local(o: &Object, path: &str, ctx: &mut sdf::Ctx) -> Result<Sdf> {
        let mut parts = Vec::new();
        if o.shape.is_some() {
            parts.push(sdf::compile_object_shape(o, ctx, path)?);
        }
        for c in &o.children {
            parts.push(local(c, &object_path(path, &c.name), ctx)?);
        }
        let body = match parts.len() {
            0 => Sdf::Empty,
            1 => parts.pop().unwrap(),
            _ => Sdf::Union { children: parts, k: 0.0 },
        };
        let t = &o.transform;
        Ok(Sdf::transform(t.translate.into(), t.rotate, t.scale.into(), body))
    }
    let mut s = local(get(objs, chain), path, ctx)?;
    for k in (1..chain.len()).rev() {
        let t = &get(objs, &chain[..k]).transform;
        s = Sdf::transform(t.translate.into(), t.rotate, t.scale.into(), s);
    }
    Ok(s)
}

/// One named part of the object at `chain`, in world space.
fn part_sdf(objs: &[Object], chain: &[usize], path: &str, part: &str, ctx: &mut sdf::Ctx, who: &str) -> Result<Sdf> {
    let o = get(objs, chain);
    if o.shape.is_none() {
        return Err(Error(format!("{who}: {path} has no shape of its own, so no part {part:?}")));
    }
    let named = named_shapes(&sdf::compile_object_shape(o, ctx, path)?);
    let labels = label_parts(&named.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>());
    let Some(i) = labels.iter().position(|l| l == part) else {
        return Err(Error(if labels.is_empty() {
            format!("{who}: {path} has no named parts (name them with .name() on a shape)")
        } else {
            format!("{who}: {path} has no part {part:?} (it has: {})", labels.join(", "))
        }));
    };
    let mut s = named.into_iter().nth(i).unwrap().1;
    for k in (1..=chain.len()).rev() {
        let t = &get(objs, &chain[..k]).transform;
        s = Sdf::transform(t.translate.into(), t.rotate, t.scale.into(), s);
    }
    Ok(s)
}

/// What of object `xpath` (at `chain`) rests in an `onTop` with `by`: "self"
/// (its own shape), "#part" (a named part of its own shape) or a child (by
/// name or path below it, with everything in it), in world space.
fn resting_sdf(objs: &[Object], entries: &[Entry], chain: &[usize], xpath: &str, by: &str, ctx: &mut sdf::Ctx, who: &str) -> Result<Sdf> {
    if by == "self" {
        if get(objs, chain).shape.is_none() {
            return Err(Error(format!("{who}: by \"self\": {xpath} has no shape of its own (only children); name a child")));
        }
        return own_sdf(objs, chain, xpath, ctx);
    }
    if let Some(part) = by.strip_prefix('#') {
        return part_sdf(objs, chain, xpath, part, ctx, who);
    }
    let want = object_path(xpath, by);
    match entries.iter().find(|e| e.path == want || (e.path == by && within(&e.path, xpath) && e.path != xpath)) {
        Some(e) => subtree_sdf(objs, &e.chain, &e.path, ctx),
        None => {
            let kids: Vec<&str> = entries.iter().filter(|e| within(&e.path, xpath) && e.path != xpath).map(|e| e.path[xpath.len() + 1..].as_ref()).collect();
            Err(Error(format!(
                "{who}: by {by:?}: give \"self\" (its own shape), \"#part\" (a named part) or a child of {xpath}{}",
                if kids.is_empty() { " (it has none)".to_string() } else { format!(" ({})", kids.join(", ")) }
            )))
        }
    }
}

/// Notes (for keeping the step) that `mover`, moved by `d`, was asked about:
/// only what reaches into its box can answer (only overlaps count there).
fn note_at(mover: &Body, d: Vec3) {
    crate::kept_steps::note(Aabb::new(mover.bounds.min + d, mover.bounds.max + d));
}

/// What an object is placed against: bodies, each with how far it has moved
/// since it was built.
pub(crate) struct Targets {
    pub(crate) bodies: Vec<(Body, Vec3)>,
}

impl Targets {
    fn bounds(&self) -> Aabb {
        self.bodies.iter().fold(Aabb::EMPTY, |acc, (b, s)| if b.bounds.is_empty() { acc } else { acc.union(&Aabb::new(b.bounds.min + *s, b.bounds.max + *s)) })
    }

    /// How far `mover` (moved by `d`) can go along `dir` before it touches any
    /// target: negative when it overlaps one and must back up. None: never.
    pub(crate) fn slide(&self, mover: &Body, d: Vec3, dir: Vec3, max: f32) -> Option<f32> {
        // It can back up out of what it starts in, then go up to `max`.
        let at = Aabb::new(mover.bounds.min + d, mover.bounds.max + d);
        let far = if max.is_finite() { max } else { 1e6 };
        crate::kept_steps::note(at.union(&Aabb::new(at.min + dir * far, at.max + dir * far)));
        let mut best: Option<f32> = None;
        for (b, s) in &self.bodies {
            let tol = 0.5 * crate::check::default_tol(mover.voxel.min(b.voxel));
            if let Some(t) = slide_placing(b, mover, d - *s, dir, max, tol) {
                best = Some(best.map_or(t, |x: f32| x.min(t)));
            }
        }
        best
    }

    /// Whether `mover` (moved by `d`) overlaps any target, at all (deeper than a
    /// fortieth of the touching distance: what a later slide would see as blocked).
    pub(crate) fn overlaps_any(&self, mover: &Body, d: Vec3) -> bool {
        note_at(mover, d);
        self.bodies.iter().any(|(b, s)| spatial::overlapping(b, mover, d - *s, 0.05 * crate::check::default_tol(mover.voxel.min(b.voxel))))
    }

    /// How far `mover` (moved by `d`) must go along `dir` to leave every target it
    /// overlaps (0 when it overlaps none).
    pub(crate) fn back_out(&self, mover: &Body, d: Vec3, dir: Vec3) -> f32 {
        note_at(mover, d);
        let mut most = 0.0f32;
        for (b, s) in &self.bodies {
            let tol = 0.5 * crate::check::default_tol(mover.voxel.min(b.voxel));
            if spatial::overlapping(b, mover, d - *s, tol) {
                most = most.max(spatial::separate_along(b, mover, d - *s, dir, tol));
            }
        }
        most
    }

    /// The ways out of each target `mover` (moved by `d`) overlaps, and halfway
    /// between the shortest ways out of two of them (out of a corner: the diagonal).
    fn pushes(&self, mover: &Body, d: Vec3) -> Vec<Vec3> {
        note_at(mover, d);
        let mut out: Vec<Vec3> = Vec::new();
        let mut firsts: Vec<Vec3> = Vec::new();
        let add = |out: &mut Vec<Vec3>, v: Vec3| {
            if v.is_finite() && v.length_squared() > 1e-8 && !out.iter().any(|w| w.dot(v) > 0.9999) {
                out.push(v);
            }
        };
        for (b, s) in &self.bodies {
            let tol = 0.5 * crate::check::default_tol(mover.voxel.min(b.voxel));
            if let Relation::Overlapping { push, .. } = spatial::relate(b, mover, d - *s, tol, true) {
                if let Some((v, _)) = push.first() {
                    firsts.push(*v);
                }
                for (v, _) in push {
                    add(&mut out, v);
                }
            }
        }
        for i in 0..firsts.len() {
            for j in i + 1..firsts.len() {
                add(&mut out, (firsts[i] + firsts[j]).normalize_or_zero());
            }
        }
        out
    }

    /// How far `mover` (moved by `d`) must go along `dir` to be clear of every
    /// target at once (None: still in something after a few rounds).
    fn clear_along(&self, mover: &Body, d: Vec3, dir: Vec3) -> Option<f32> {
        let mut far = 0.0f32;
        for _ in 0..16 {
            let more = self.back_out(mover, d + dir * far, dir);
            if more <= 0.0 {
                return Some(far);
            }
            if !more.is_finite() {
                return None;
            }
            far += more;
        }
        None
    }

    /// The deepest overlap of `mover` (moved by `d`) with any target, and the
    /// ways to move it out of that one.
    fn worst_overlap(&self, mover: &Body, d: Vec3) -> Option<(usize, f32, Vec<(Vec3, f32)>)> {
        note_at(mover, d);
        let mut worst: Option<(usize, f32, Vec<(Vec3, f32)>)> = None;
        for (i, (b, s)) in self.bodies.iter().enumerate() {
            let tol = 0.5 * crate::check::default_tol(mover.voxel.min(b.voxel));
            if let Relation::Overlapping { overlap, push } = spatial::relate(b, mover, d - *s, tol, true) {
                if worst.as_ref().is_none_or(|w| overlap.thickness > w.1) {
                    worst = Some((i, overlap.thickness, push));
                }
            }
        }
        worst
    }
}

/// A whole object with all its children as one body: for a group (no shape of
/// its own) by its name or path, or for any object as "path/*". None when the
/// name is neither.
pub fn group_body(scene: &Scene, mats: &Materials, name: &str) -> Result<Option<Body>> {
    let mut entries = Vec::new();
    flatten(&scene.objects, "", &mut Vec::new(), &mut entries);
    let (obj, all) = match name.strip_suffix("/*") {
        Some(o) => (o, true),
        None => (name, false),
    };
    let Ok(i) = find(&entries, obj, "query") else { return Ok(None) };
    let o = get(&scene.objects, &entries[i].chain);
    if !all && (o.shape.is_some() || o.children.is_empty()) {
        return Ok(None);
    }
    let mut ctx = sdf::Ctx::new(&scene.defs, mats);
    let s = subtree_sdf(&scene.objects, &entries[i].chain, &entries[i].path, &mut ctx)?;
    let voxel = (1..=entries[i].chain.len())
        .rev()
        .find_map(|k| get(&scene.objects, &entries[i].chain[..k]).voxel_size)
        .map_or_else(|| crate::scene_voxel_size(scene, mats), Ok)?;
    let path = if all { format!("{}/*", entries[i].path) } else { entries[i].path.clone() };
    Ok(Some(Body::new(path.clone(), path, None, &s, voxel)))
}

/// Whether `name` is an object in the scene (shape or not).
pub fn exists(scene: &Scene, name: &str) -> bool {
    let mut entries = Vec::new();
    flatten(&scene.objects, "", &mut Vec::new(), &mut entries);
    find(&entries, name, "query").is_ok()
}

/// A unit direction from the IR, or an error.
fn unit(who: &str, v: [f32; 3]) -> Result<Vec3> {
    let d = sdf::finite3(who, "dir", v)?;
    if d.length() < 1e-9 {
        return Err(Error(format!("{who}: dir must not be zero")));
    }
    Ok(d.normalize())
}

/// Places every object that has `place` steps, in dependency order, and returns
/// one sentence per placed object saying where it went. The steps are removed,
/// so placing twice changes nothing.
pub fn resolve(scene: &mut Scene, mats: &Materials, keep: bool) -> Result<Vec<String>> {
    resolve_only(scene, mats, keep, None)
}

/// The objects a command asks for with `only` (see `parse_scene_for`): the
/// paths of every object it names, or None when placing only for them could
/// change them (or nothing has that name before placing: a scatter's copy).
pub(crate) fn only_for(scene: &Scene, only: &str, pictures: bool) -> Result<Option<(Vec<String>, bool)>> {
    // The voxel size, or the picture sizes, come from the whole placed scene's
    // size: every place step is taken then (scatter copies and what waits for a
    // cloth would change it: the whole scene is made), but not the ropes,
    // straps and cloth (the size counts them as they start, see `scene_size`).
    let sized = scene.settings.voxel_size.is_none() || (pictures && crate::texture_size(scene, &Materials::from_scene(scene)?) == Some(None));
    if sized && (any_scatter(&scene.objects) || !after_cloth(scene).is_empty()) {
        return Ok(None);
    }
    let mut entries = Vec::new();
    flatten(&scene.objects, "", &mut Vec::new(), &mut entries);
    let asked: Vec<String> = entries.iter().filter(|e| crate::focus_matches(only, &get(&scene.objects, &e.chain).name, &e.path)).map(|e| e.path.clone()).collect();
    // (Or a scatter's copy could have the name too: "pebble_3".)
    let last = only.rsplit('/').next().unwrap_or(only);
    let copy_name = |pattern: &str| last.strip_prefix(pattern).and_then(|r| r.strip_prefix('_')).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if asked.is_empty() || entries.iter().any(|e| get(&scene.objects, &e.chain).scatter.is_some() && copy_name(&get(&scene.objects, &e.chain).name)) {
        return Ok(None);
    }
    let related = |p: &str| asked.iter().any(|a| within(p, a) || within(a, p));
    // Made after placing (and what waits for them): placed with everything.
    let later = after_cloth(scene);
    for e in &entries {
        let o = get(&scene.objects, &e.chain);
        if related(&e.path) && (o.scatter.is_some() || o.rope.is_some() || o.strap.is_some() || o.cloth.is_some() || later.contains(&e.chain)) {
            return Ok(None);
        }
    }
    Ok(Some((asked, sized)))
}

fn any_scatter(objs: &[Object]) -> bool {
    objs.iter().any(|o| o.scatter.is_some() || any_scatter(&o.children))
}

/// [`resolve`], with `only` (see [`only_for`]) just the steps that move those
/// objects: theirs, their parents', what they are placed against (and what
/// moves that), and for a drop or a settle, which lands on whatever is below,
/// every step before it. They come out as with every step.
pub(crate) fn resolve_only(scene: &mut Scene, mats: &Materials, keep: bool, only: Option<&[String]>) -> Result<Vec<String>> {
    // A floor at y = 0 (none with `ground: false`): what drop and settle land
    // on when nothing else is under them. Part of what kept steps are kept by.
    let ground = scene.settings.has_ground();
    let no_ground: &[u8] = if ground { b"" } else { b", no ground" };
    let mut entries = Vec::new();
    flatten(&scene.objects, "", &mut Vec::new(), &mut entries);
    let placed: Vec<usize> = (0..entries.len()).filter(|&i| !get(&scene.objects, &entries[i].chain).place.is_empty()).collect();
    // A scatter pattern places its own copies.
    for &i in &placed {
        if let Some(p) = entries.iter().find(|p| within(&entries[i].path, &p.path) && get(&scene.objects, &p.chain).scatter.is_some()) {
            return Err(Error(format!(
                "{}: place: {} is a scatter pattern, which places its own copies; a pattern (and what is inside it) cannot have place steps",
                entries[i].path, p.path
            )));
        }
    }
    if placed.is_empty() {
        return Ok(Vec::new());
    }

    // Every object's own shape as a body, built once; moves only shift them.
    let times = std::env::var_os("CODETO3D_TIMES").is_some();
    let tw = crate::Watch::start();
    let raw: Vec<(String, Sdf, f32)> = World::shapes(scene, mats, false)?.into_iter().map(|(p, _, _, s, v)| (p, s, v)).collect();
    for (bi, b) in raw.iter().enumerate() {
        if let Some(e) = entries.iter_mut().find(|e| e.path == b.0) {
            e.body = Some(bi);
        }
    }
    let scene_voxel = crate::scene_voxel_size(scene, mats)?;
    let voxel_of = |objs: &[Object], chain: &[usize]| -> f32 {
        // The nearest set voxel size, from the object up.
        (1..=chain.len()).rev().find_map(|k| get(objs, &chain[..k]).voxel_size).unwrap_or(scene_voxel)
    };
    let mut shift = vec![Vec3::ZERO; entries.len()];
    // Each step is kept on its own (see `kept_steps`): the fingerprint of every
    // body where it was made.
    let shared = &kept_steps::shared(scene);
    let mut sigs = vec![0 as Sig; raw.len()];
    for e in &entries {
        if let Some(b) = e.body {
            sigs[b] = kept_steps::body_sig(&scene.objects, &e.chain, &e.path, raw[b].2, shared);
        }
    }
    let mut world = Shapes::new(raw, &sigs);
    if times {
        eprintln!("    shapes to place against in {:.2} s", tw.secs());
    }

    // What each placed object waits for.
    let lowest = |i: usize| -> f32 {
        entries
            .iter()
            .filter(|e| within(&e.path, &entries[i].path))
            .filter_map(|e| e.body)
            .map(|b| world.bounds[b])
            .filter(|b| !b.is_empty())
            .fold(f32::INFINITY, |m, b| m.min(b.min.y))
    };
    // Objects whose only step is a drop fall together, as one batch: all at the same
    // speed, so falling things never meet on the way, and the one with the
    // shortest fall lands first (a chair and a table dropped from one height: the
    // chair ends up under the table, not wedged under its top).
    let pure_drop = |i: usize| matches!(get(&scene.objects, &entries[i].chain).place.as_slice(), [Place::Drop { .. }]);
    let in_batch: Vec<bool> = placed
        .iter()
        .map(|&x| pure_drop(x) && !placed.iter().any(|&y| y != x && pure_drop(y) && within(&entries[x].path, &entries[y].path)))
        .collect();
    let mut hard: Vec<Vec<usize>> = vec![Vec::new(); placed.len()];
    let mut drops = vec![false; placed.len()];
    for (xi, &x) in placed.iter().enumerate() {
        let xpath = entries[x].path.clone();
        let o = get(&scene.objects, &entries[x].chain);
        let mut targets = Vec::new();
        if let Some(k) = o.place.iter().position(|s| matches!(s, Place::Settle {})) {
            if k + 1 != o.place.len() {
                return Err(Error(format!("{xpath}: place: settle must be the last step (it turns the object; steps after it would undo that)")));
            }
        }
        for step in &o.place {
            // Settling falls first, like a drop: lower things settle first.
            drops[xi] |= matches!(step, Place::Drop { .. } | Place::Settle {});
            let gap = match step {
                Place::OnTop { gap, .. } | Place::Against { gap, .. } | Place::Apart { gap, .. } | Place::Drop { gap } | Place::OnRope { gap, .. } => *gap,
                Place::Settle {} => 0.0,
            };
            // On top of and against may sink in (a crown pressed into coins);
            // apart and drop keep a gap.
            let sinks = matches!(step, Place::OnTop { .. } | Place::Against { .. } | Place::OnRope { .. });
            if !gap.is_finite() || !sinks && gap < 0.0 {
                return Err(Error(format!("{xpath}: place: gap must be 0 or more (got {gap})")));
            }
            for t in step_targets(step) {
                let obj = t.split_once('#').map_or(t, |(o, _)| o);
                let who = format!("{xpath}: place");
                let ti = find_from(&entries, obj, &xpath, &who).map_err(|e| Error(format!("{e}{}", crate::scatter::copy_hint(&entries, scene, obj))))?;
                if within(&entries[ti].path, &xpath) {
                    return Err(Error(format!("{who}: {} is {} itself or inside it; place it against something else", entries[ti].path, xpath)));
                }
                if let Some(p) = entries.iter().find(|p| within(&entries[ti].path, &p.path) && get(&scene.objects, &p.chain).scatter.is_some()) {
                    return Err(Error(format!(
                        "{who}: {t} is (inside) the scatter pattern {}, whose copies are made after placing; place it against what they are scattered on",
                        p.path
                    )));
                }
                if within(&xpath, &entries[ti].path) {
                    return Err(Error(format!("{who}: {xpath} is part of {}; place it against something outside it (or a part, like {}#name)", entries[ti].path, entries[ti].path)));
                }
                targets.push(ti);
            }
        }
        for (yi, &y) in placed.iter().enumerate() {
            if y == x {
                continue;
            }
            let ypath = &entries[y].path;
            // Its parents move it.
            let mut wait = within(&xpath, ypath);
            for &t in &targets {
                let tpath = &entries[t].path;
                // What it is placed against, and what moves that.
                wait |= (within(ypath, tpath) || within(tpath, ypath)) && !within(ypath, &xpath);
            }
            if wait {
                hard[xi].push(yi);
            }
        }
    }
    // Other drops and settles cut the batch into layers by height: the pure drops
    // between two of them fall together (a box dropped onto one pushed into a
    // corner first lands on it; one lower than it falls before it).
    let low_key = |i: usize| (lowest(placed[i]), i);
    let layer: Vec<usize> = (0..placed.len())
        .map(|i| if in_batch[i] { (0..placed.len()).filter(|&k| drops[k] && !in_batch[k] && low_key(k) < low_key(i)).count() } else { 0 })
        .collect();
    let layers = (0..placed.len()).filter(|&i| in_batch[i]).map(|i| layer[i] + 1).max().unwrap_or(0);
    // What waits (through anything) for each layer: that layer cannot wait for it.
    let mut after = vec![vec![false; layers]; placed.len()];
    loop {
        let mut grew = false;
        for xi in 0..placed.len() {
            if in_batch[xi] {
                continue;
            }
            for k in 0..layers {
                if !after[xi][k] && hard[xi].iter().any(|&y| (in_batch[y] && layer[y] == k) || after[y][k]) {
                    after[xi][k] = true;
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    }
    let mut deps = hard.clone();
    for (xi, &x) in placed.iter().enumerate() {
        if !drops[xi] {
            continue;
        }
        let xpath = &entries[x].path;
        for (yi, &y) in placed.iter().enumerate() {
            let ypath = &entries[y].path;
            let same_layer = in_batch[xi] && ((in_batch[yi] && layer[yi] == layer[xi]) || after[yi][layer[xi]]);
            if y == x || within(ypath, xpath) || within(xpath, ypath) || same_layer {
                continue;
            }
            // Dropping lands on what is below: place lower things first.
            let (ly, lx) = (lowest(y), lowest(x));
            if ly < lx || (ly == lx && yi < xi) {
                deps[xi].push(yi);
            }
        }
    }
    // Units: one per object, each layer of the batch as one.
    let batch_unit = placed.len();
    let unit_of = |i: usize| if in_batch[i] { batch_unit + layer[i] } else { i };
    let units: Vec<usize> = {
        let mut u: Vec<usize> = (0..placed.len()).filter(|&i| !in_batch[i]).collect();
        for k in 0..layers {
            if (0..placed.len()).any(|i| in_batch[i] && layer[i] == k) {
                u.push(batch_unit + k);
            }
        }
        u
    };
    let waits = |u: usize| -> Vec<usize> {
        (0..placed.len()).filter(|&i| unit_of(i) == u).flat_map(|i| deps[i].iter().map(|&d| unit_of(d)).collect::<Vec<_>>()).filter(|&d| d != u).collect()
    };
    let unit_deps: Vec<(usize, Vec<usize>)> = units.iter().map(|&u| (u, waits(u))).collect();
    // Placement order: what is waited for first, then file order.
    let mut order: Vec<usize> = Vec::new();
    let mut done_u: Vec<usize> = Vec::new();
    while order.len() < units.len() {
        let next = unit_deps.iter().find(|(u, d)| !done_u.contains(u) && d.iter().all(|x| done_u.contains(x)));
        match next {
            Some((u, _)) => {
                done_u.push(*u);
                order.push(*u);
            }
            None => {
                let stuck: Vec<&str> = (0..placed.len()).filter(|&i| !done_u.contains(&unit_of(i))).map(|i| entries[placed[i]].path.as_str()).collect();
                return Err(Error(format!(
                    "placement: these objects are placed against each other in a circle, so none can go first: {}",
                    stuck.join(", ")
                )));
            }
        }
    }

    // With `only`: the units that move the asked objects, and what they wait for.
    let needed: Vec<bool> = match only {
        None => vec![true; batch_unit + layers],
        Some(asked) => {
            let mut need = vec![false; batch_unit + layers];
            for i in 0..placed.len() {
                let p = &entries[placed[i]].path;
                if asked.iter().any(|a| within(p, a) || within(a, p)) {
                    need[unit_of(i)] = true;
                }
            }
            loop {
                let mut grew = false;
                for (k, &u) in order.iter().enumerate() {
                    if !need[u] {
                        continue;
                    }
                    let falls = u >= batch_unit || drops[u];
                    let waits = unit_deps.iter().find(|(v, _)| *v == u).map(|(_, d)| d.clone()).unwrap_or_default();
                    for w in waits.into_iter().chain(if falls { order[..k].to_vec() } else { Vec::new() }) {
                        if !need[w] {
                            need[w] = true;
                            grew = true;
                        }
                    }
                }
                if !grew {
                    break;
                }
            }
            need
        }
    };

    let mut notes = Vec::new();
    // Still to drop or settle: these hold nothing up yet (they will fall later).
    let mut pending: Vec<bool> = drops.clone();
    // Not placed yet (any step).
    let mut unplaced = vec![true; placed.len()];
    // What is placed later against this unit (through anything: a tray onTop a
    // table, a cup onTop the tray), not placed yet: it moves along after, so
    // where it starts holds nothing up and blocks nothing (a table dropped with
    // its tray set where its top will be came up through the tray: 73 cm).
    let later_on = |u: usize, unplaced: &[bool]| -> Vec<String> {
        let mut on: Vec<bool> = (0..placed.len()).map(|i| unit_of(i) == u).collect();
        loop {
            let mut grew = false;
            for yi in 0..placed.len() {
                if !on[yi] && unplaced[yi] && hard[yi].iter().any(|&h| on[h]) {
                    on[yi] = true;
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        (0..placed.len()).filter(|&i| on[i] && unit_of(i) != u).map(|i| entries[placed[i]].path.clone()).collect()
    };
    for xi in order {
        for i in 0..placed.len() {
            if unit_of(i) == xi {
                unplaced[i] = false;
            }
        }
        if !needed[xi] {
            // Left out: as if done (it is waited for by nothing asked).
            for i in 0..placed.len() {
                if unit_of(i) == xi {
                    pending[i] = false;
                }
            }
            continue;
        }
        let tu = crate::Watch::start();
        if xi >= batch_unit {
            let k = xi - batch_unit;
            let mine = |i: usize| in_batch[i] && layer[i] == k;
            for (i, p) in pending.iter_mut().enumerate() {
                if mine(i) {
                    *p = false;
                }
            }
            let members: Vec<usize> = (0..placed.len()).filter(|&i| mine(i)).map(|i| placed[i]).collect();
            // Each whole body made only when the drop is worked out (not kept).
            let mut movers: Vec<Option<Body>> = Vec::new();
            let mut gaps = Vec::new();
            for &x in &members {
                let v = voxel_of(&scene.objects, &entries[x].chain);
                let sig = kept_steps::subtree_sig(&scene.objects, &entries[x].chain, &entries[x].path, v, shared);
                let (bounds, b) = bounds_or_body(sig, || -> Body {
                    let mut ctx = sdf::Ctx::new(&scene.defs, mats);
                    match subtree_sdf(&scene.objects, &entries[x].chain, &entries[x].path, &mut ctx) {
                        Ok(s) => Body::new(entries[x].path.clone(), entries[x].path.clone(), None, &s, v),
                        Err(_) => Body::new(entries[x].path.clone(), entries[x].path.clone(), None, &Sdf::Empty, v),
                    }
                });
                if bounds.is_empty() {
                    // (A shape that cannot be made says why.)
                    let mut ctx = sdf::Ctx::new(&scene.defs, mats);
                    subtree_sdf(&scene.objects, &entries[x].chain, &entries[x].path, &mut ctx)?;
                    return Err(Error(format!("{}: place: it has no shape (nor any child with one), so nothing to place", entries[x].path)));
                }
                movers.push(b);
                gaps.push(match get(&scene.objects, &entries[x].chain).place.as_slice() {
                    [Place::Drop { gap }] => gap.max(0.0),
                    _ => 0.0,
                });
            }
            let mut waiting: Vec<String> = (0..placed.len()).filter(|&i| pending[i]).map(|i| entries[placed[i]].path.clone()).collect();
            waiting.extend(later_on(xi, &unplaced));
            let kept_at = keep
                .then(|| {
                    let mut b = Vec::new();
                    for &x in &members {
                        let v = voxel_of(&scene.objects, &entries[x].chain);
                        b.extend_from_slice(&kept_steps::subtree_sig(&scene.objects, &entries[x].chain, &entries[x].path, v, shared).to_le_bytes());
                    }
                    kept_steps::at(b"dropped together", kept_steps::sig(&[&b, no_ground]))
                })
                .flatten();
            let kept: Option<Vec<[f32; 3]>> = kept_at.as_deref().and_then(|at| kept_steps::load(at, |seen| step_deps(&[], &entries, &world, &sigs, &shift, &waiting, seen)));
            let was_kept = kept.as_ref().is_some_and(|m| m.len() == members.len());
            let mut inside: Vec<Option<String>> = vec![None; members.len()];
            let moves = match kept {
                Some(m) if m.len() == members.len() => {
                    let moves: Vec<Vec3> = m.into_iter().map(Vec3::from).collect();
                    for (k, &x) in members.iter().enumerate() {
                        for (i, e) in entries.iter().enumerate() {
                            if within(&e.path, &entries[x].path) {
                                shift[i] += moves[k];
                            }
                        }
                    }
                    moves
                }
                _ => {
                    let mut made = Vec::new();
                    for (k, &x) in members.iter().enumerate() {
                        made.push(match movers[k].take() {
                            Some(b) => b,
                            None => {
                                let mut ctx = sdf::Ctx::new(&scene.defs, mats);
                                let s = subtree_sdf(&scene.objects, &entries[x].chain, &entries[x].path, &mut ctx)?;
                                Body::new(entries[x].path.clone(), entries[x].path.clone(), None, &s, voxel_of(&scene.objects, &entries[x].chain))
                            }
                        });
                    }
                    let movers = made;
                    let before = shift.clone();
                    let (moves, seen) = kept_steps::noting(|| drop_together(&members, &movers, &gaps, &entries, &world, &mut shift, &waiting, ground));
                    let (moves, names) = moves?;
                    inside = names;
                    if let Some(at) = &kept_at {
                        let out: Vec<[f32; 3]> = moves.iter().map(|m| m.to_array()).collect();
                        kept_steps::save(at, &seen, step_deps(&[], &entries, &world, &sigs, &before, &waiting, &seen), &out);
                    }
                    moves
                }
            };
            if times {
                let names: Vec<&str> = members.iter().map(|&x| entries[x].path.as_str()).collect();
                eprintln!("    {} (dropped together): {} in {:.2} s", names.join(", "), if was_kept { "kept" } else { "worked out" }, tu.secs());
            }
            for (k, &x) in members.iter().enumerate() {
                let said = if moves[k].y - gaps[k] > 1e-6 {
                    format!("dropped (it started inside {}, so it came up {} to rest on it)", inside[k].as_deref().unwrap_or("something"), fmt_len(moves[k].y - gaps[k]))
                } else {
                    "dropped".to_string()
                };
                notes.push(apply_move(scene, &entries[x].path, &entries[x].chain, moves[k], &said));
            }
            continue;
        }
        let x = placed[xi];
        let mut time = PlaceTime(crate::Watch::start(), entries[x].path.clone(), false);
        pending[xi] = false;
        let xpath = entries[x].path.clone();
        let chain = entries[x].chain.clone();
        let mut waiting: Vec<String> = (0..placed.len()).filter(|&i| pending[i]).map(|i| entries[placed[i]].path.clone()).collect();
        waiting.extend(later_on(xi, &unplaced));
        let still = |p: &str| waiting.iter().any(|w| within(p, w));
        let steps = get(&scene.objects, &chain).place.clone();
        let mut ctx = sdf::Ctx::new(&scene.defs, mats);
        let mover_sdf = subtree_sdf(&scene.objects, &chain, &xpath, &mut ctx)?;
        // The whole body, made only when the steps are worked out (not kept).
        let mover_voxel = voxel_of(&scene.objects, &chain);
        let mover_sig = kept_steps::subtree_sig(&scene.objects, &chain, &xpath, mover_voxel, shared);
        let (mover_bounds, made) = bounds_or_body(mover_sig, || Body::new(xpath.clone(), xpath.clone(), None, &mover_sdf, mover_voxel));
        if mover_bounds.is_empty() {
            return Err(Error(format!("{xpath}: place: it has no shape (nor any child with one), so nothing to place")));
        }
        let mover_cell = std::cell::OnceCell::new();
        if let Some(b) = made {
            let _ = mover_cell.set(b);
        }
        let mover_body = || mover_cell.get_or_init(|| Body::new(xpath.clone(), xpath.clone(), None, &mover_sdf, mover_voxel));
        // Targets: whole objects with their children (minus this object), or one part.
        let targets_of = |name: &str, ctx: &mut sdf::Ctx| -> Result<Targets> {
            let who = format!("{xpath}: place");
            let (obj, part) = match name.split_once('#') {
                Some((o, p)) => (o, Some(p)),
                None => (name, None),
            };
            let ti = find_from(&entries, obj, &xpath, &who)?;
            let tpath = entries[ti].path.clone();
            let bodies = match part {
                Some(p) => {
                    let s = part_sdf(&scene.objects, &entries[ti].chain, &tpath, p, ctx, &who)?;
                    vec![(Body::new(format!("{tpath}#{p}"), tpath.clone(), Some(p.to_string()), &s, voxel_of(&scene.objects, &entries[ti].chain)), Vec3::ZERO)]
                }
                None => entries
                    .iter()
                    .enumerate()
                    .filter(|(i, e)| (if whole_target(&entries, obj, ti) { within(&e.path, &tpath) } else { *i == ti }) && !within(&e.path, &xpath))
                    .filter_map(|(i, e)| e.body.map(|b| (world.body(b), shift[i])))
                    .collect(),
            };
            if bodies.iter().all(|(b, _)| b.bounds.is_empty()) {
                return Err(Error(format!("{who}: {name} has no shape to place against")));
            }
            Ok(Targets { bodies })
        };
        // A whole cloth object a step is placed on.
        let cloth_at = |name: &str| -> Option<usize> {
            let ti = find_from(&entries, name, &xpath, "").ok()?;
            get(&scene.objects, &entries[ti].chain).cloth.is_some().then_some(ti)
        };
        // Kept from before: keyed by the object with everything in it (and its
        // steps), checked against what it is placed against and what is near.
        let named = keep.then(|| -> Option<Vec<Sig>> {
            let mut named = Vec::new();
            for step in &steps {
                for t in step_targets(step) {
                    let (obj, part) = match t.split_once('#') {
                        Some((o, p)) => (o, Some(p)),
                        None => (t, None),
                    };
                    let ti = find_from(&entries, obj, &xpath, "").ok()?;
                    let tpath = &entries[ti].path;
                    // On a cloth: its worked-out sheet (in its shape) where it is now.
                    if part.is_none() && cloth_at(obj).is_some() {
                        let v = voxel_of(&scene.objects, &entries[ti].chain);
                        let sh: Vec<u8> = shift[ti].to_array().iter().flat_map(|v| v.to_bits().to_le_bytes()).collect();
                        named.push(kept_steps::sig(&[b"cloth", &kept_steps::subtree_sig(&scene.objects, &entries[ti].chain, tpath, v, shared).to_le_bytes(), &sh]));
                        continue;
                    }
                    match part {
                        Some(p) => {
                            let v = voxel_of(&scene.objects, &entries[ti].chain);
                            named.push(kept_steps::part_sig(kept_steps::subtree_sig(&scene.objects, &entries[ti].chain, tpath, v, shared), Some(p)));
                        }
                        None => {
                            let whole = whole_target(&entries, obj, ti);
                            for (i, e) in entries.iter().enumerate() {
                                if let (true, Some(b)) = ((if whole { within(&e.path, tpath) } else { i == ti }) && !within(&e.path, &xpath), e.body) {
                                    let sh: Vec<u8> = shift[i].to_array().iter().flat_map(|v| v.to_bits().to_le_bytes()).collect();
                                    named.push(kept_steps::sig(&[&sigs[b].to_le_bytes(), &sh]));
                                }
                            }
                        }
                    }
                }
            }
            Some(named)
        })
        .flatten();
        let kept_at = named.as_ref().and_then(|_| {
            let v = voxel_of(&scene.objects, &chain);
            kept_steps::at(b"placed", kept_steps::sig(&[&kept_steps::subtree_sig(&scene.objects, &chain, &xpath, v, shared).to_le_bytes(), no_ground]))
        });
        // Only a drop or a settle lands on whatever is there: onTop, against
        // and apart ask only what they name (a palm onTop the ground does not
        // change for a fern put under its leaves).
        let falls = steps.iter().any(|s| matches!(s, Place::Drop { .. } | Place::Settle {}));
        let looked = |seen: &[kept_steps::Seen]| -> Vec<kept_steps::Seen> { if falls { seen.to_vec() } else { Vec::new() } };
        let kept: Option<Moved> = kept_at.as_deref().and_then(|at| kept_steps::load(at, |seen| step_deps(named.as_deref().unwrap_or(&[]), &entries, &world, &sigs, &shift, &waiting, &looked(seen))));
        let was_kept = kept.is_some();
        let moved = match kept {
            Some(m) => m,
            None => {
                let (worked, seen) = kept_steps::noting(|| -> Result<Moved> {
                    let mover = mover_body();
                    let mut d = Vec3::ZERO;
                    let mut said = Vec::new();
                    let mut settled: Option<crate::settle::Settled> = None;
                    for step in &steps {
                        let who = format!("{xpath}: place");
                        match step {
                            Place::OnTop { target, gap, by } if cloth_at(target).is_some() => {
                                // On a cloth: thin, soft and folded, measured on a grid of
                                // spots (the exact slide down onto thousands of triangles took
                                // a minute; a spot's worth of sinking in is no matter on cloth).
                                let ti = cloth_at(target).unwrap();
                                let cloth = Sdf::transform(shift[ti], [0.0; 3], Vec3::ONE, own_sdf(&scene.objects, &entries[ti].chain, &entries[ti].path, &mut ctx)?);
                                let rest = match by {
                                    Some(by) => resting_sdf(&scene.objects, &entries, &chain, &xpath, by, &mut ctx, &format!("{who}: onTop {target}"))?,
                                    None => mover_sdf.clone(),
                                };
                                let moved = Sdf::transform(d, [0.0; 3], Vec3::ONE, rest);
                                let size = mover.bounds.size();
                                let n = ((size.x.max(size.z) / mover.voxel).ceil() as usize).clamp(16, 120);
                                let down = crate::surface::Frame::new(-Vec3::Y).unwrap();
                                match crate::surface::lift_onto(&cloth, &moved, down, n) {
                                    Some(l) => d.y += l + *gap,
                                    None => {
                                        return Err(Error(format!(
                                            "{who}: onTop {target}: nothing of {target} is under {xpath} (seen from above they do not overlap); move it over {target} first"
                                        )))
                                    }
                                }
                                said.push(format!("on top of {target}"));
                            }
                            Place::OnTop { target, gap, by } => {
                                let t = targets_of(target, &mut ctx)?;
                                let tb = t.bounds();
                                // Only the part that rests (`by`) is brought down onto it.
                                let rest_body;
                                let mover = match by {
                                    Some(by) => {
                                        let rs = resting_sdf(&scene.objects, &entries, &chain, &xpath, by, &mut ctx, &format!("{who}: onTop {target}"))?;
                                        rest_body = Body::new(format!("{xpath} ({by})"), xpath.clone(), None, &rs, mover_voxel);
                                        if rest_body.bounds.is_empty() {
                                            return Err(Error(format!("{who}: onTop {target}: by {by:?} has no shape")));
                                        }
                                        &rest_body
                                    }
                                    None => mover,
                                };
                                // Start above it, then come straight down.
                                let lift = (tb.max.y + mover.voxel - (mover.bounds.min.y + d.y)).max(0.0);
                                d.y += lift;
                                let reach = mover.bounds.min.y + d.y - tb.min.y + mover.voxel;
                                match t.slide(&mover, d, -Vec3::Y, reach) {
                                    Some(s) => d.y -= s - *gap,
                                    None => {
                                        return Err(Error(format!(
                                            "{who}: onTop {target}: nothing of {target} is under {xpath} (seen from above they do not overlap); move it over {target} first"
                                        )))
                                    }
                                }
                                said.push(format!("on top of {target}"));
                            }
                            Place::OnRope { rope, at, gap } => {
                                let w = format!("{who}: onRope {rope}");
                                if !(0.0..=1.0).contains(at) {
                                    return Err(Error(format!("{w}: at must be from 0 (its from end) to 1 (its to end), got {at}")));
                                }
                                let ri = find(&entries, rope, &w)?;
                                let ro = get(&scene.objects, &entries[ri].chain);
                                let Some(r) = &ro.rope else {
                                    return Err(Error(format!("{w}: {rope} is not a rope (give an object made with .rope(...))")));
                                };
                                let Some(line) = ro.rope_line.clone() else {
                                    return Err(Error(format!("{w}: {rope} has not been hung yet (put {rope} earlier in the scene)")));
                                };
                                let line: Vec<Vec3> = line.iter().map(|p| Vec3::from(*p) + shift[ri]).collect();
                                let p = crate::rope::point_along(&line, *at);
                                let mb = Aabb::new(mover.bounds.min + d, mover.bounds.max + d);
                                let top = Vec3::new(mb.center().x, mb.max.y, mb.center().z);
                                let radius = r.links.map_or(r.radius, |l| crate::rope::link_width(l, r.radius) * 0.5);
                                d += p - Vec3::Y * (radius + *gap) - top;
                                said.push(format!("hung under {rope} at {at}"));
                            }
                            Place::Against { target, dir, gap } => {
                                let dir = unit(&format!("{who}: against {target}"), *dir)?;
                                let t = targets_of(target, &mut ctx)?;
                                let tb = t.bounds();
                                let reach = mover.bounds.union(&tb).size().length() * 2.0 + 1.0;
                                match t.slide(&mover, d, dir, reach) {
                                    Some(s) => d += dir * (s - *gap),
                                    None => {
                                        return Err(Error(format!(
                                            "{who}: against {target}: moving {} it never touches {target}; point dir at it",
                                            fmt_dir(dir)
                                        )))
                                    }
                                }
                                said.push(format!("against {target} ({})", fmt_dir(dir)));
                            }
                            Place::Apart { targets, dir, gap } => {
                                let dir = dir.map(|v| unit(&format!("{who}: apart"), v)).transpose()?;
                                let mut all = Targets { bodies: Vec::new() };
                                for name in targets {
                                    all.bodies.extend(targets_of(name, &mut ctx)?.bodies);
                                }
                                let moved = all.worst_overlap(&mover, d).is_some();
                                if moved {
                                    // Every way to try: the given one, or the ways out of each
                                    // thing it is in plus the six axes. Along each, move until clear
                                    // of all of them; take the shortest.
                                    let ways = match dir {
                                        Some(v) => vec![v],
                                        None => {
                                            let mut w = all.pushes(&mover, d);
                                            for a in [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::X, -Vec3::Y, -Vec3::Z] {
                                                if !w.iter().any(|v| v.dot(a) > 0.9999) {
                                                    w.push(a);
                                                }
                                            }
                                            w
                                        }
                                    };
                                    // Never deeper under the ground than it started.
                                    let floor = if ground { (mover.bounds.min.y + d.y).min(0.0) - mover.voxel * 0.1 } else { f32::NEG_INFINITY };
                                    let clear: Vec<(f32, Vec3)> = ways.iter().filter_map(|&v| all.clear_along(&mover, d, v).map(|far| (far, v))).collect();
                                    let best = clear
                                        .iter()
                                        .copied()
                                        .filter(|(far, v)| mover.bounds.min.y + d.y + v.y * (far + gap.max(0.0)) >= floor)
                                        .min_by(|a, b| a.0.total_cmp(&b.0));
                                    let Some((far, way)) = best else {
                                        let (i, th, _) = all.worst_overlap(&mover, d).unwrap();
                                        let why = if clear.is_empty() {
                                            format!("moving {} runs into the others", dir.map_or("any way tried".to_string(), fmt_dir))
                                        } else {
                                            format!("moving {} would take it under the ground", dir.map_or("the only clear ways".to_string(), fmt_dir))
                                        };
                                        return Err(Error(format!(
                                            "{who}: apart: no way out found: it is {} into {} and {why}; give another dir or move it first",
                                            fmt_len(th),
                                            all.bodies[i].0.path
                                        )));
                                    };
                                    d += way * (far + gap.max(0.0));
                                }
                                said.push(if moved { format!("out of {}", targets.join(", ")) } else { format!("already clear of {}", targets.join(", ")) });
                            }
                            Place::Settle {} => {
                                // Everything outside this object, and the ground all around.
                                let mut t = Targets {
                                    bodies: entries
                                        .iter()
                                        .enumerate()
                                        .filter(|(_, e)| !within(&e.path, &xpath) && !still(&e.path))
                                        .filter_map(|(i, e)| e.body.filter(|&b| !world.bounds[b].is_empty()).map(|b| (world.body(b), shift[i])))
                                        .collect(),
                                };
                                let mb = Aabb::new(mover.bounds.min + d, mover.bounds.max + d);
                                if ground {
                                    t.bodies.push((ground_under(&mb.expand(mb.size().max_element()), mover.voxel), Vec3::ZERO));
                                }
                                // The object turned and moved by a world change, built with one
                                // world transform, its parents' too (turns on turns would loosen
                                // its intervals).
                                let objs = &scene.objects;
                                let parent = parent_world(objs, &chain);
                                let (ps, pr, _) = parent.to_scale_rotation_translation();
                                let shape = |change: Mat4| -> Result<Sdf> {
                                    let mut o = get(objs, &chain).clone();
                                    let t = posed(objs, &chain, &o.transform, change, &xpath)?;
                                    let q = pr * crate::euler_quat(t.rotate);
                                    let (z, y, x) = q.to_euler(glam::EulerRot::ZYX);
                                    o.transform.translate = parent.transform_point3(Vec3::from(t.translate)).into();
                                    o.transform.rotate = [x.to_degrees(), y.to_degrees(), z.to_degrees()];
                                    o.transform.scale = (Vec3::from(t.scale) * ps.x).into();
                                    let mut ctx = sdf::Ctx::new(&scene.defs, mats);
                                    object_sdf(&o, &xpath, &mut ctx)
                                };
                                let st = crate::settle::settle(&xpath, &shape, d, mover.voxel, &t)?;
                                said.push(if st.wedged {
                                    format!("settled (held only from the sides, wedged; nothing under it; tipped {:.0} degrees)", st.tipped)
                                } else if !st.rested {
                                    format!("settled (still tipping after many rests, tipped {:.0} degrees; it stops there)", st.tipped)
                                } else if st.tipped > 0.05 {
                                    format!("settled (tipped {:.0} degrees)", st.tipped)
                                } else {
                                    "settled".to_string()
                                });
                                settled = Some(st);
                            }
                            Place::Drop { gap } => {
                                // Everything outside this object, plus the ground under it.
                                let mut t = Targets {
                                    bodies: entries
                                        .iter()
                                        .enumerate()
                                        .filter(|(_, e)| !within(&e.path, &xpath) && !still(&e.path))
                                        .filter_map(|(i, e)| e.body.filter(|&b| !world.bounds[b].is_empty()).map(|b| (world.body(b), shift[i])))
                                        .collect(),
                                };
                                let scene_ground = ground;
                                let mb = Aabb::new(mover.bounds.min + d, mover.bounds.max + d);
                                let pad = mb.size().max_element() + 1.0;
                                let half = Vec3::new(mb.size().x * 0.5 + pad, pad * 0.5, mb.size().z * 0.5 + pad);
                                let ground = Sdf::Prim {
                                    prim: crate::prim::Prim::Box { half, round: 0.0 },
                                    c: Vec3::ONE,
                                    m: 0,
                                };
                                let ground = Sdf::transform(Vec3::new(mb.center().x, -half.y, mb.center().z), [0.0; 3], Vec3::ONE, ground);
                                if scene_ground {
                                    t.bodies.push((Body::new("the ground".into(), "the ground".into(), None, &ground, mover.voxel), Vec3::ZERO));
                                }
                                // Out of anything it starts in (upward), then down.
                                let (start, inside) = (d.y, t.worst_overlap(&mover, d).map(|(i, _, _)| t.bodies[i].0.path.clone()));
                                for _ in 0..8 {
                                    let up = t.back_out(&mover, d, Vec3::Y);
                                    if up <= 0.0 {
                                        break;
                                    }
                                    d.y += up;
                                }
                                let reach = mover.bounds.min.y + d.y + mover.voxel + 1.0;
                                match t.slide(&mover, d, -Vec3::Y, reach) {
                                    Some(s) => d.y -= s - gap.max(0.0),
                                    None => return Err(Error(format!("{who}: drop: found nothing under it, {}", nothing_under(scene_ground)))),
                                }
                                said.push(match inside {
                                    Some(what) if d.y - gap.max(0.0) > start + 1e-6 => {
                                        format!("dropped (it started inside {what}, so it came up {} to rest on it)", fmt_len(d.y - start))
                                    }
                                    _ => "dropped".to_string(),
                                });
                            }
                        }
                    }
                    Ok(Moved { d: d.to_array(), change: settled.map(|st| (st.change * Mat4::from_translation(d)).to_cols_array()), said: said.join(", then ") })
                });
                let worked = worked?;
                if let Some(at) = &kept_at {
                    kept_steps::save(at, &seen, step_deps(named.as_deref().unwrap_or(&[]), &entries, &world, &sigs, &shift, &waiting, &looked(&seen)), &worked);
                }
                worked
            }
        };
        time.2 = was_kept;
        let d = Vec3::from(moved.d);
        if let Some(change) = moved.change {
            let change = Mat4::from_cols_array(&change);
            notes.push(apply_pose(scene, &xpath, &chain, change, &moved.said)?);
            // Turned: its shapes (and its children's) are built again where they are now.
            for (i, e) in entries.iter().enumerate() {
                if within(&e.path, &xpath) {
                    shift[i] = Vec3::ZERO;
                    if let Some(b) = e.body {
                        let mut ctx = sdf::Ctx::new(&scene.defs, mats);
                        let s = own_sdf(&scene.objects, &e.chain, &e.path, &mut ctx)?;
                        let v = voxel_of(&scene.objects, &e.chain);
                        sigs[b] = kept_steps::body_sig(&scene.objects, &e.chain, &e.path, v, shared);
                        world.set(b, s, v, sigs[b]);
                    }
                }
            }
            continue;
        }
        for (i, e) in entries.iter().enumerate() {
            if within(&e.path, &xpath) {
                shift[i] += d;
            }
        }
        notes.push(apply_move(scene, &xpath, &chain, d, &moved.said));
    }
    Ok(notes)
}

/// Every object's own shape in world space (see `World::new`), made into a
/// body only when a step works something out with it. Their boxes are kept on
/// disk by the body's fingerprint, so a scene whose steps are all kept from
/// before builds no body at all (a big scene's bodies took a minute or more).
struct Shapes {
    raw: Vec<(String, Sdf, f32)>,
    bounds: Vec<Aabb>,
    built: Vec<std::sync::OnceLock<Body>>,
}

impl Shapes {
    /// The bodies of `raw` (path, world shape, voxel) with fingerprints `sigs`.
    fn new(raw: Vec<(String, Sdf, f32)>, sigs: &[Sig]) -> Shapes {
        let built: Vec<std::sync::OnceLock<Body>> = raw.iter().map(|_| std::sync::OnceLock::new()).collect();
        let kept: Vec<Option<Aabb>> = sigs.iter().map(|&s| kept_steps::kept_bounds(s)).collect();
        // The ones not kept, built at once.
        let missing: Vec<usize> = (0..raw.len()).filter(|&i| kept[i].is_none()).collect();
        let made = crate::par::par_map(&missing, |&i| {
            let (path, s, v) = &raw[i];
            Body::new(path.clone(), path.clone(), None, s, *v)
        });
        for (i, b) in missing.into_iter().zip(made) {
            kept_steps::keep_bounds(sigs[i], &b.bounds);
            let _ = built[i].set(b);
        }
        let bounds = (0..raw.len()).map(|i| kept[i].unwrap_or_else(|| built[i].get().map_or(Aabb::EMPTY, |b| b.bounds))).collect();
        Shapes { raw, bounds, built }
    }

    fn body(&self, b: usize) -> Body {
        self.built[b]
            .get_or_init(|| {
                let (path, s, v) = &self.raw[b];
                Body::new(path.clone(), path.clone(), None, s, *v)
            })
            .clone()
    }

    /// Body `b` made again from `s` (it turned).
    fn set(&mut self, b: usize, s: Sdf, voxel: f32, sig: Sig) {
        let body = Body::new(self.raw[b].0.clone(), self.raw[b].0.clone(), None, &s, voxel);
        kept_steps::keep_bounds(sig, &body.bounds);
        self.bounds[b] = body.bounds;
        self.raw[b] = (self.raw[b].0.clone(), s, voxel);
        self.built[b] = std::sync::OnceLock::new();
        let _ = self.built[b].set(body);
    }
}

/// The box of a body (made from `make`) with fingerprint `sig`: kept from
/// before, or worked out now (and kept), with the body when it was made.
fn bounds_or_body(sig: Sig, make: impl FnOnce() -> Body) -> (Aabb, Option<Body>) {
    match kept_steps::kept_bounds(sig) {
        Some(b) => (b, None),
        None => {
            let b = make();
            kept_steps::keep_bounds(sig, &b.bounds);
            (b.bounds, Some(b))
        }
    }
}

/// What one object's place steps worked out (kept between commands): its move,
/// or for a settle the whole change (a turn and a move), and what it said.
#[derive(serde::Serialize, serde::Deserialize)]
struct Moved {
    d: [f32; 3],
    change: Option<[f32; 16]>,
    said: String,
}

/// The fingerprint of what a step depended on (see `kept_steps::deps_sig`):
/// the `named` shapes, and every body reaching into `seen`.
fn step_deps(named: &[Sig], entries: &[Entry], world: &Shapes, sigs: &[Sig], shift: &[Vec3], waiting: &[String], seen: &[kept_steps::Seen]) -> Sig {
    let all = entries.iter().enumerate().filter_map(|(i, e)| {
        e.body.map(|b| kept_steps::Dep { bounds: world.bounds[b], sig: sigs[b], shift: shift[i], waiting: waiting.iter().any(|w| within(&e.path, w)) })
    });
    kept_steps::deps_sig(named, all, seen)
}

/// Steps that sink the object in on purpose (`onTop` or `against` with a
/// negative gap) kept as `setInto` its target when the steps are cleared:
/// `check` then counts that overlap as meant, as a scatter's negative gap.
fn sunk_into(o: &mut crate::ir::Object) {
    for step in &o.place {
        if let Place::OnTop { target, gap, .. } | Place::Against { target, gap, .. } = step {
            let t = target.split_once('#').map_or(target.as_str(), |(t, _)| t);
            if *gap < 0.0 && !t.is_empty() && !o.set_into.iter().any(|x| x == t) {
                o.set_into.push(t.to_string());
            }
        }
    }
}

/// Moves the object at `chain` by `d` (world space), clears its steps, and says
/// where it went.
fn apply_move(scene: &mut Scene, path: &str, chain: &[usize], d: Vec3, said: &str) -> String {
    scene.moved.push(path.to_string());
    let parent = parent_world(&scene.objects, chain);
    let local = parent.inverse().transform_vector3(d);
    let o = get_mut(&mut scene.objects, chain);
    for k in 0..3 {
        o.transform.translate[k] += local[k];
    }
    sunk_into(o);
    o.place.clear();
    let at = parent.transform_point3(Vec3::from(o.transform.translate));
    let moved = if d.length() < 1e-6 { "did not move".to_string() } else { format!("moved {} {}", fmt_len(d.length()), fmt_dir(d / d.length())) };
    format!("{path}: {said}: {moved}, now at [{:.3}, {:.3}, {:.3}]", at.x, at.y, at.z)
}

/// An object's own shape (without children) in world space.
pub(crate) fn own_sdf(objs: &[Object], chain: &[usize], path: &str, ctx: &mut sdf::Ctx) -> Result<Sdf> {
    let mut s = sdf::compile_object_shape(get(objs, chain), ctx, path)?;
    for k in (1..=chain.len()).rev() {
        let t = &get(objs, &chain[..k]).transform;
        s = Sdf::transform(t.translate.into(), t.rotate, t.scale.into(), s);
    }
    Ok(s)
}

/// The transform of the object at `chain` (now `t`) after it is turned and moved
/// by `change` in world space.
fn posed(objs: &[Object], chain: &[usize], t: &crate::ir::Transform, change: Mat4, path: &str) -> Result<crate::ir::Transform> {
    let parent = parent_world(objs, chain);
    let (ps, _, _) = parent.to_scale_rotation_translation();
    if (ps.x - ps.y).abs() > 1e-4 * ps.x.abs() || (ps.x - ps.z).abs() > 1e-4 * ps.x.abs() {
        return Err(Error(format!("{path}: place: settle turns the object, which needs its parents scaled the same in every direction (got {ps:?})")));
    }
    // The change in the parent's space: a turn and a move.
    let m = parent.inverse() * change * parent;
    let (_, rot, _) = m.to_scale_rotation_translation();
    let q = rot * crate::euler_quat(t.rotate);
    let (z, y, x) = q.to_euler(glam::EulerRot::ZYX);
    let round = |v: f32| (v * 1e4).round() / 1e4;
    let mut out = t.clone();
    out.translate = m.transform_point3(Vec3::from(t.translate)).into();
    out.rotate = [round(x.to_degrees()), round(y.to_degrees()), round(z.to_degrees())];
    Ok(out)
}

/// Turns and moves the object at `chain` by `change` (world space), clears its
/// steps, and says where it went.
fn apply_pose(scene: &mut Scene, path: &str, chain: &[usize], change: Mat4, said: &str) -> Result<String> {
    let t = posed(&scene.objects, chain, &get(&scene.objects, chain).transform, change, path)?;
    let parent = parent_world(&scene.objects, chain);
    let o = get_mut(&mut scene.objects, chain);
    o.transform = t;
    sunk_into(o);
    o.place.clear();
    let at = parent.transform_point3(Vec3::from(o.transform.translate));
    Ok(format!("{path}: {said}, now at [{:.3}, {:.3}, {:.3}]", at.x, at.y, at.z))
}

/// The end of "found nothing under it, ...".
fn nothing_under(ground: bool) -> &'static str {
    if ground { "not even the ground" } else { "and the scene has no ground (ground: false)" }
}

/// The ground (y = 0) as a slab under `b`.
fn ground_under(b: &Aabb, voxel: f32) -> Body {
    let pad = b.size().max_element() + 1.0;
    let half = Vec3::new(b.size().x * 0.5 + pad, pad * 0.5, b.size().z * 0.5 + pad);
    let g = Sdf::Prim { prim: crate::prim::Prim::Box { half, round: 0.0 }, c: Vec3::ONE, m: 0 };
    let g = Sdf::transform(Vec3::new(b.center().x, -half.y, b.center().z), [0.0; 3], Vec3::ONE, g);
    Body::new("the ground".into(), "the ground".into(), None, &g, voxel)
}

/// Drops `members` (entry indices, with their whole bodies `movers`) all at once:
/// everything falls together, so what is still falling never meets; the one with
/// the shortest fall lands, the rest fall on and may land on it. What is still
/// to fall later (`waiting`) holds nothing up. Returns each member's world move.
#[allow(clippy::too_many_arguments)]
fn drop_together(members: &[usize], movers: &[Body], gaps: &[f32], entries: &[Entry], world: &Shapes, shift: &mut [Vec3], waiting: &[String], ground: bool) -> Result<(Vec<Vec3>, Vec<Option<String>>)> {
    let n = members.len();
    let mut moves = vec![Vec3::ZERO; n];
    let mut settled = vec![false; n];
    let mut fallen = 0.0f32;
    let falling = |settled: &[bool], path: &str| {
        (0..n).any(|k| !settled[k] && within(path, &entries[members[k]].path)) || waiting.iter().any(|w| within(path, w))
    };
    // The bodies of the entries `pick` keeps that are not still falling.
    let targets = |settled: &[bool], shift: &[Vec3], pick: &dyn Fn(&Entry) -> bool| Targets {
        bodies: entries
            .iter()
            .enumerate()
            .filter(|(_, e)| pick(e) && !falling(settled, &e.path))
            .filter_map(|(i, e)| e.body.filter(|&b| !world.bounds[b].is_empty()).map(|b| (world.body(b), shift[i])))
            .collect(),
    };
    // Where falling one `k` stops (how far it has fallen then) on `t`, starting
    // from `fallen`; less than `fallen` when it starts inside one and comes up.
    let stop = |k: usize, t: &Targets, fallen: f32| -> Option<f32> {
        let m = &movers[k];
        let d = Vec3::new(0.0, -fallen, 0.0);
        let up = t.back_out(m, d, Vec3::Y);
        if up > 0.0 {
            return Some(fallen - up);
        }
        let reach = m.bounds.min.y - fallen + m.voxel + 1.0;
        t.slide(m, d, -Vec3::Y, reach).map(|s| fallen + s)
    };
    // First, each one onto everything not falling and the ground. After that, a
    // landing can only shorten a fall onto the one that just landed, so only that
    // one is checked (the whole pile costs n² slides, not n³).
    let mut at = Vec::with_capacity(n);
    // What each one starts inside (said when it comes up out of it).
    let mut inside = vec![None; n];
    for k in 0..n {
        let mut t = targets(&settled, shift, &|_| true);
        if ground {
            t.bodies.push((ground_under(&movers[k].bounds, movers[k].voxel), Vec3::ZERO));
        }
        match stop(k, &t, 0.0) {
            Some(s) => {
                if s < 0.0 {
                    inside[k] = t.worst_overlap(&movers[k], Vec3::ZERO).map(|(i, _, _)| t.bodies[i].0.path.clone());
                }
                at.push(s)
            }
            None => return Err(Error(format!("{}: place: drop: found nothing under it, {}", movers[k].path, nothing_under(ground)))),
        }
    }
    for _ in 0..n {
        let Some(k) = (0..n).filter(|&k| !settled[k]).min_by(|&a, &b| at[a].total_cmp(&at[b])) else { break };
        let f = at[k];
        let rest = if f >= fallen {
            fallen = f;
            -fallen
        } else {
            -f
        };
        moves[k] = Vec3::new(0.0, rest + gaps[k], 0.0);
        settled[k] = true;
        let path = &entries[members[k]].path;
        for (i, e) in entries.iter().enumerate() {
            if within(&e.path, path) {
                shift[i] += moves[k];
            }
        }
        let landed = targets(&settled, shift, &|e: &Entry| within(&e.path, path));
        if landed.bodies.is_empty() {
            continue;
        }
        for j in 0..n {
            if !settled[j] {
                if let Some(s) = stop(j, &landed, fallen) {
                    at[j] = at[j].min(s);
                }
            }
        }
    }
    Ok((moves, inside))
}

/// CODETO3D_TIMES=1: how long placing each object took (and whether it was
/// kept from before), said when done.
struct PlaceTime(crate::Watch, String, bool);

impl Drop for PlaceTime {
    fn drop(&mut self) {
        if std::env::var_os("CODETO3D_TIMES").is_some() {
            eprintln!("    placed {} in {:.2} s{}", self.1, self.0.secs(), if self.2 { " (kept from before)" } else { "" });
        }
    }
}
