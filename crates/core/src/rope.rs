//! Ropes and straps: shapes worked out from the placed scene.
//!
//! A rope (cable, chain) hangs between two points with a given length. It is
//! simulated as beads joined by fixed lengths, pulled down and kept outside
//! everything in the scene, so it sags between its ends and lies over what is
//! under it. Then it becomes a tube (or a chain of links) along the beads.
//!
//! A strap is a flat band wrapped tightly around an object in a plane: the
//! object's cut by the plane, wrapped like a rubber band (it goes straight over
//! dents), then thickened outward.
//!
//! Runs after placing and scattering, in scene order: a later rope lies over an
//! earlier one.

use std::collections::HashMap;

use glam::{Mat4, Vec2, Vec3};
use serde_json::{json, Value};

use crate::kept_steps;
use crate::check::World;
use crate::bounds::Aabb;
use crate::ir::{Node, Rope, Scene, Strap};
use crate::sdf::Sdf;
use crate::material::Materials;
use crate::place::{flatten, get, get_mut, parent_world};
use crate::spatial::{self, fmt_len, Body};
use crate::{transform_matrix, Error, Result};

/// Most beads in a rope.
const MOST_BEADS: usize = 400;
/// Simulation steps at most, and how many length passes each step makes.
const STEPS: usize = 3000;
const PASSES: usize = 40;
/// Last rounds where spacing and pushing out take turns.
const CALM: usize = 200;
/// Pull per step (gravity times the step squared, in meters).
const PULL: f32 = 9.8 / (240.0 * 240.0);
/// Directions a strap's outline is measured along.
const STRAP_DIRECTIONS: usize = 128;
/// About how wide each ring of a strap is (see `strap`).
const STRAP_RING: f32 = 0.015;

/// The scene's shape (paint left out) for the ropes and straps, one top-level
/// object at a time: made once, and only the object a rope or strap was just
/// put into is made again. The scene's voxel is measured once.
struct Shapes {
    parts: Vec<Option<Sdf>>,
    voxel: Option<f32>,
}

impl Shapes {
    fn new(scene: &Scene) -> Self {
        Shapes { parts: vec![None; scene.objects.len()], voxel: None }
    }

    /// The top-level objects whose quick box meets `near`.
    fn near(&mut self, scene: &Scene, mats: &Materials, near: Aabb) -> Result<Sdf> {
        let mut children = Vec::new();
        for i in 0..scene.objects.len() {
            if self.parts[i].is_none() {
                self.parts[i] = Some(crate::sdf::compile_top(scene, mats, i)?.shape_only());
            }
            let c = self.parts[i].as_ref().unwrap();
            if !crate::bounds::bounds(c).intersect(&near).is_empty() {
                children.push(c.clone());
            }
        }
        Ok(Sdf::Union { children, k: 0.0 })
    }

    fn voxel(&mut self, scene: &Scene, mats: &Materials) -> Result<f32> {
        if self.voxel.is_none() {
            self.voxel = Some(crate::scene_voxel_size(scene, mats)?);
        }
        Ok(self.voxel.unwrap())
    }

    fn changed(&mut self, top: usize) {
        self.parts[top] = None;
    }
}

/// Works out every rope, strap and cloth (or only those at the paths in
/// `only`). Returns one sentence each.
pub fn resolve(scene: &mut Scene, mats: &Materials, only: Option<&[String]>, keep: bool) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    let mut shapes = Shapes::new(scene);
    let mut entries = Vec::new();
    flatten(&scene.objects, "", &mut Vec::new(), &mut entries);
    // Every cloth's settings and start checked before any falls (each can take
    // minutes).
    {
        let cloths: Vec<(&crate::ir::Cloth, String)> = entries
            .iter()
            .filter_map(|e| {
                let o = get(&scene.objects, &e.chain);
                // (Ones with a shape or place steps of their own are told so below.)
                match (&o.rope, &o.strap, &o.cloth) {
                    (None, None, Some(c)) if o.shape.is_none() && o.place.is_empty() && o.scatter.is_none() => Some((c, format!("{}: cloth", e.path))),
                    _ => None,
                }
            })
            .collect();
        if !cloths.is_empty() {
            // (Settings first: a wrong one is said before the scene is measured.)
            for (c, who) in &cloths {
                crate::cloth::settings(c, who)?;
            }
            let voxel = shapes.voxel(scene, mats)?;
            let near = cloths.iter().map(|(c, _)| crate::cloth::flat_box(c).expand(CLOTH_MARGIN)).fold(Aabb::EMPTY, |a, b| a.union(&b));
            let world = shapes.near(scene, mats, near)?.shape_only();
            crate::cloth::check_starts(scene, mats, &cloths, voxel, &world)?;
        }
    }
    // Cloths worked out side by side ahead of their turn (see `cloths_ahead`):
    // each with its box of reach and its batch.
    let mut ready: HashMap<String, (Result<crate::cloth::Made>, Aabb, usize)> = HashMap::new();
    // The batch, and the boxes of the cloths of it put in the scene so far.
    let mut batch = 0usize;
    let mut placed_in_batch: Vec<Aabb> = Vec::new();
    for (n, e) in entries.iter().enumerate() {
        if only.is_some_and(|o| !o.contains(&e.path)) {
            continue;
        }
        if !ready.contains_key(&e.path) && plain_cloth(scene, e).is_some() {
            batch += 1;
            placed_in_batch.clear();
            for (path, made, reach) in cloths_ahead(scene, mats, &mut shapes, &entries[n..], only)? {
                ready.insert(path, (made, reach, batch));
            }
        }
        let o = get(&scene.objects, &e.chain);
        let kind = match (&o.rope, &o.strap, &o.cloth) {
            (None, None, None) => continue,
            (Some(_), None, None) => "rope",
            (None, Some(_), None) => "strap",
            (None, None, Some(_)) => "cloth",
            _ => return Err(Error(format!("{}: give only one of rope, strap and cloth", e.path))),
        };
        let who = format!("{}: {kind}", e.path);
        if o.shape.is_some() {
            return Err(Error(format!("{who}: the object's shape is made from it; give no shape")));
        }
        if !o.place.is_empty() || o.scatter.is_some() {
            return Err(Error(format!("{who}: cannot also have place steps or scatter")));
        }
        // From world space to the object's own.
        let mut to_local = (parent_world(&scene.objects, &e.chain) * transform_matrix(&o.transform)).inverse();
        // A turn and an uneven stretch together skew space: a shape in the
        // world cannot be written back in the object's own terms.
        let (sc, rot, tr) = to_local.to_scale_rotation_translation();
        if !Mat4::from_scale_rotation_translation(sc, rot, tr).abs_diff_eq(to_local, 1e-4 * to_local.x_axis.length().max(1.0)) {
            return Err(Error(format!(
                "{who}: the object or a parent is turned and stretched more one way than another; put the {kind} in a group scaled the same every way"
            )));
        }
        let mut cloth_thickness = 0.0;
        let mut cloth_surface = None;
        let o_cloth = o.cloth.is_some();
        let mut pose_notes = Vec::new();
        let (shape, note, links) = match (&o.rope, &o.strap, &o.cloth) {
            (Some(r), _, _) => {
                // On a skinned object in a posed scene, ends on the body go
                // where the pose takes them (see `posed_ends`).
                let posed = posed_ends(scene, mats, &e.chain, &e.path, r, &mut pose_notes)?;
                let r = posed.as_ref().unwrap_or(r);
                // Kept from before (see `kept_steps`): keyed by the rope itself,
                // and checked against what it felt: the field in the cells of
                // space it asked about (see `Felt`), not every object near it.
                let at = match (keep, rope_near(r)) {
                    (true, Some(_)) => {
                        let me = serde_json::to_vec(r).unwrap_or_default();
                        let no_ground: &[u8] = if scene.settings.has_ground() { b"" } else { b"no ground" };
                        let voxel = shapes.voxel(scene, mats)?;
                        let shared = kept_steps::shared(scene).sig;
                        // (Its note names the top-level objects it rests on.)
                        let names: Vec<&str> = scene.objects.iter().map(|o| o.name.as_str()).collect();
                        kept_steps::at(b"rope felt", kept_steps::sig(&[&me, who.as_bytes(), no_ground, &voxel.to_le_bytes(), &shared.to_le_bytes(), names.join("/").as_bytes()]))
                    }
                    _ => None,
                };
                let kept = match at.as_deref().and_then(crate::kept::load_bytes).and_then(|b| serde_json::from_slice::<KeptRope>(&b).ok()) {
                    Some(k) => {
                        let near = rope_near(r).expect("checked above");
                        let world = shapes.near(scene, mats, near)?.shape_only();
                        let voxel = shapes.voxel(scene, mats)?;
                        let tapes = spatial::CellTapes::of_tape(std::sync::Arc::new(crate::tape::Tape::compile(&world)), rope_cell(rope_reach(r), voxel));
                        (format!("{:016x}", tapes.cells_sig(&k.felt.cells)) == k.felt.sig).then(|| {
                            let (shape, note, links) = k.out;
                            (shape, format!("{note} (the same as last time: kept from then)"), links)
                        })
                    }
                    None => None,
                };
                match kept {
                    Some(kept) => kept,
                    None => {
                        let mut felt = None;
                        let made = rope(scene, mats, &mut shapes, r, &who, &mut felt)?;
                        if let (Some(at), Some(felt)) = (&at, felt) {
                            if let Ok(b) = serde_json::to_vec(&KeptRope { felt, out: made.clone() }) {
                                crate::kept::save_bytes(at, &b);
                            }
                        }
                        made
                    }
                }
            }
            (_, Some(s), _) => {
                // On a bone in a posed scene: it wraps the body at rest and rides
                // on the bone (as the skin there does), like a strap made
                // without the pose. The stiff pieces the pose is placed with
                // differ from the skin at joints, where straps often sit.
                let rest = get(&scene.objects, &e.chain).posed_from.as_ref().map(|&(m, _)| {
                    let pw = parent_world(&scene.objects, &e.chain);
                    to_local *= pw * m * pw.inverse();
                    let mut r = scene.clone();
                    crate::pose::unpose_scene(&mut r);
                    r
                });
                let scene = rest.as_ref().unwrap_or(scene);
                // Kept from before: a strap only reads the one object it wraps.
                let at = if keep { strap_key(scene, mats, &mut shapes, s, &who)? } else { None };
                let (shape, note, band): (Value, String, Band) = match at.as_deref().and_then(|at| kept_steps::load(at, |_| 0)) {
                    Some(kept) => kept,
                    None => {
                        let made = strap(scene, mats, &mut shapes, s, &who)?;
                        if let Some(at) = &at {
                            kept_steps::save(at, &[], 0, &made);
                        }
                        made
                    }
                };
                // Meshed straight from its middle surface, a sheet as thick as
                // the band (see `band_surface`), as a cloth is.
                if !band.1.is_empty() {
                    let (sc, _, _) = to_local.to_scale_rotation_translation();
                    cloth_surface = Some(std::sync::Arc::new(crate::ir::ClothSurface {
                        points: band.0.iter().map(|&p| to_local.transform_point3(Vec3::from(p))).collect(),
                        triangles: band.1,
                        half: s.thickness * 0.5 * (sc.x + sc.y + sc.z) / 3.0,
                    }));
                }
                (shape, note, None)
            }
            (_, _, Some(c)) => {
                // Worked out ahead, unless a cloth of its batch put in the
                // scene since reaches into where it falls (then again now).
                let made = match ready.remove(&e.path) {
                    Some((made, _, b)) if b == batch && made.as_ref().map_or(true, |m| !placed_in_batch.iter().any(|p| !p.intersect(&m.went).is_empty())) => made?,
                    _ => cloth_now(scene, mats, &mut shapes, c, &who)?,
                };
                placed_in_batch.push(Aabb::from_points(made.points.iter().copied()).expand(made.thickness));
                cloth_thickness = made.thickness;
                // Its surface in the object's own space, to mesh directly.
                let (sc, _, _) = to_local.to_scale_rotation_translation();
                let local: Vec<Vec3> = made.points.iter().map(|&p| to_local.transform_point3(p)).collect();
                cloth_surface = Some(std::sync::Arc::new(crate::ir::ClothSurface {
                    points: local,
                    triangles: made.triangles,
                    half: made.thickness * 0.5 * (sc.x + sc.y + sc.z) / 3.0,
                }));
                let mut shape = made.shape;
                if !c.paint.is_empty() {
                    shape["paint"] = serde_json::to_value(&c.paint).map_err(|err| Error(format!("{who}: paint: {err}")))?;
                }
                (shape, made.note, None)
            }
            _ => unreachable!(),
        };
        let line = o.rope.is_some().then(|| {
            let mut pts = Vec::new();
            line_of(&shape, &mut pts);
            std::sync::Arc::new(pts.iter().map(|p| p.to_array()).collect::<Vec<_>>())
        });
        let shape = local_shape(shape, to_local);
        let node: Node = serde_json::from_value(shape).map_err(|err| Error(format!("{who}: {err}")))?;
        // Thin things need a fine grid: at most half the rope's radius (the
        // strap's or cloth's thickness), unless the object sets its own.
        let thin = match (&o.rope, &o.strap, &o.cloth) {
            (Some(r), _, _) => r.radius,
            (_, Some(s), _) => s.thickness,
            (_, _, Some(_)) => cloth_thickness,
            _ => unreachable!(),
        } * 0.5;
        let mut note = note;
        let fine = if o.voxel_size.is_none() && shapes.voxel(scene, mats)? > thin {
            note += &format!(" (made with a finer voxelSize {} so it comes out clean)", fmt_len(thin));
            Some(thin)
        } else {
            None
        };
        shapes.changed(e.chain[0]);
        let obj = get_mut(&mut scene.objects, &e.chain);
        obj.shape = Some(node);
        obj.cloth_surface = cloth_surface;
        obj.rope_line = line;
        // A chain's links hang free of each other where it is not pulled tight.
        if let (Some(count), None) = (links, obj.pieces) {
            obj.pieces = Some(count as u32);
            obj.pieces_up_to = true;
        }
        if fine.is_some() {
            obj.voxel_size = fine;
        }
        // A cloth's two sides are one thickness apart: simplifying by more than a
        // tenth of it lets long flat triangles dip toward what it lies on, which
        // then shows through in patches.
        if o_cloth && obj.tolerance.is_none() {
            obj.tolerance = Some(cloth_thickness * 0.1);
        }
        notes.push(format!("{}: {note}", e.path));
        notes.extend(pose_notes.into_iter().map(|n| format!("{}: {n}", e.path)));
    }
    Ok(notes)
}

/// The cloth of a plain cloth entry (no shape, place steps or scatter of its
/// own, and not also a rope or strap).
fn plain_cloth<'s>(scene: &'s Scene, e: &crate::place::Entry) -> Option<&'s crate::ir::Cloth> {
    let o = get(&scene.objects, &e.chain);
    match (&o.rope, &o.strap, &o.cloth) {
        (None, None, Some(c)) if o.shape.is_none() && o.place.is_empty() && o.scatter.is_none() => Some(c),
        _ => None,
    }
}

/// What a cloth can touch: the top-level objects near where it can go, and
/// that box.
fn cloth_world(scene: &Scene, mats: &Materials, shapes: &mut Shapes, c: &crate::ir::Cloth) -> Result<(Sdf, Aabb)> {
    let reach = crate::cloth::region(c, scene.settings.has_ground()).expand(CLOTH_MARGIN);
    Ok((shapes.near(scene, mats, reach)?.shape_only(), reach))
}

/// Room round a cloth's box of reach for what it can see there (the points
/// between beads, the thin parts near them, its kept check's cells).
const CLOTH_MARGIN: f32 = 0.25;

fn cloth_now(scene: &Scene, mats: &Materials, shapes: &mut Shapes, c: &crate::ir::Cloth, who: &str) -> Result<crate::cloth::Made> {
    let voxel = shapes.voxel(scene, mats)?;
    let (world, _) = cloth_world(scene, mats, shapes, c)?;
    crate::cloth::cloth(scene, mats, c, who, voxel, &world)
}

/// The cloths from the start of `entries` on that can fall side by side: none
/// before each is likely to end where it goes (each one's flat sheet, let
/// fall straight down and a little round, clear of the others'), and
/// nothing but other cloths comes between them in scene order (a rope or
/// strap before a cloth may change what it lies on). Five furs on benches
/// apart fell one after another, 3 to 6 s each. Each with what it came to
/// and its box of reach. (Whether one before did end where it went after
/// all is looked at when each is put in the scene: then it falls again. A
/// cloth that did not come near another falls the same with it or without:
/// its kept check, too, looks only where it went.)
#[allow(clippy::type_complexity)]
fn cloths_ahead(scene: &Scene, mats: &Materials, shapes: &mut Shapes, entries: &[crate::place::Entry], only: Option<&[String]>) -> Result<Vec<(String, Result<crate::cloth::Made>, Aabb)>> {
    let voxel = shapes.voxel(scene, mats)?;
    let mut list: Vec<(String, &crate::ir::Cloth, Sdf, Aabb, Aabb)> = Vec::new();
    for e in entries {
        if only.is_some_and(|o| !o.contains(&e.path)) {
            continue;
        }
        let o = get(&scene.objects, &e.chain);
        if o.rope.is_none() && o.strap.is_none() && o.cloth.is_none() {
            continue;
        }
        let Some(c) = plain_cloth(scene, e) else { break };
        // Its own settings wrong: said in its turn.
        if crate::cloth::settings(c, &e.path).is_err() {
            break;
        }
        let (world, reach) = cloth_world(scene, mats, shapes, c)?;
        // Where it is likely to go: its flat sheet, down to the bottom of
        // its reach, and a little round.
        let flat = crate::cloth::flat_box(c);
        let lands = Aabb::new(Vec3::new(flat.min.x, reach.min.y, flat.min.z), flat.max).expand(CLOTH_MARGIN);
        if list.iter().any(|(_, _, _, _, other)| !other.intersect(&lands).is_empty()) {
            break;
        }
        list.push((e.path.clone(), c, world, reach, lands));
    }
    if std::env::var_os("CODETO3D_TIMES").is_some() && list.len() > 1 {
        eprintln!("    {} cloths fall side by side: {}", list.len(), list.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join(", "));
    }
    let made = crate::par::par_map(&list, |(path, c, world, _, _)| crate::cloth::cloth(scene, mats, c, &format!("{path}: cloth"), voxel, world));
    Ok(list.into_iter().zip(made).map(|((path, _, _, reach, _), m)| (path, m, reach)).collect())
}

/// A rope whose parent object has a skeleton: in a posed scene, each end on the
/// parent's body (or on an object attached to one of its bones) goes where the
/// pose takes it, and an end away from it stays where it is; the rope then hangs
/// between them in the posed scene. Returns the rope with those ends (None when
/// nothing moved).
///
/// In a scene without a pose, a rope that moves with a bone (`attach`) moves
/// stiffly in every pose: each pose where that pulls an end off what it hangs
/// from gets a warning (with the way out: give the scene that pose).
fn posed_ends(scene: &Scene, mats: &Materials, chain: &[usize], path: &str, r: &Rope, notes: &mut Vec<String>) -> Result<Option<Rope>> {
    let named = [r.from_bone.as_deref(), r.to_bone.as_deref()];
    let sk = (chain.len() >= 2).then(|| get(&scene.objects, &chain[..chain.len() - 1]).skeleton.as_ref()).flatten();
    let Some(sk) = sk else {
        if let Some(b) = named.iter().flatten().next() {
            return Err(Error(format!("{path}: rope: an end moves with bone {b:?}, which needs the rope inside an object with a skeleton")));
        }
        return loose_ends(scene, mats, chain, path, r, notes);
    };
    let parent = get(&scene.objects, &chain[..chain.len() - 1]);
    for b in named.iter().flatten() {
        if !sk.bones.iter().any(|x| &x.name == b) {
            let names: Vec<&str> = sk.bones.iter().map(|x| x.name.as_str()).collect();
            return Err(Error(format!("{path}: rope: the parent has no bone {b:?} (bones: {names:?})")));
        }
    }
    let me = get(&scene.objects, chain);
    let ppath = path.rsplit_once('/').map_or("", |(p, _)| p).to_string();
    // The parent's world, without the pose's move of the rope itself.
    let pw = parent_world(&scene.objects, chain);
    let to_parent = pw.inverse();
    let reach = r.radius * 3.0 + 0.01;
    let mut ctx = crate::sdf::Ctx::new(&scene.defs, mats);
    let ends = [Vec3::from(r.from), Vec3::from(r.to)];
    let words = ["from", "to"];
    // An end named to move with a bone, else the bone under it.
    let follow = |pp: &crate::ir::Object, k: usize, local: Vec3, ctx: &mut crate::sdf::Ctx| -> Result<Option<(Vec3, String)>> {
        match (named[k], &pp.posing) {
            (Some(b), Some(sp)) => Ok(sp.bones.iter().position(|x| x.name == b).map(|i| (sp.mats[i].transform_point3(local), b.to_string()))),
            _ => crate::pose::follow_point(pp, &ppath, local, reach, ctx),
        }
    };
    if parent.posing.is_some() {
        let pose = scene.settings.pose.clone().unwrap_or_default();
        let mut out = r.clone();
        let mut moved = false;
        for k in 0..2 {
            let local = to_parent.transform_point3(ends[k]);
            if let Some((p, bone)) = follow(parent, k, local, &mut ctx)? {
                let w = pw.transform_point3(p);
                if w.distance(ends[k]) > 1e-5 {
                    moved = true;
                    let how = if named[k].is_some() { "moves with" } else { "is on" };
                    notes.push(format!("rope: its end `{}` {how} {bone} and follows it in pose {pose:?}, to [{:.3}, {:.3}, {:.3}]", words[k], w.x, w.y, w.z));
                }
                if k == 0 { out.from = w.to_array() } else { out.to = w.to_array() }
            }
        }
        let span = Vec3::from(out.from).distance(Vec3::from(out.to));
        if moved && out.length < span * 0.999 {
            return Err(Error(format!(
                "{path}: rope: in pose {pose:?} its ends are {} apart, more than its length {}; make it at least that long",
                fmt_len(span),
                fmt_len(out.length)
            )));
        }
        return Ok(moved.then_some(out));
    }
    // No pose: a rope moving stiffly with a bone, and where each pose takes its
    // ends compared with what they hang from.
    if me.attach.is_none() || sk.poses.is_empty() {
        return Ok(None);
    }
    for name in sk.poses.keys() {
        let mut posed = scene.clone();
        if !crate::pose::pose_scene(&mut posed, mats, name)? {
            continue;
        }
        let pp = get(&posed.objects, &chain[..chain.len() - 1]);
        let Some((m, _)) = get(&posed.objects, chain).posed_from else { continue };
        for k in 0..2 {
            let local = to_parent.transform_point3(ends[k]);
            let anchor = follow(pp, k, local, &mut ctx)?.map_or(local, |(p, _)| p);
            let carried = m.transform_point3(local);
            let off = pw.transform_vector3(carried - anchor).length();
            if off > (r.radius * 2.0).max(0.01) {
                notes.push(format!(
                    "rope: WARNING: it moves stiffly with bone {:?}, so in pose {name:?} its end `{}` comes {} away from where it hangs from; give the scene that pose (scene(...).pose({name:?})) so the rope hangs again in it",
                    me.attach.as_deref().unwrap_or(""),
                    words[k],
                    fmt_len(off)
                ));
            }
        }
    }
    Ok(None)
}

/// A rope outside every skinned object (reins from a horse's head to the
/// saddle): in a posed scene, an end on a skinned object's body (or on an object
/// attached to one of its bones) goes where the pose takes it. In a scene
/// without a pose, an end that a skeleton's pose would pull away is warned
/// about (with the way out: give the scene that pose).
fn loose_ends(scene: &Scene, mats: &Materials, chain: &[usize], rpath: &str, r: &Rope, notes: &mut Vec<String>) -> Result<Option<Rope>> {
    let mut all = Vec::new();
    flatten(&scene.objects, "", &mut Vec::new(), &mut all);
    let me = chain.to_vec();
    // Skinned objects outside the rope, each with its world matrix.
    let skinned: Vec<(Vec<usize>, String, Mat4)> = all
        .into_iter()
        .filter(|e| !e.chain.starts_with(&me) && get(&scene.objects, &e.chain).skeleton.is_some())
        .map(|e| {
            let o = get(&scene.objects, &e.chain);
            let w = parent_world(&scene.objects, &e.chain) * transform_matrix(&o.transform);
            (e.chain, e.path, w)
        })
        .collect();
    if skinned.is_empty() {
        return Ok(None);
    }
    let reach = r.radius * 3.0 + 0.01;
    let mut ctx = crate::sdf::Ctx::new(&scene.defs, mats);
    let ends = [Vec3::from(r.from), Vec3::from(r.to)];
    let words = ["from", "to"];
    // Where the pose of `sc` takes world point `p` (with what moved it), if it
    // lies on one of the skinned objects there.
    let follow = |sc: &Scene, p: Vec3, ctx: &mut crate::sdf::Ctx| -> Result<Option<(Vec3, String)>> {
        for (c, path, w) in &skinned {
            let o = get(&sc.objects, c);
            if let Some((q, bone)) = crate::pose::follow_point(o, path, w.inverse().transform_point3(p), reach, ctx)? {
                return Ok(Some((w.transform_point3(q), format!("{path}'s {bone}"))));
            }
        }
        Ok(None)
    };
    if let Some(pose) = scene.settings.pose.clone() {
        let mut out = r.clone();
        let mut moved = false;
        for k in 0..2 {
            if let Some((w, what)) = follow(scene, ends[k], &mut ctx)? {
                if w.distance(ends[k]) > 1e-5 {
                    moved = true;
                    notes.push(format!("rope: its end `{}` is on {what} and follows it in pose {pose:?}, to [{:.3}, {:.3}, {:.3}]", words[k], w.x, w.y, w.z));
                }
                if k == 0 { out.from = w.to_array() } else { out.to = w.to_array() }
            }
        }
        let span = Vec3::from(out.from).distance(Vec3::from(out.to));
        if moved && out.length < span * 0.999 {
            return Err(Error(format!(
                "{rpath}: rope: in pose {pose:?} its ends are {} apart, more than its length {}; make it at least that long",
                fmt_len(span),
                fmt_len(out.length)
            )));
        }
        return Ok(moved.then_some(out));
    }
    // No pose: for each skeleton's pose, how far it would pull an end on the
    // body from where the rope hangs. Only ends on a body are looked at.
    let mut on_body = [false; 2];
    for k in 0..2 {
        for (c, path, w) in &skinned {
            let o = get(&scene.objects, c);
            if o.shape.is_some() {
                let rest = crate::sdf::compile_object_shape(o, &mut ctx, path)?;
                if rest.dist(w.inverse().transform_point3(ends[k])) * w.x_axis.length().min(w.y_axis.length()).min(w.z_axis.length()) <= reach {
                    on_body[k] = true;
                }
            }
        }
    }
    if !on_body.iter().any(|&b| b) {
        return Ok(None);
    }
    let names: std::collections::BTreeSet<String> =
        skinned.iter().flat_map(|(c, _, _)| get(&scene.objects, c).skeleton.as_ref().unwrap().poses.keys().cloned()).collect();
    for name in names {
        let mut posed = scene.clone();
        if !crate::pose::pose_scene(&mut posed, mats, &name)? {
            continue;
        }
        for k in (0..2).filter(|&k| on_body[k]) {
            if let Some((w, what)) = follow(&posed, ends[k], &mut ctx)? {
                let off = w.distance(ends[k]);
                if off > (r.radius * 2.0).max(0.01) {
                    notes.push(format!(
                        "rope: WARNING: its end `{}` is on {what}, which pose {name:?} moves {} away, but the rope hangs only in the scene's own pose; give the scene that pose (scene(...).pose({name:?})) so the rope hangs again in it",
                        words[k],
                        fmt_len(off)
                    ));
                }
            }
        }
    }
    Ok(None)
}

/// The space a rope can reach (none for a rope that makes no sense): a rope of
/// its length between its ends stays within half its length of the line
/// between them (it may be lifted high to drape, so no limit up).
fn rope_near(r: &Rope) -> Option<Aabb> {
    let (a, b) = (Vec3::from(r.from), Vec3::from(r.to));
    let span = a.distance(b);
    if !(r.radius > 0.0 && r.radius.is_finite() && r.length >= span * 0.999 && r.length.is_finite()) {
        return None;
    }
    let (length, reach) = match r.links {
        None => (r.length, r.radius),
        Some(l) => {
            if !(l >= r.radius * MIN_LINK) || !l.is_finite() {
                return None;
            }
            let pitch = link_pitch(l, r.radius);
            let mut count = (((r.length - l) / pitch).round().max(0.0) as usize) + 1;
            while ((count - 1) as f32 * pitch + l) < span {
                count += 1;
            }
            ((count - 1) as f32 * pitch + l, link_width(l, r.radius) * 0.5)
        }
    };
    let mut near = Aabb::from_points([a, b]).expand(length * 0.5 + reach * 4.0);
    near.max.y = f32::INFINITY;
    Some(near)
}

/// Puts a world-space shape into the object's own space.
/// The line along a rope's middle, from its shape (world points): the ends
/// of its pieces (a smooth rope), or its links' middles (a chain).
fn line_of(shape: &Value, out: &mut Vec<Vec3>) {
    let v3 = |v: &Value| Some(Vec3::new(v[0].as_f64()? as f32, v[1].as_f64()? as f32, v[2].as_f64()? as f32));
    let push = |p: Vec3, out: &mut Vec<Vec3>| {
        if out.last().is_none_or(|l: &Vec3| l.distance(p) > 1e-7) {
            out.push(p);
        }
    };
    match shape["op"].as_str() {
        Some("capsule") => {
            if let (Some(a), Some(b)) = (v3(&shape["from"]), v3(&shape["to"])) {
                push(a, out);
                push(b, out);
            }
        }
        Some("union") => {
            for c in shape["children"].as_array().into_iter().flatten() {
                line_of(c, out);
            }
        }
        Some("transform") => {
            if let Some(t) = v3(&shape["translate"]) {
                push(t, out);
            }
        }
        _ => {}
    }
}

/// The point `at` (0 to 1) of the way along a line, by length.
pub(crate) fn point_along(line: &[Vec3], at: f32) -> Vec3 {
    let total: f32 = line.windows(2).map(|w| w[0].distance(w[1])).sum();
    let mut want = total * at.clamp(0.0, 1.0);
    for w in line.windows(2) {
        let l = w[0].distance(w[1]);
        if want <= l && l > 0.0 {
            return w[0].lerp(w[1], want / l);
        }
        want -= l;
    }
    line.last().copied().unwrap_or(Vec3::ZERO)
}

fn local_shape(shape: Value, to_local: Mat4) -> Value {
    if to_local.abs_diff_eq(Mat4::IDENTITY, 1e-7) {
        return shape;
    }
    let (s, r, t) = to_local.to_scale_rotation_translation();
    json!({"op": "transform", "translate": t.to_array(), "rotate": degrees(r), "scale": s.to_array(), "child": shape})
}

/// A turn as degrees around X, then Y, then Z (what a transform's `rotate` reads).
fn degrees(q: glam::Quat) -> [f32; 3] {
    let (z, y, x) = q.to_euler(glam::EulerRot::ZYX);
    [x.to_degrees(), y.to_degrees(), z.to_degrees()]
}

/// The cell size a rope's field is narrowed in (see `spatial::CellTapes`).
fn rope_cell(reach: f32, voxel: f32) -> f32 {
    (reach * 8.0).max(voxel * 4.0)
}

/// How far a rope (or a chain's links) reaches from its middle line.
fn rope_reach(r: &Rope) -> f32 {
    match r.links {
        None => r.radius,
        Some(l) => link_width(l, r.radius) * 0.5,
    }
}

/// What a worked-out rope felt of the scene: the cells of space it asked the
/// field about, and a fingerprint of the field in them (the tape narrowed to
/// each). The rope comes out the same while those are the same, whatever
/// changed elsewhere, even in an object it hangs from (a hull edited at its
/// stern keeps the ropes at its bow).
#[derive(serde::Serialize, serde::Deserialize)]
struct Felt {
    cells: Vec<[i32; 3]>,
    sig: String,
}

/// A rope kept on disk with what it felt.
#[derive(serde::Serialize, serde::Deserialize)]
struct KeptRope {
    felt: Felt,
    out: (Value, String, Option<usize>),
}

/// The scene so far as one body to measure distances to.
/// Only the objects that reach into `near` (it is measured thousands of times:
/// the rest of a big scene would only slow it down).
fn world_body(scene: &Scene, mats: &Materials, shapes: &mut Shapes, near: Aabb) -> Result<(Body, f32)> {
    let sdf = shapes.near(scene, mats, near)?;
    let voxel = shapes.voxel(scene, mats)?;
    Ok((Body::new("world".into(), "world".into(), None, &sdf, voxel), voxel))
}

/// Distance to the scene and the way out, for many points at once.
/// Distance from each point to the scene, and to the ground (y = 0) when `ground`.
fn distances(world: &spatial::CellTapes, pts: &[Vec3], ground: bool) -> Vec<f32> {
    let d = world.field_at(pts);
    d.into_iter().zip(pts).map(|(d, p)| if ground { d.min(p.y) } else { d }).collect()
}

/// Distance to the scene or ground, and the way out of it.
fn field_and_out(world: &spatial::CellTapes, pts: &[Vec3], e: f32, ground: bool) -> Vec<(f32, Vec3)> {
    let near = field_and_out_scene(world, pts, e);
    near.into_iter().zip(pts).map(|((d, out), p)| if ground && p.y < d { (p.y, Vec3::Y) } else { (d, out) }).collect()
}

fn field_and_out_scene(world: &spatial::CellTapes, pts: &[Vec3], e: f32) -> Vec<(f32, Vec3)> {
    let mut all = Vec::with_capacity(pts.len() * 7);
    for &p in pts {
        all.push(p);
        for a in [Vec3::X, Vec3::Y, Vec3::Z] {
            all.push(p + a * e);
            all.push(p - a * e);
        }
    }
    let d = world.field_at(&all);
    d.chunks_exact(7).map(|g| (g[0], Vec3::new(g[1] - g[2], g[3] - g[4], g[5] - g[6]).normalize_or_zero())).collect()
}

/// The rope's shape, a note, and for a chain how many links.
fn rope(scene: &Scene, mats: &Materials, shapes: &mut Shapes, r: &Rope, who: &str, felt: &mut Option<Felt>) -> Result<(Value, String, Option<usize>)> {
    let (a, b) = (Vec3::from(r.from), Vec3::from(r.to));
    let span = a.distance(b);
    if !(r.radius > 0.0) || !r.radius.is_finite() {
        return Err(Error(format!("{who}: radius must be more than 0 (got {})", r.radius)));
    }
    if !(r.length >= span * 0.999) || !r.length.is_finite() {
        return Err(Error(format!(
            "{who}: length {} is shorter than the {} between its ends; give at least that",
            fmt_len(r.length),
            fmt_len(span)
        )));
    }
    if let Some(l) = r.links {
        if !(l >= r.radius * MIN_LINK) || !l.is_finite() {
            return Err(Error(format!(
                "{who}: links must be at least {MIN_LINK} times the wire's radius ({}), got {}, or the links cannot hook through each other",
                fmt_len(r.radius * MIN_LINK),
                fmt_len(l)
            )));
        }
    }
    // A chain is a whole number of links, each hooked into the next, from end to
    // end: its length is the nearest that fits.
    let (length, links) = match r.links {
        None => (r.length, None),
        Some(l) => {
            let pitch = link_pitch(l, r.radius);
            let mut count = (((r.length - l) / pitch).round().max(0.0) as usize) + 1;
            while ((count - 1) as f32 * pitch + l) < span {
                count += 1;
            }
            ((count - 1) as f32 * pitch + l, Some((l, count)))
        }
    };
    // How far from its middle line the rope (or a chain's links) reaches.
    let reach = rope_reach(r);
    let near = rope_near(r).expect("checked above");
    let t0 = std::time::Instant::now();
    let (whole, voxel) = world_body(scene, mats, shapes, near)?;
    let world = spatial::CellTapes::new(&whole, rope_cell(reach, voxel));
    // Ends at or above y = 0: the ground is solid too (a rope lies on the floor),
    // and an end lower than the rope's reach is raised to lie on it.
    let ground = scene.settings.has_ground() && a.y >= 0.0 && b.y >= 0.0;
    let (a, b) = if ground { (a.max(Vec3::new(a.x, reach, a.z)), b.max(Vec3::new(b.x, reach, b.z))) } else { (a, b) };
    // Beads one reach apart, so the straight bit between two beads that bend over
    // a sharp edge does not cut into it.
    let n = ((length / reach).ceil() as usize).clamp(8, MOST_BEADS);
    let seg = length / n as f32;
    // Start as a sagging curve of about the right length, sagging across the line
    // between the ends (down as far as that goes; sideways for a line straight up
    // and down, so the rope hangs in a loop rather than folding onto itself).
    let line = (b - a).normalize_or_zero();
    let mut across = Vec3::NEG_Y - line * line.dot(Vec3::NEG_Y);
    if across.length() < 0.3 {
        across = (Vec3::X - line * line.dot(Vec3::X)).normalize() + Vec3::NEG_Y * 0.3;
    }
    let across = across.normalize();
    let floor = |q: Vec3| if ground { Vec3::new(q.x, q.y.max(reach * 1.1), q.z) } else { q };
    // Ends close together for the length: the two halves would start on one line,
    // so open them sideways into a loop.
    let side = {
        let s = across.cross(if line == Vec3::ZERO { Vec3::Z } else { line });
        if s.length() < 1e-3 { Vec3::X } else { s.normalize() }
    };
    let open = if span < length * 0.3 { 0.15 } else { 0.0 };
    let curve = |sag: f32| -> Vec<Vec3> {
        (0..=n)
            .map(|i| {
                let t = i as f32 / n as f32;
                let bend = 4.0 * sag * t * (1.0 - t);
                floor(a.lerp(b, t) + across * bend + side * (open * sag.abs() * (std::f32::consts::TAU * t).sin()))
            })
            .collect()
    };
    let long = |p: &[Vec3]| p.windows(2).map(|w| w[0].distance(w[1])).sum::<f32>();
    let fit = |sign: f32| {
        let (mut lo, mut hi) = (0.0f32, length);
        for _ in 0..50 {
            let mid = (lo + hi) * 0.5;
            if long(&curve(sign * mid)) < length { lo = mid } else { hi = mid }
        }
        curve(sign * lo)
    };
    // Beads near an end may start inside what the rope hangs from (a hook): those
    // are not pushed out until they are out of it.
    let near_end = |i: usize| (i.min(n - i)) as f32 * seg <= reach * 3.0;
    let inside_count = |p: &[Vec3]| {
        let pts: Vec<Vec3> = (1..n).filter(|&i| !near_end(i)).map(|i| p[i]).collect();
        distances(&world, &pts, ground).iter().filter(|&&d| d <= reach).count()
    };
    // First choice: hanging down (or lying on the floor); then arched up (it falls
    // onto what is below it). When both go through something (an end on a table
    // and the other on the floor beyond it), start high above, clear of
    // everything, and lower the ends slowly into place, so the rope drapes over
    // what is in the way; but only when nothing is above the ends (a ceiling).
    let down = fit(1.0);
    let up = fit(-1.0);
    let (mut p, lift) = match (inside_count(&down), inside_count(&up)) {
        (0, _) => (down, 0.0),
        (_, 0) => (up, 0.0),
        (dn, un) => {
            let column_free = |h: f32| {
                [a, b].iter().all(|&e| {
                    let pts: Vec<Vec3> = (1..=32).map(|k| e + Vec3::Y * (reach * 3.0 + (h - reach * 3.0).max(0.0) * k as f32 / 32.0)).collect();
                    distances(&world, &pts, ground).iter().all(|&d| d > reach)
                })
            };
            let mut h = length * 0.25;
            let lifted = |h: f32| up.iter().map(|&q| q + Vec3::Y * h).collect::<Vec<_>>();
            while inside_count(&lifted(h)) > 0 && h < length * 64.0 + 100.0 {
                h *= 2.0;
            }
            if inside_count(&lifted(h)) == 0 && column_free(h) {
                (lifted(h), h)
            } else if dn <= un {
                (down, 0.0)
            } else {
                (up, 0.0)
            }
        }
    };
    let start = distances(&world, &p, ground);
    let mut skip: Vec<bool> = (0..=n).map(|i| i == 0 || i == n || (near_end(i) && start[i] < reach)).collect();
    // How deep each of those may be: never deeper than it has been (a rope
    // ending on top of a post sank through the post and what it stands on).
    let mut floor: Vec<f32> = start.clone();
    // Lowered at most a quarter of the reach a step, so the rope keeps up.
    let lower = ((lift / (reach * 0.25)).ceil() as usize).min(STEPS);
    let mut prev = p.clone();
    let mut still = 0;
    // Where the beads were 100 steps ago: a rope shaking in place (a chain's links
    // jostling, a rope pressed on an edge) never gets 20 still steps in a row.
    let mut snap: Option<Vec<Vec3>> = None;
    let mut touching = vec![false; n + 1];
    let e = (reach * 0.25).max(voxel * 0.1);
    // Kept a hair further out than the reach, for the same reason as the beads'
    // spacing.
    let keep = reach * 1.05;
    let free_list = |skip: &[bool]| (1..n).filter(|&i| !skip[i]).collect::<Vec<usize>>();
    // The spacing the beads are pulled to: a long thin rope still stretches a
    // little under its weight, so it is shortened until the rope is as long as
    // asked.
    let mut pitch = seg;
    let mut right_length = false;
    let mut steps_run = 0;
    for step in 0..STEPS + lower {
        steps_run = step;
        if step < lower {
            let h = lift * (1.0 - (step + 1) as f32 / lower as f32);
            p[0] = a + Vec3::Y * h;
            p[n] = b + Vec3::Y * h;
        }
        // End beads that have come out of what they started in collide from now on.
        if step % 8 == 0 {
            let held: Vec<usize> = (1..n).filter(|&i| skip[i]).collect();
            if !held.is_empty() {
                let d = distances(&world, &held.iter().map(|&i| p[i]).collect::<Vec<_>>(), ground);
                for (&i, d) in held.iter().zip(d) {
                    if d >= keep {
                        skip[i] = false;
                    }
                }
            }
        }
        for i in 1..n {
            let v = (p[i] - prev[i]) * 0.98 - Vec3::Y * PULL;
            // At most half the reach a step, so it cannot pass through thin things.
            let v = v.clamp_length_max(reach * 0.5);
            prev[i] = p[i];
            p[i] += v;
        }
        if step >= lower && step % 50 == 0 {
            let ratio = long(&p) / length;
            // Within 0.4%: a long rope pulled nearly tight creeps toward the exact
            // length for thousands of steps, with no change one can see.
            right_length = (ratio - 1.0).abs() < 0.004;
            if !right_length {
                // Half-way each time: the rope answers a little late, and the full
                // step swings back and forth.
                let was = pitch;
                pitch = (pitch / ratio.sqrt()).clamp(seg * 0.8, seg);
                // At its limit (a rope pulled tight between ends further apart
                // than its length): the length can't change any more, so it
                // may settle as it is.
                right_length = pitch == was;
            }
        }
        let free = free_list(&skip);
        for pass in 0..PASSES {
            pull_together(&mut p, pitch, pass);
            tether(&mut p, seg);
            // Out of the scene halfway too, so a rope pulled tight over an edge
            // does not end with two far-apart beads on either side of it.
            if pass == PASSES / 2 {
                apart(&mut p, reach, seg);
                push_out(&world, &mut p, None, &free, e, ground, keep, &mut touching);
            }
        }
        apart(&mut p, reach, seg);
        // Keep outside the scene, sliding with some grip.
        push_out(&world, &mut p, Some(&mut prev), &free, e, ground, keep, &mut touching);
        hold_out(&world, &mut p, Some(&mut prev), &skip, &mut floor, e, ground, keep);
        let mut moved = 0.0f32;
        for i in 1..n {
            moved = moved.max(p[i].distance(prev[i]));
        }
        if step >= lower + 50 && (step - lower) % 100 == 0 {
            if let Some(old) = &snap {
                let drift = p.iter().zip(old).map(|(a, b)| a.distance(*b)).fold(0.0f32, f32::max);
                // Moved less than 0.05% of its length in 100 steps (a 3 m chain:
                // 1.5 mm): settled, however it jostles.
                if right_length && drift < length * 5e-4 {
                    break;
                }
            }
            snap = Some(p.clone());
        }
        if moved < length * 3e-6 {
            still += 1;
            if still > 20 && step > lower + 50 && right_length {
                break;
            }
        } else {
            still = 0;
        }
    }
    // Calm down: spacing and pushing out take turns, ending pushed out.
    let free = free_list(&skip);
    for k in 0..CALM {
        // Smooth out bead-sized wiggles (a slack piece squashed while dragged
        // over the floor); the spacing pass keeps the length.
        for i in 1..n {
            p[i] = p[i] * 0.5 + (p[i - 1] + p[i + 1]) * 0.25;
        }
        pull_together(&mut p, pitch, k);
        tether(&mut p, seg);
        apart(&mut p, reach, seg);
        push_out(&world, &mut p, None, &free, e, ground, keep, &mut touching);
        hold_out(&world, &mut p, None, &skip, &mut floor, e, ground, keep);
    }
    // Beads left inside something (pinned between two things, or pulled through),
    // leaving out the ones still in what an end hangs from.
    let free_pts: Vec<Vec3> = free.iter().map(|&i| p[i]).collect();
    let inside_at: Vec<Vec3> = distances(&world, &free_pts, ground).iter().zip(&free_pts).filter(|(&d, _)| d < reach * 0.5).map(|(_, &q)| q).collect();
    let inside = inside_at.len();
    // What each of them is in (the nearest top-level object there, or the
    // ground), with how much of the rope.
    let mut inside_of: Vec<(String, usize)> = Vec::new();
    for &q in &inside_at {
        let mut best = (if ground { q.y } else { f32::INFINITY }, "the ground".to_string());
        let probe = Aabb::from_points([q, q]).expand(keep * 4.0);
        for (k, o) in scene.objects.iter().enumerate() {
            let Some(part) = shapes.parts.get(k).and_then(|x| x.as_ref()) else { continue };
            if crate::bounds::bounds(part).intersect(&probe).is_empty() {
                continue;
            }
            let d = part.dist(q);
            if d < best.0 {
                best = (d, o.name.clone());
            }
        }
        match inside_of.iter_mut().find(|x| x.0 == best.1) {
            Some(x) => x.1 += 1,
            None => inside_of.push((best.1, 1)),
        }
    }
    let low = p.iter().map(|q| q.y).fold(f32::INFINITY, f32::min);
    let sag = a.y.min(b.y) - low;
    // Touching what an end hangs from does not count as resting on it.
    let touching: Vec<bool> = touching.iter().enumerate().map(|(i, &t)| t && !near_end(i)).collect();
    // Where each touching run starts, and what it lies on (the nearest top-level
    // object there, or the ground).
    let starts: Vec<usize> = (1..touching.len()).filter(|&i| touching[i] && !touching[i - 1]).collect();
    let rests = starts.len();
    let mut on: Vec<String> = Vec::new();
    for &i in &starts {
        let q = p[i];
        let mut best = (if ground { q.y } else { f32::INFINITY }, "the ground".to_string());
        let probe = Aabb::from_points([q, q]).expand(keep * 4.0);
        for (k, o) in scene.objects.iter().enumerate() {
            let Some(part) = shapes.parts.get(k).and_then(|x| x.as_ref()) else { continue };
            if crate::bounds::bounds(part).intersect(&probe).is_empty() {
                continue;
            }
            let d = part.dist(q);
            if d < best.0 {
                best = (d, o.name.clone());
            }
        }
        if !on.contains(&best.1) {
            on.push(best.1);
        }
    }
    let mut note = match links {
        None => format!("rope {} long", fmt_len(length)),
        Some((_, count)) => format!("chain of {count} links, {} long", fmt_len(length)),
    };
    // How far it sags below the straight line between its ends.
    let (e0, e1) = (p[0], p[n]);
    let dropped = p
        .iter()
        .map(|&q| {
            let t = ((q - e0).dot(e1 - e0) / (e1 - e0).length_squared().max(1e-12)).clamp(0.0, 1.0);
            e0.lerp(e1, t).y - q.y
        })
        .fold(0.0f32, f32::max);
    if sag > reach {
        note += &format!(", hangs {} below its lower end", fmt_len(sag));
    } else if dropped > reach {
        note += &format!(", sags {} below the line between its ends", fmt_len(dropped));
    } else {
        note += ", pulled nearly straight";
    }
    if rests > 0 {
        note += &format!(", resting at {rests} place{} on {}", if rests == 1 { "" } else { "s" }, on.join(", "));
    }
    if inside > 0 {
        let what: Vec<String> = inside_of.iter().map(|(n, k)| if inside_of.len() == 1 { n.clone() } else { format!("{n} ({})", fmt_len(*k as f32 * seg)) }).collect();
        note += &format!(
            ". WARNING: {} of it ({} of {} points) ended inside {}; move an end so the way between them is free, or make it longer",
            fmt_len(inside as f32 * seg),
            inside,
            free.len(),
            if what.is_empty() { "something".to_string() } else { what.join(", ") }
        );
    }
    let shape = match links {
        None => tube(&p, r.radius),
        Some((link, count)) => chain(&p, r.radius, link, count),
    };
    if std::env::var_os("CODETO3D_TIMES").is_some() {
        eprintln!("    {who} in {:.2} s ({} beads, {steps_run} steps)", t0.elapsed().as_secs_f32(), n + 1);
    }
    // The cells of space it felt, and what the field is in them (see `Felt`).
    let cells = world.cells();
    *felt = Some(Felt { sig: format!("{:016x}", world.cells_sig(&cells)), cells });
    Ok((shape, note, links.map(|l| l.1)))
}

/// The shortest link, in wire radii: its hole must hold two wires of its
/// neighbors with some room.
const MIN_LINK: f32 = 9.0;

/// From one link's start to the next's: each hooks through the next, pressed a
/// little into it (links that only just touch leave slivers when meshed).
fn link_pitch(link: f32, radius: f32) -> f32 {
    link - 3.4 * radius
}

/// A link's outside width: wide enough that the next link's wire passes through
/// its hole with a wire's radius of room each side (the hole is the width less
/// two wires). Less room than the grid step leaves crumbs when meshed.
pub(crate) fn link_width(link: f32, radius: f32) -> f32 {
    (link * 0.6).max(8.0 * radius)
}

/// Keeps every bead within reach of both ends along the rope (it cannot stretch
/// past its length). `seg` is the true spacing, not the shortened one the beads
/// are pulled to (that would hold the rope up).
fn tether(p: &mut [Vec3], seg: f32) {
    let n = p.len() - 1;
    let (a, b) = (p[0], p[n]);
    for i in 1..n {
        for (end, most) in [(a, i as f32 * seg), (b, (n - i) as f32 * seg)] {
            let d = p[i] - end;
            let len = d.length();
            if len > most {
                p[i] = end + d * (most / len);
            }
        }
    }
}

/// Pushes parts of the rope that are not near neighbors along it apart to two
/// reaches, so it lies on itself instead of passing through. Each bead is kept
/// from the line pieces between other beads (beads may be further apart than
/// the rope is thick, and a bead would slip between two of the other strand's).
fn apart(p: &mut [Vec3], reach: f32, seg: f32) {
    let n = p.len() - 1;
    let gap = reach * 2.0;
    // A bead within `gap` of a piece is within gap + seg/2 of its middle: one cell.
    let cell = gap + seg;
    let key = |q: Vec3| (q / cell).floor().as_ivec3();
    let mut grid: std::collections::HashMap<glam::IVec3, Vec<usize>> = std::collections::HashMap::new();
    for j in 0..n {
        grid.entry(key((p[j] + p[j + 1]) * 0.5)).or_default().push(j);
    }
    // Pieces closer along the rope than this may be close in space (a bend).
    let near = ((gap / seg).ceil() as usize).max(1) + 2;
    for i in 1..n {
        let k = key(p[i]);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let Some(list) = grid.get(&(k + glam::IVec3::new(dx, dy, dz))) else { continue };
                    for &j in list {
                        if j + near >= i && j <= i + near {
                            continue;
                        }
                        let (a, b) = (p[j], p[j + 1]);
                        let ab = b - a;
                        let t = ((p[i] - a).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
                        let d = p[i] - a.lerp(b, t);
                        let len = d.length();
                        if len >= gap || len < 1e-12 {
                            continue;
                        }
                        let fix = d * ((gap - len) / len * 0.5);
                        p[i] += fix;
                        if j != 0 {
                            p[j] -= fix * (1.0 - t);
                        }
                        if j + 1 != n {
                            p[j + 1] -= fix * t;
                        }
                    }
                }
            }
        }
    }
}

/// One pass pulling each pair of neighbor beads to `seg` apart; the end beads
/// stay. Alternates direction so neither end is favored.
fn pull_together(p: &mut [Vec3], seg: f32, pass: usize) {
    let n = p.len() - 1;
    let order: Box<dyn Iterator<Item = usize>> = if pass % 2 == 0 { Box::new(0..n) } else { Box::new((0..n).rev()) };
    for i in order {
        let d = p[i + 1] - p[i];
        let len = d.length();
        if len < 1e-12 {
            continue;
        }
        let fix = d * ((len - seg) / len);
        match (i == 0, i + 1 == n) {
            (true, true) => {}
            (true, false) => p[i + 1] -= fix,
            (false, true) => p[i] += fix,
            _ => {
                p[i] += fix * 0.5;
                p[i + 1] -= fix * 0.5;
            }
        }
    }
}

/// Pushes the `free` beads out to `keep` from the scene (and ground). With `prev`,
/// also takes away half their sliding speed (grip).
#[allow(clippy::too_many_arguments)]
fn push_out(world: &spatial::CellTapes, p: &mut [Vec3], mut prev: Option<&mut Vec<Vec3>>, free: &[usize], e: f32, ground: bool, keep: f32, touching: &mut [bool]) {
    // The distance first; the way out (six more measurements) only for beads
    // too close (most of a rope hangs in the air).
    let pts: Vec<Vec3> = free.iter().map(|&i| p[i]).collect();
    let near: Vec<usize> = free.iter().zip(distances(world, &pts, ground)).filter(|&(&i, d)| {
        touching[i] = d < keep * 1.05;
        d < keep
    }).map(|(&i, _)| i).collect();
    let pts: Vec<Vec3> = near.iter().map(|&i| p[i]).collect();
    for (&i, (d, out)) in near.iter().zip(field_and_out(world, &pts, e, ground)) {
        if d < keep && out != Vec3::ZERO {
            p[i] += out * (keep - d);
            if let Some(prev) = prev.as_deref_mut() {
                let v = p[i] - prev[i];
                prev[i] = p[i] - (v - out * v.dot(out)) * 0.5;
            }
        }
    }
}

/// The beads near an end that started inside what the end is in (`skip`, not
/// the ends themselves) may come out of it but not go deeper: each is pushed
/// back to the depth it has reached (`floor`, raised as it comes out).
#[allow(clippy::too_many_arguments)]
fn hold_out(world: &spatial::CellTapes, p: &mut [Vec3], mut prev: Option<&mut Vec<Vec3>>, skip: &[bool], floor: &mut [f32], e: f32, ground: bool, keep: f32) {
    let n = p.len() - 1;
    let held: Vec<usize> = (1..n).filter(|&i| skip[i]).collect();
    if held.is_empty() {
        return;
    }
    let pts: Vec<Vec3> = held.iter().map(|&i| p[i]).collect();
    for (&i, (d, out)) in held.iter().zip(field_and_out(world, &pts, e, ground)) {
        if d >= floor[i] {
            floor[i] = d.min(keep);
        } else if out != Vec3::ZERO {
            p[i] += out * (floor[i] - d);
            if let Some(prev) = prev.as_deref_mut() {
                let v = p[i] - prev[i];
                prev[i] = p[i] - (v - out * v.dot(out)) * 0.5;
            }
        }
    }
}

/// A tube along the beads, with nearly straight runs joined (fewer pieces).
fn tube(p: &[Vec3], radius: f32) -> Value {
    let mut keep = vec![p[0]];
    let mut last = 0;
    for i in 1..p.len() {
        // Keep a bead when skipping it would bend the line by more than a tenth
        // of the radius.
        let off = (last + 1..i).map(|k| segment_distance(p[k], p[last], p[i])).fold(0.0f32, f32::max);
        if off > radius * 0.1 {
            keep.push(p[i - 1]);
            last = i - 1;
        }
    }
    keep.push(*p.last().unwrap());
    let pieces: Vec<Value> = keep.windows(2).map(|w| json!({"op": "capsule", "from": w[0].to_array(), "to": w[1].to_array(), "radius": radius})).collect();
    if pieces.len() == 1 { pieces.into_iter().next().unwrap() } else { json!({"op": "union", "children": pieces}) }
}

fn segment_distance(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-20)).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// Links along the beads, each turned a quarter turn from the one before: an oval
/// ring `link` long (outside) of wire `radius` thick.
/// `count` links, each `link` long outside, along the beads: the first starts at
/// the first bead and the last ends at the last.
fn chain(p: &[Vec3], radius: f32, link: f32, count: usize) -> Value {
    // Distance along the beads.
    let mut along = vec![0.0f32];
    for w in p.windows(2) {
        along.push(along.last().unwrap() + w[0].distance(w[1]));
    }
    let total = *along.last().unwrap();
    let at = |s: f32| -> Vec3 {
        let k = along.partition_point(|&x| x < s).clamp(1, p.len() - 1);
        let t = ((s - along[k - 1]) / (along[k] - along[k - 1]).max(1e-12)).clamp(0.0, 1.0);
        p[k - 1].lerp(p[k], t)
    };
    // The path may be a hair longer or shorter than asked: spread that evenly.
    let pitch = link_pitch(link, radius);
    let scale = total / ((count - 1) as f32 * pitch + link);
    // One link, lying in X-Z with its length along Z: two straight sides and two
    // half rings. `bend` is the end rings' radius (to the wire's middle).
    let width = link_width(link, radius);
    let bend = width * 0.5 - radius;
    let half = (link * 0.5 - radius - bend).max(0.0);
    let one = json!({"op": "union", "children": [
        {"op": "capsule", "from": [bend, 0.0, -half], "to": [bend, 0.0, half], "radius": radius},
        {"op": "capsule", "from": [-bend, 0.0, -half], "to": [-bend, 0.0, half], "radius": radius},
        {"op": "transform", "translate": [0.0, 0.0, half],
            "child": {"op": "torus", "majorRadius": bend, "minorRadius": radius, "arcDegrees": 180.0}},
        {"op": "transform", "translate": [0.0, 0.0, -half], "rotate": [0.0, 180.0, 0.0],
            "child": {"op": "torus", "majorRadius": bend, "minorRadius": radius, "arcDegrees": 180.0}}]});
    let mut side = Vec3::ZERO;
    let links: Vec<Value> = (0..count)
        .map(|i| {
            let s0 = i as f32 * pitch * scale;
            let (c0, c1) = (at(s0), at((s0 + link * scale).min(total)));
            let dir = (c1 - c0).normalize_or(Vec3::NEG_Y);
            // A side that stays steady along the chain; every other link turns a
            // quarter around the chain.
            if side == Vec3::ZERO || side.cross(dir).length() < 1e-3 {
                side = dir.any_orthonormal_vector();
            }
            side = (side - dir * side.dot(dir)).normalize();
            let axis = if i % 2 == 0 { side } else { dir.cross(side) };
            // Local X, Y (the ring's axis), Z (its length) onto the world.
            let rot = glam::Quat::from_mat3(&glam::Mat3::from_cols(axis.cross(dir), axis, dir));
            json!({"op": "transform", "translate": ((c0 + c1) * 0.5).to_array(), "rotate": degrees(rot), "child": one})
        })
        .collect();
    json!({"op": "union", "children": links})
}

/// A strap's own numbers, checked; its plane's normal.
pub(crate) fn strap_numbers(s: &Strap, who: &str) -> Result<Vec3> {
    if !(s.width > 0.0 && s.thickness > 0.0 && s.gap >= 0.0) {
        return Err(Error(format!("{who}: width and thickness must be more than 0, gap 0 or more")));
    }
    let normal = Vec3::from(s.normal).normalize_or_zero();
    if normal == Vec3::ZERO {
        return Err(Error(format!("{who}: normal must not be [0, 0, 0]")));
    }
    Ok(normal)
}

/// Where a strap is kept: keyed by itself and the body it wraps (found as
/// `World::find` finds it; none for a part, or a name that is not one object).
fn strap_key(scene: &Scene, mats: &Materials, shapes: &mut Shapes, s: &Strap, who: &str) -> Result<Option<std::path::PathBuf>> {
    if s.around.contains('#') {
        return Ok(None);
    }
    let voxel = shapes.voxel(scene, mats)?;
    let objs = &scene.objects;
    let mut entries = Vec::new();
    flatten(objs, "", &mut Vec::new(), &mut entries);
    // The bodies `World::new` makes: objects with a shape, not in a pattern.
    let bodies: Vec<_> = entries
        .iter()
        .filter(|e| get(objs, &e.chain).shape.is_some() && !(1..=e.chain.len()).any(|k| get(objs, &e.chain[..k]).scatter.is_some()))
        .collect();
    let e = match bodies.iter().find(|e| e.path == s.around) {
        Some(e) => *e,
        None => match bodies.iter().filter(|e| e.path.rsplit('/').next() == Some(s.around.as_str())).collect::<Vec<_>>().as_slice() {
            [e] => **e,
            _ => return Ok(None),
        },
    };
    let v = (1..=e.chain.len()).rev().find_map(|k| get(objs, &e.chain[..k]).voxel_size).unwrap_or(voxel);
    let body = kept_steps::body_sig(objs, &e.chain, &e.path, v, &kept_steps::shared(scene));
    let me = serde_json::to_vec(s).unwrap_or_default();
    Ok(kept_steps::at(b"strap", kept_steps::sig(&[&me, who.as_bytes(), &body.to_le_bytes(), &voxel.to_le_bytes()])))
}

/// A strap band's middle surface in the world: points and triangles.
type Band = (Vec<[f32; 3]>, Vec<[u32; 3]>);

fn strap(scene: &Scene, mats: &Materials, shapes: &mut Shapes, s: &Strap, who: &str) -> Result<(Value, String, Band)> {
    let normal = strap_numbers(s, who)?;
    let world = World::new(scene, mats, s.around.contains('#'))?;
    let i = world.find(&s.around).map_err(|e| Error(format!("{who}: around: {e}")))?;
    let body = &world.bodies[i];
    let at = Vec3::from(s.at);
    // The plane's own axes.
    let u = normal.any_orthonormal_vector();
    let v = normal.cross(u);
    let reach = body.bounds.size().length().max(1e-6);
    // Along each direction in the plane: how far out the object's cut reaches.
    // March inward from outside until inside the object, then home in on the edge.
    let tol = crate::check::default_tol(shapes.voxel(scene, mats)?);
    // The band is made of rings side by side across its width, each wrapped
    // around its own slice of the object (cut at both its sides and its middle),
    // so the band follows an object that widens or narrows under it instead of
    // being as wide everywhere as the widest cut.
    let rings = ((s.width / STRAP_RING).ceil() as usize).clamp(1, 8);
    let cut = |o: f32| -> Vec<Vec2> {
        let plane = at + normal * (o * s.width);
        (0..STRAP_DIRECTIONS)
            .filter_map(|k| {
                let ang = k as f32 / STRAP_DIRECTIONS as f32 * std::f32::consts::TAU;
                cut_extent(body, plane, u, v, Vec2::new(ang.cos(), ang.sin()), reach, tol)
            })
            .collect()
    };
    let cuts: Vec<Vec<Vec2>> = (0..=2 * rings).map(|k| cut(k as f32 / (2 * rings) as f32 - 0.5)).collect();
    // A drawing lies in X-Y and is pushed along Z: turn X-Y onto the plane.
    let rot = glam::Quat::from_mat3(&glam::Mat3::from_cols(u, v, normal));
    let ring = |p: &[Vec2], rev: bool| -> Vec<[f32; 2]> {
        let mut r: Vec<[f32; 2]> = p.iter().map(|q| [q.x, q.y]).collect();
        if rev {
            r.reverse();
        }
        r
    };
    let mut parts = Vec::new();
    let mut around = 0f32;
    for r in 0..rings {
        let outline: Vec<Vec2> = cuts[2 * r..=2 * r + 2].concat();
        if outline.len() < 3 {
            return Err(Error(format!("{who}: the plane through [{:.3}, {:.3}, {:.3}] does not cut {}", at.x, at.y, at.z, s.around)));
        }
        let hull = hull2(&outline);
        if hull.len() < 3 {
            return Err(Error(format!("{who}: the cut through {} is too thin to wrap", s.around)));
        }
        // Inner edge: the wrap moved out by the gap; outer: by the thickness more.
        let (inner, outer) = (offset_convex(&hull, s.gap), offset_convex(&hull, s.gap + s.thickness));
        around = around.max(outer.iter().zip(outer.iter().cycle().skip(1)).map(|(a, b)| a.distance(*b)).sum());
        // Each ring reaches a little into its neighbors: rings that only met
        // face to face would be pieces touching along a line (said in inspect,
        // which the maker of the strap cannot change).
        let over = if rings > 1 { 0.15 / rings as f32 } else { 0.0 };
        let lo = (r as f32 / rings as f32 - over).max(0.0) - 0.5;
        let hi = ((r + 1) as f32 / rings as f32 + over).min(1.0) - 0.5;
        let mid = at + normal * ((lo + hi) * 0.5 * s.width);
        parts.push(json!({"op": "transform", "translate": mid.to_array(), "rotate": degrees(rot),
            "child": {"op": "drawing", "fills": [[ring(&outer, false), ring(&inner, true)]], "depth": (hi - lo) * s.width}}));
    }
    let band = band_surface(&cuts, s, at, normal, u, v);
    let shape = if parts.len() == 1 { parts.pop().unwrap() } else { json!({"op": "union", "children": parts}) };
    let mut note = format!("strap around {}, {} long", s.around, fmt_len(around));
    // The whole band's cut, for the checks on whether it is the loop meant.
    let hull = hull2(&cuts.concat());
    if hull.len() >= 3 {
        if let Some(w) = strap_too_wide(scene, mats, s, body, &hull, at, u, v)? {
            note += &format!("; WARNING: {w}");
        }
    }
    Ok((shape, note, band))
}

/// The middle surface of a strap's band (half its thickness out from the wrap
/// moved out by the gap), across its width and around it: each cut across the
/// width wrapped with its neighbors (as the rings are), and the stations and
/// the spots around only as many as keep it within a small part of its
/// thickness of the full one. Swept like this a band is a few hundred
/// triangles; on the grid it was thousands, and most of its time simplifying
/// (a girth around a dragon's chest: 18 thousand triangles, 29 s).
fn band_surface(cuts: &[Vec<Vec2>], s: &Strap, at: Vec3, normal: Vec3, u: Vec3, v: Vec3) -> Band {
    /// Spots measured around each station, before the needless ones are dropped.
    const AROUND: usize = 256;
    let n = cuts.len();
    let tol = (s.thickness * 0.12).clamp(2e-4, 4e-3);
    let mid_out = s.gap + s.thickness * 0.5;
    // Each station's outline.
    let mut rings = Vec::with_capacity(n);
    for k in 0..n {
        let near: Vec<Vec2> = cuts[k.saturating_sub(1)..=(k + 1).min(n - 1)].concat();
        let hull = hull2(&near);
        if hull.len() < 3 {
            return (Vec::new(), Vec::new());
        }
        rings.push(offset_convex(&hull, mid_out));
    }
    // Spots at even angles round one middle shared by all (the middle
    // station's), so a spot lies straight across the band from its
    // neighbors' (each round its own middle, they slid along the band and
    // no station could be left out); round its own when that is outside one.
    let middle = |r: &[Vec2]| r.iter().copied().sum::<Vec2>() / r.len() as f32;
    let inside = |r: &[Vec2], c: Vec2| (0..r.len()).all(|i| (r[(i + 1) % r.len()] - r[i]).perp_dot(c - r[i]) > 0.0);
    let shared = middle(&rings[n / 2]);
    let shared = rings.iter().all(|r| inside(r, shared)).then_some(shared);
    let mut stations: Vec<Vec<Vec2>> = Vec::with_capacity(n);
    for ring in &rings {
        let c = shared.unwrap_or_else(|| middle(ring));
        let spots = (0..AROUND)
            .map(|a| {
                let ang = a as f32 / AROUND as f32 * std::f32::consts::TAU;
                let d = Vec2::new(ang.cos(), ang.sin());
                // Where the ray from the middle leaves the (convex) outline.
                let mut far = 0.0f32;
                for i in 0..ring.len() {
                    let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
                    let e = q - p;
                    let den = d.perp_dot(e);
                    if den.abs() < 1e-12 {
                        continue;
                    }
                    let w = p - c;
                    let t = w.perp_dot(e) / den;
                    let sp = w.perp_dot(d) / den;
                    if (-1e-5..=1.0 + 1e-5).contains(&sp) && t > far {
                        far = t;
                    }
                }
                c + d * far
            })
            .collect();
        stations.push(spots);
    }
    let world = |k: usize, q: Vec2| -> Vec3 { at + normal * ((k as f32 / (n - 1).max(1) as f32 - 0.5) * s.width) + u * q.x + v * q.y };
    // Stations across the width kept: the ends, and any one that a straight
    // line between the kept ones beside it misses by more than `tol`.
    let mut keep_k = vec![0usize];
    let mut k = 0;
    while k + 1 < n {
        let mut next = k + 1;
        for j in (k + 2..n).rev() {
            let ok = (k + 1..j).all(|m| {
                let t = (m - k) as f32 / (j - k) as f32;
                (0..AROUND).all(|a| stations[m][a].distance(stations[k][a].lerp(stations[j][a], t)) <= tol)
            });
            if ok {
                next = j;
                break;
            }
        }
        keep_k.push(next);
        k = next;
    }
    // Spots around kept: likewise along the loop, at every kept station.
    let mut keep_a = vec![0usize];
    let mut a = 0;
    while a < AROUND {
        let mut next = a + 1;
        let mut j = a + 2;
        while j <= AROUND && j - a <= AROUND / 6 {
            let ok = (a + 1..j).all(|m| {
                let t = (m - a) as f32 / (j - a) as f32;
                keep_k.iter().all(|&k| {
                    let st = &stations[k];
                    st[m % AROUND].distance(st[a % AROUND].lerp(st[j % AROUND], t)) <= tol
                })
            });
            if !ok {
                break;
            }
            next = j;
            j += 1;
        }
        if next >= AROUND {
            break;
        }
        keep_a.push(next);
        a = next;
    }
    let ring_n = keep_a.len();
    let mut points = Vec::with_capacity(keep_k.len() * ring_n);
    for &k in &keep_k {
        for &a in &keep_a {
            points.push(world(k, stations[k][a]).to_array());
        }
    }
    let mut tris = Vec::new();
    for r in 0..keep_k.len() - 1 {
        for i in 0..ring_n {
            let j = (i + 1) % ring_n;
            let (p, q) = ((r * ring_n + i) as u32, (r * ring_n + j) as u32);
            let (p2, q2) = (p + ring_n as u32, q + ring_n as u32);
            tris.push([p, q, q2]);
            tris.push([p, q2, p2]);
        }
    }
    (points, tris)
}

/// Why a strap's loop is likely not the one meant: its plane, through a whole
/// object, cuts across several of its named parts (a throat strap tilted so its
/// plane runs down the neck into the shoulder), so the band wraps them all; or
/// its cut is far longer one way than the other.
#[allow(clippy::too_many_arguments)]
fn strap_too_wide(scene: &Scene, mats: &Materials, s: &Strap, body: &Body, hull: &[Vec2], at: Vec3, u: Vec3, v: Vec3) -> Result<Option<String>> {
    // The cut, as points on a grid over the plane inside the object.
    let (lo, hi) = hull.iter().fold((Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)), |(a, b), &p| (a.min(p), b.max(p)));
    let n = 40;
    let flat: Vec<Vec2> = (0..n * n).map(|k| lo + (hi - lo) * Vec2::new((k % n) as f32 + 0.5, (k / n) as f32 + 0.5) / n as f32).collect();
    let grid: Vec<Vec3> = flat.iter().map(|q| at + u * q.x + v * q.y).collect();
    let f = spatial::field_at(body, Vec3::ZERO, &grid);
    let cut: Vec<Vec3> = grid.iter().zip(&f).filter(|(_, d)| **d <= 0.0).map(|(p, _)| *p).collect();
    let cut2: Vec<Vec2> = flat.iter().zip(&f).filter(|(_, d)| **d <= 0.0).map(|(p, _)| *p).collect();
    // The length of a band around some of the cut's spots.
    let around = |pts: &[Vec2]| -> f32 {
        let h = hull2(pts);
        if h.len() < 3 {
            return 0.0;
        }
        h.iter().zip(h.iter().cycle().skip(1)).map(|(a, b)| a.distance(*b)).sum()
    };
    if cut.len() < 8 {
        return Ok(None);
    }
    // How long and how wide the cut is (its spread along its main line).
    let mid = cut.iter().copied().sum::<Vec3>() / cut.len() as f32;
    let (mut long, mut wide) = (0.0f32, 0.0f32);
    let mut best = 0.0f32;
    for k in 0..36 {
        let a = k as f32 / 36.0 * std::f32::consts::PI;
        let d = u * a.cos() + v * a.sin();
        let (mn, mx) = cut.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(mn, mx), p| {
            let t = (*p - mid).dot(d);
            (mn.min(t), mx.max(t))
        });
        if mx - mn > best {
            best = mx - mn;
            long = mx - mn;
            let side = u * (-a.sin()) + v * a.cos();
            let (mn, mx) = cut.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(mn, mx), p| {
                let t = (*p - mid).dot(side);
                (mn.min(t), mx.max(t))
            });
            wide = mx - mn;
        }
    }
    let size = format!("{} long and {} wide", fmt_len(long), fmt_len(wide));
    let _ = (long, wide);
    // A band goes the short way around what it holds: a plane through `at`
    // facing another way that makes a far shorter loop means the normal is off
    // (given in the world when the part is turned, say).
    // The planes turn about the middle of the cut, inside the object (about
    // `at`, a plane nearly along the surface would cut only a small cap).
    let pivot = mid;
    // Looked at over a square a little bigger than the cut (other planes' cuts
    // are clipped to it, which only shortens them to at most its rim).
    let reach = cut.iter().map(|p| p.distance(pivot)).fold(0.0f32, f32::max).max(1e-4) * 1.1;
    let m = 48;
    let loop_len = |nrm: Vec3| -> f32 {
        let (a, b) = (nrm.any_orthonormal_vector(), nrm.cross(nrm.any_orthonormal_vector()));
        let flat: Vec<Vec2> = (0..m * m).map(|k| (Vec2::new((k % m) as f32 + 0.5, (k / m) as f32 + 0.5) / m as f32 * 2.0 - 1.0) * reach).collect();
        let pts: Vec<Vec3> = flat.iter().map(|q| pivot + a * q.x + b * q.y).collect();
        let f = spatial::field_at(body, Vec3::ZERO, &pts);
        let inside: Vec<Vec2> = flat.iter().zip(&f).filter(|(_, d)| **d <= 0.0).map(|(p, _)| *p).collect();
        if inside.len() < 3 { f32::INFINITY } else { around(&inside) }
    };
    let normal = u.cross(v);
    let mine = loop_len(normal);
    let mut best = (mine, normal);
    let tries = 60;
    for k in 0..tries {
        // Directions spread over half a sphere (a plane and its flip are one).
        let y = 1.0 - (k as f32 + 0.5) / tries as f32;
        let r = (1.0 - y * y).max(0.0).sqrt();
        let a = k as f32 * 2.399_963;
        let d = Vec3::new(r * a.cos(), y, r * a.sin());
        let l = loop_len(d);
        if l < best.0 {
            best = (l, d);
        }
    }
    let pivot_inside = spatial::field_at(body, Vec3::ZERO, &[pivot])[0] <= 0.0;
    if pivot_inside && mine.is_finite() && best.0 * 1.5 < mine {
        let d = best.1 * if best.1.dot(normal) < 0.0 { -1.0 } else { 1.0 };
        return Ok(Some(format!(
            "the cut it wraps is {size}, a band far longer than the short way around {} at `at`: with normal [{:.2}, {:.2}, {:.2}] the loop would be about {:.0}% as long. The normal is the way the band's plane faces, in the world (for a strap on a turned head, turn the normal with it)",
            s.around,
            d.x,
            d.y,
            d.z,
            best.0 / mine * 100.0
        )));
    }
    if s.around.contains('#') {
        return Ok(None);
    }
    // Which named part of the object each spot of the cut is in.
    let parts: Vec<(String, Sdf)> = crate::check::World::shapes(scene, mats, true)?
        .into_iter()
        .filter(|(_, obj, part, _, _)| *obj == body.object && part.is_some())
        .map(|(_, _, part, sdf, _)| (part.unwrap_or_default(), sdf))
        .collect();
    if parts.len() >= 2 {
        let tapes: Vec<crate::tape::Tape> = parts.iter().map(|(_, s)| crate::tape::Tape::compile(s)).collect();
        let field = |p: &[Vec3]| -> Vec<Vec<f32>> {
            tapes
                .iter()
                .map(|t| {
                    let mut d = vec![0.0; p.len()];
                    crate::tape::Evaluator::new(t).eval_many(p, &mut d);
                    d
                })
                .collect()
        };
        let deepest = |fs: &Vec<Vec<f32>>, i: usize| (0..parts.len()).min_by(|&a, &b| fs[a][i].total_cmp(&fs[b][i])).unwrap();
        let fs = field(&cut);
        let mut count = vec![0usize; parts.len()];
        for i in 0..cut.len() {
            count[deepest(&fs, i)] += 1;
        }
        let share = |k: usize| count[k] as f32 / cut.len() as f32;
        let mut list: Vec<usize> = (0..parts.len()).filter(|&k| share(k) >= 0.1).collect();
        list.sort_by(|&a, &b| count[b].cmp(&count[a]));
        if list.len() >= 2 {
            // The band around the biggest part alone, against the one around all.
            let main = list[0];
            let mine: Vec<Vec2> = (0..cut.len()).filter(|&i| deepest(&fs, i) == main).map(|i| cut2[i]).collect();
            let (all, one) = (around(&cut2), around(&mine));
            if one > 0.0 && all > one * 1.25 {
                let names: Vec<String> = list.iter().map(|&k| format!("{} {:.0}%", parts[k].0, share(k) * 100.0)).collect();
                return Ok(Some(format!(
                    "its plane cuts across several parts of {} ({}), so the band wraps them all: a loop {size}, {:.1} times as long as around {} alone. To wrap only one part, use around: \"{}#{}\"",
                    s.around,
                    names.join(", "),
                    all / one,
                    parts[main].0,
                    body.object,
                    parts[main].0
                )));
            }
        }
    }
    Ok(None)
}

/// The cut's farthest point along `d` (in plane coordinates around `at`), found by
/// sliding a line across the plane from outside: the first line position that
/// touches the object, then the touching point on it.
fn cut_extent(body: &Body, at: Vec3, u: Vec3, v: Vec3, d: Vec2, reach: f32, tol: f32) -> Option<Vec2> {
    let side = Vec2::new(-d.y, d.x);
    let n = 96;
    // Points across the line at distance h.
    let line = |h: f32| -> Vec<Vec3> {
        (0..=n)
            .map(|k| {
                let s = (k as f32 / n as f32 * 2.0 - 1.0) * reach;
                let q = d * h + side * s;
                at + u * q.x + v * q.y
            })
            .collect()
    };
    let inside = |h: f32| -> Option<usize> {
        let f = spatial::field_at(body, Vec3::ZERO, &line(h));
        (0..f.len()).min_by(|&a, &b| f[a].total_cmp(&f[b])).filter(|&k| f[k] <= 0.0)
    };
    // Step in from outside until the line enters the object. Each step is the
    // nearest distance from the line to the object (no point of the line can pass
    // the surface in a step that size), at least the tolerance.
    let mut h = reach;
    let mut last = h;
    let hit = loop {
        if h < -reach {
            return None;
        }
        let f = spatial::field_at(body, Vec3::ZERO, &line(h));
        let near = f.iter().copied().fold(f32::INFINITY, f32::min);
        if near <= 0.0 {
            break h;
        }
        last = h;
        h -= (near * 0.9).max(tol);
    };
    // Home in between the last outside and the first inside position.
    let (mut lo, mut hi) = (hit, last.max(hit));
    while hi - lo > tol {
        let mid = (lo + hi) * 0.5;
        if inside(mid).is_some() { lo = mid } else { hi = mid }
    }
    let k = inside(lo)?;
    let s = (k as f32 / n as f32 * 2.0 - 1.0) * reach;
    Some(d * hi + side * s)
}

/// 2D convex hull, counterclockwise (monotone chain).
fn hull2(pts: &[Vec2]) -> Vec<Vec2> {
    let mut p: Vec<Vec2> = pts.to_vec();
    p.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    p.dedup_by(|a, b| a.distance(*b) < 1e-7);
    if p.len() < 3 {
        return p;
    }
    let cross = |o: Vec2, a: Vec2, b: Vec2| (a - o).perp_dot(b - o);
    let mut lower: Vec<Vec2> = Vec::new();
    for &q in &p {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], q) <= 0.0 {
            lower.pop();
        }
        lower.push(q);
    }
    let mut upper: Vec<Vec2> = Vec::new();
    for &q in p.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], q) <= 0.0 {
            upper.pop();
        }
        upper.push(q);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// A convex outline (counterclockwise) moved out by `by`, corners rounded.
fn offset_convex(hull: &[Vec2], by: f32) -> Vec<Vec2> {
    if by <= 0.0 {
        return hull.to_vec();
    }
    let n = hull.len();
    let mut out = Vec::new();
    for i in 0..n {
        let (prev, cur, next) = (hull[(i + n - 1) % n], hull[i], hull[(i + 1) % n]);
        // Outward normals of the two sides meeting here (counterclockwise: right side).
        let n0 = { let e = (cur - prev).normalize_or_zero(); Vec2::new(e.y, -e.x) };
        let n1 = { let e = (next - cur).normalize_or_zero(); Vec2::new(e.y, -e.x) };
        let (a0, mut a1) = (n0.y.atan2(n0.x), n1.y.atan2(n1.x));
        while a1 < a0 {
            a1 += std::f32::consts::TAU;
        }
        let steps = (((a1 - a0) / 0.2).ceil() as usize).max(1);
        for k in 0..=steps {
            let a = a0 + (a1 - a0) * k as f32 / steps as f32;
            out.push(cur + Vec2::new(a.cos(), a.sin()) * by);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hull_and_offset() {
        let sq = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0), Vec2::new(0.5, 0.5)];
        let h = hull2(&sq);
        assert_eq!(h.len(), 4);
        let o = offset_convex(&h, 0.1);
        for q in &o {
            // Every offset point is 0.1 outside the square.
            let dx = (q.x - 0.5).abs() - 0.5;
            let dy = (q.y - 0.5).abs() - 0.5;
            let d = Vec2::new(dx.max(0.0), dy.max(0.0)).length() + dx.max(dy).min(0.0);
            assert!((d - 0.1).abs() < 1e-4, "{q} {d}");
        }
    }
}
