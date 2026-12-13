//! A scene seen in its pose (`settings.pose`, or `check --pose`).
//!
//! Placing, ropes, straps, cloth and check work on shapes, not meshes, so a
//! skinned object is posed as a shape. A bone's bound parts go with it; the
//! rest of the shape is split into the pieces of its unions, each given to the
//! nearest bone (bones bound to the same part share it out the same way).
//! Each bone's pieces are cut in slices along the bone, each slice moved
//! stiffly by the blend of bones the skin weights on its surface name (see
//! `as_skinned`), and the bones' parts are joined again as smoothly as at
//! rest: close to the posed mesh (a 1 m arm bent 70 degrees: 1.6 cm off on
//! average near the joint, where one stiff piece per bone was 3.3 cm off).
//!
//! Attached objects get their bone's move (with `aim`, its turn too) in their
//! transform, so everything that reads transforms sees them where the pose put
//! them. `unpose` takes all of it back out (keeping what placing changed), so
//! the scene that is built and kept is the rest scene.

use std::collections::BTreeMap;
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};

use crate::ir::{Object, Scene, Transform};
use crate::material::Materials;
use crate::rig::{self, RigBone};
use crate::sdf::{self, Sdf};
use crate::{euler_quat, object_path, transform_matrix, Result};

/// How one object's shape is moved by a skeleton in a pose.
#[derive(Debug)]
pub struct ShapePose {
    /// The object's space -> the skeleton's (identity for the skinned object
    /// itself; a followSkin child's own transform).
    pub to_rig: Mat4,
    pub bones: Vec<RigBone>,
    /// Per bone, its move in the pose (skeleton space).
    pub mats: Vec<Mat4>,
    /// Whether the shape's named parts are the ones the bones are bound to (the
    /// skinned object itself, not a follower).
    pub own_parts: bool,
}

/// Errors unless some skeleton in the scene has the pose `name`.
pub fn check_pose_name(scene: &Scene, name: &str) -> Result<()> {
    crate::check_pose(scene, name)
}

/// The pose a command shows: `asked` (a pose name, or "rest" for none when no
/// skeleton has a pose of that name), else the scene's own.
pub fn shown_pose(scene: &Scene, asked: Option<&str>) -> Option<String> {
    match asked {
        Some("rest") if check_pose_name(scene, "rest").is_err() => None,
        Some(p) => Some(p.to_string()),
        None => scene.settings.pose.clone(),
    }
}

/// Puts the scene in pose `name` (see the module notes). Objects whose skeleton
/// has no such pose stay as they are. Returns whether anything moved.
pub fn pose_scene(scene: &mut Scene, mats: &Materials, name: &str) -> Result<bool> {
    let defs = scene.defs.clone();
    let mut ctx = sdf::Ctx::new(&defs, mats);
    let mut any = false;
    for o in scene.objects.iter_mut() {
        pose_object(o, "", None, name, &mut ctx, &mut any)?;
    }
    Ok(any)
}

/// A skeleton in a pose: its bones and their moves.
type Posed = Arc<(Vec<RigBone>, Vec<Mat4>)>;

/// The bones of `o`'s skeleton and their moves in pose `name`, if it has that pose.
pub(crate) fn skeleton_in_pose(o: &Object, path: &str, name: &str, ctx: &mut sdf::Ctx) -> Result<Option<Posed>> {
    let Some(sk) = &o.skeleton else { return Ok(None) };
    if !sk.poses.contains_key(name) {
        return Ok(None);
    }
    // The shape at rest (the object is not posed yet), for its part names.
    let shape = match &o.shape {
        Some(_) => sdf::compile_object_shape(o, ctx, path)?,
        None => Sdf::Empty,
    };
    let names: Vec<String> = crate::bounds::named_parts(&shape).into_iter().map(|(n, _)| n).collect();
    // The blend moves nothing, but says how far a joint's skin turns part of
    // the way (see `at_joint`): the object's cells', as the skin's is.
    let voxel = o.voxel_size.unwrap_or_else(|| crate::bounds::bounds(&shape).size().max_element() / 200.0).max(1e-6);
    let bones = rig::validate(sk, &names, voxel * rig::DEFAULT_BLEND_VOXELS, path)?;
    let (poses, _) = crate::ik::resolve(&bones, &sk.poses, path)?;
    let mats = rig::pose_matrices(&bones, poses.get(name));
    Ok(Some(Arc::new((bones, mats))))
}

fn pose_object(o: &mut Object, parent: &str, parent_rig: Option<&Posed>, name: &str, ctx: &mut sdf::Ctx, any: &mut bool) -> Result<()> {
    let path = object_path(parent, &o.name);
    if let Some(r) = parent_rig {
        let (bones, mats) = (&r.0, &r.1);
        let index = |b: &str| bones.iter().position(|x| x.name == b);
        if let Some(b) = o.attach.as_deref().and_then(index) {
            let aim = o.aim.as_ref().and_then(|a| Some((Vec3::from(a.pivot), index(&a.bone)?, Vec3::from(a.at))));
            let m = rig::attach_matrix(mats, b, aim);
            let before = o.transform.clone();
            o.transform = compose(m, &before);
            o.posed_from = Some((m, before));
            *any = true;
        } else if o.follow_skin {
            o.posing = Some(Arc::new(ShapePose { to_rig: transform_matrix(&o.transform), bones: bones.clone(), mats: mats.clone(), own_parts: false }));
            *any = true;
        }
    }
    let mine = skeleton_in_pose(o, &path, name, ctx)?;
    if let Some(r) = &mine {
        o.posing = Some(Arc::new(ShapePose { to_rig: Mat4::IDENTITY, bones: r.0.clone(), mats: r.1.clone(), own_parts: true }));
        *any = true;
    }
    for c in o.children.iter_mut() {
        pose_object(c, &path, mine.as_ref(), name, ctx, any)?;
    }
    Ok(())
}

/// Takes the pose back out of the scene: shapes at rest, and attached objects'
/// transforms without their bones' moves (a move placing gave them is kept).
pub fn unpose_scene(scene: &mut Scene) {
    fn walk(o: &mut Object) {
        o.posing = None;
        if let Some((m, before)) = o.posed_from.take() {
            let posed = compose(m, &before);
            o.transform = if same(&posed, &o.transform) { before } else { compose(m.inverse(), &o.transform) };
        }
        o.children.iter_mut().for_each(walk);
    }
    scene.objects.iter_mut().for_each(walk);
}

fn same(a: &Transform, b: &Transform) -> bool {
    a.translate == b.translate && a.rotate == b.rotate && a.scale == b.scale
}

/// The transform `t` moved by the rigid move `m` (in the parent's space).
pub(crate) fn compose(m: Mat4, t: &Transform) -> Transform {
    let (_, q, _) = m.to_scale_rotation_translation();
    let at = m.transform_point3(Vec3::from(t.translate));
    let rot = (q * euler_quat(t.rotate)).normalize();
    Transform { translate: at.to_array(), rotate: degrees(rot), scale: t.scale }
}

/// A turn as degrees around X, then Y, then Z (what a transform's `rotate` reads).
pub(crate) fn degrees(q: Quat) -> [f32; 3] {
    let (z, y, x) = q.to_euler(glam::EulerRot::ZYX);
    [x.to_degrees(), y.to_degrees(), z.to_degrees()]
}

/// A rigid move as a shape transform.
fn moved(m: Mat4, child: Sdf) -> Sdf {
    let (_, rot, t) = m.to_scale_rotation_translation();
    Sdf::Transform { t, rot, inv_rot: rot.inverse(), s: Vec3::ONE, s_min: 1.0, child: Box::new(child) }
}

/// `shape` (in the object's own space) moved by the pose: see the module notes.
pub fn pose_sdf(shape: Sdf, p: &ShapePose) -> Sdf {
    let Some((by_bone, loose, join)) = pieces(shape.clone(), p) else { return shape };
    let back = p.to_rig.inverse();
    let move_all = |groups: Vec<Vec<Sdf>>| -> Vec<Sdf> {
        groups
            .into_iter()
            .enumerate()
            .filter(|(_, v)| !v.is_empty())
            .map(|(j, v)| {
                let u = if v.len() == 1 { v.into_iter().next().unwrap() } else { Sdf::Union { children: v, k: 0.0 } };
                if p.own_parts {
                    as_skinned(u, &shape, p, j)
                } else {
                    moved(back * p.mats[j] * p.to_rig, u)
                }
            })
            .collect()
    };
    let bound = move_all(by_bone);
    let mut children = move_all(loose);
    // The bones' parts joined as smoothly as at rest: moved apart, each without
    // its fillets, a dragon's neck lost the round join to its chest where its
    // saddle sits.
    match bound.len() {
        0 => {}
        1 => children.extend(bound),
        _ if join > 0.0 => children.push(Sdf::Union { children: bound, k: join }),
        _ => children.extend(bound),
    }
    Sdf::Union { children, k: 0.0 }
}

/// Slices across a bone's piece, along the bone.
const SLICES: usize = 8;
/// Ways out from the bone, and steps along each, to find a slice's surface.
const SPOKES: usize = 8;
const SPOKE_STEPS: usize = 32;

/// Bone `j`'s piece (the skinned object's own space) moved near enough as
/// its skin is: in slices across the bone, each moved by the blend of the
/// bones its surface's skin weights name (the weights the mesh gets, before
/// smoothing). Moved stiffly with one bone, a dragon's raised neck rose 5 cm
/// at its saddle, where the posed mesh rose 11 cm (the next neck bone, whose
/// part reaches back, pulls the skin there too): `check` said 1.5 cm into the
/// saddle, the mesh was through it.
fn as_skinned(piece: Sdf, shape: &Sdf, p: &ShapePose, j: usize) -> Sdf {
    let b = &p.bones[j];
    let len = b.tail.distance(b.head);
    let rigid = || moved(p.mats[j], piece.clone());
    let bx = crate::bounds::bounds(&piece);
    if len < 1e-6 || bx.is_empty() || !bx.min.is_finite() || !bx.max.is_finite() {
        return rigid();
    }
    let dir = (b.tail - b.head) / len;
    let (t0, t1) = bx.corners().iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), c| {
        let t = (*c - b.head).dot(dir);
        (lo.min(t), hi.max(t))
    });
    let reach = bx.size().length();
    let (u, v) = (dir.any_orthonormal_vector(), dir.cross(dir.any_orthonormal_vector()));
    // Spots on the piece's surface round the middle of each slice.
    let mut pts = Vec::new();
    let mut of_slice = Vec::new();
    for k in 0..SLICES {
        let c = b.head + dir * (t0 + (t1 - t0) * (k as f32 + 0.5) / SLICES as f32);
        for a in 0..SPOKES {
            let ang = a as f32 / SPOKES as f32 * std::f32::consts::TAU;
            let w = u * ang.cos() + v * ang.sin();
            let last_in = (0..=SPOKE_STEPS).rev().find(|&i| piece.dist(c + w * (reach * i as f32 / SPOKE_STEPS as f32)) <= 0.0);
            if let Some(i) = last_in {
                pts.push(c + w * (reach * i as f32 / SPOKE_STEPS as f32));
                of_slice.push(k);
            }
        }
    }
    if pts.is_empty() {
        return rigid();
    }
    let (mut w, _) = rig::raw_weights(&p.bones, shape, &pts);
    w.normalize();
    let mut sums = vec![vec![0f32; p.bones.len()]; SLICES];
    for (i, &k) in of_slice.iter().enumerate() {
        for &(bone, x) in w.row(i) {
            sums[k][bone as usize] += x;
        }
    }
    // Each slice's move: its weights' blend of the bones' turns (about the
    // slice's middle) and of where they take that middle.
    let moves: Vec<Mat4> = (0..SLICES)
        .map(|k| {
            let total: f32 = sums[k].iter().sum();
            if total <= 0.0 {
                return p.mats[j];
            }
            let c = b.head + dir * (t0 + (t1 - t0) * (k as f32 + 0.5) / SLICES as f32);
            let (_, q0, _) = p.mats[j].to_scale_rotation_translation();
            let (mut q, mut at) = (glam::Vec4::ZERO, Vec3::ZERO);
            for (i, &x) in sums[k].iter().enumerate() {
                if x <= 0.0 {
                    continue;
                }
                let x = x / total;
                let (_, qi, _) = p.mats[i].to_scale_rotation_translation();
                let qi = if qi.dot(q0) < 0.0 { -qi } else { qi };
                q += glam::Vec4::from(qi) * x;
                at += p.mats[i].transform_point3(c) * x;
            }
            let r = Quat::from_vec4(q).normalize();
            Mat4::from_translation(at) * Mat4::from_quat(r) * Mat4::from_translation(-c)
        })
        .collect();
    // Slices that move alike are one.
    let mut runs: Vec<(usize, usize)> = vec![(0, 1)];
    for k in 1..SLICES {
        let last = runs.last_mut().unwrap();
        if moves[k].abs_diff_eq(moves[last.0], 1e-3) {
            last.1 = k + 1;
        } else {
            runs.push((k, k + 1));
        }
    }
    if runs.len() == 1 {
        return moved(moves[0], piece);
    }
    let edge = |k: usize| t0 + (t1 - t0) * k as f32 / SLICES as f32;
    let n_at = b.head.dot(dir);
    // Keep `lo <= (q - head)·dir <= hi` (a slice keeps q·n <= off); the
    // ends open.
    let between = |lo: Option<f32>, hi: Option<f32>, child: Sdf| -> Sdf {
        let mut s = child;
        if let Some(lo) = lo {
            s = Sdf::Slice { n: -dir, off: -(n_at + lo), child: Box::new(s) };
        }
        if let Some(hi) = hi {
            s = Sdf::Slice { n: dir, off: n_at + hi, child: Box::new(s) };
        }
        s
    };
    let last = runs.len() - 1;
    let cut = |c: Sdf| -> Sdf {
        Sdf::Union {
            children: runs
                .iter()
                .enumerate()
                .map(|(r, &(a, z))| moved(moves[a], between((r > 0).then(|| edge(a)), (r < last).then(|| edge(z)), c.clone())))
                .collect(),
            k: 0.0,
        }
    };
    // Each named part stays one part (its slices inside its name).
    fn sliced(s: Sdf, cut: &dyn Fn(Sdf) -> Sdf) -> Sdf {
        match s {
            Sdf::Named { name, child } => Sdf::Named { name, child: Box::new(sliced(*child, cut)) },
            Sdf::Union { children, k } if k == 0.0 => Sdf::Union { children: children.into_iter().map(|c| sliced(c, cut)).collect(), k },
            other => cut(other),
        }
    }
    sliced(piece, &cut)
}

/// The shape's pieces (at rest, in the object's space) each bone moves; None
/// when no bone moves anything.
/// Also returns the pieces of no bone's parts apart (`loose`), and how
/// smoothly the bones' parts were joined at rest (`join`).
fn pieces(shape: Sdf, p: &ShapePose) -> Option<(Vec<Vec<Sdf>>, Vec<Vec<Sdf>>, f32)> {
    let bones = &p.bones;
    let any_parts = bones.iter().any(|b| !b.parts.is_empty());
    let deforming: Vec<usize> = (0..bones.len()).filter(|&j| !any_parts || !bones[j].parts.is_empty()).collect();
    if deforming.is_empty() {
        return None;
    }
    let nearest = |piece: &Sdf, among: &[usize]| -> usize {
        let b = crate::bounds::bounds(piece);
        if b.is_empty() || !b.min.is_finite() || !b.max.is_finite() {
            return among[0];
        }
        let c = p.to_rig.transform_point3(b.center());
        *among.iter().min_by(|&&i, &&j| seg(c, &bones[i]).total_cmp(&seg(c, &bones[j]))).unwrap()
    };
    let mut by_bone: Vec<Vec<Sdf>> = vec![Vec::new(); bones.len()];
    let mut loose: Vec<Vec<Sdf>> = vec![Vec::new(); bones.len()];
    let all_parts: Vec<String> = if p.own_parts { bones.iter().flat_map(|b| b.parts.iter().cloned()).collect() } else { Vec::new() };
    let join = smooth_join(&shape, &all_parts);
    let mut rest = shape;
    if p.own_parts && any_parts {
        // Bones bound to the same parts share them out by nearness.
        let mut groups: BTreeMap<Vec<String>, Vec<usize>> = BTreeMap::new();
        for &j in &deforming {
            let mut key = bones[j].parts.clone();
            key.sort();
            key.dedup();
            groups.entry(key).or_default().push(j);
        }
        // A part listed in several groups goes, piece by piece, to the nearest
        // of all the bones that list it.
        let keys: Vec<Vec<String>> = groups.keys().cloned().collect();
        let shared = rig::shared_parts(&keys);
        let mut bound: Vec<String> = Vec::new();
        for (key, members) in &groups {
            let own: Vec<String> = key.iter().filter(|k| !shared.contains(*k)).cloned().collect();
            if let Some(f) = rig::named_part_field(&rest, &own) {
                for piece in crate::union_parts(&f) {
                    let b = nearest(&piece, members);
                    by_bone[b].push(piece);
                }
            }
            bound.extend(key.iter().cloned());
        }
        for name in &shared {
            let listing: Vec<usize> = deforming.iter().copied().filter(|&j| bones[j].parts.contains(name)).collect();
            if let Some(f) = rig::named_part_field(&rest, std::slice::from_ref(name)) {
                for piece in crate::union_parts(&f) {
                    let b = nearest(&piece, &listing);
                    by_bone[b].push(piece);
                }
            }
        }
        rest = without_parts(&rest, &bound);
    }
    for piece in crate::union_parts(&rest) {
        if matches!(piece, Sdf::Empty) || crate::bounds::bounds(&piece).is_empty() {
            continue;
        }
        let b = nearest(&piece, &deforming);
        loose[b].push(piece);
    }
    // Pieces of one named part that go with one bone are that part again (the
    // head, made of three shapes, stays "head", not head[0], head[1]...).
    for v in by_bone.iter_mut().chain(loose.iter_mut()) {
        let mut out: Vec<Sdf> = Vec::new();
        let mut named: Vec<(String, Vec<Sdf>)> = Vec::new();
        for piece in v.drain(..) {
            match piece {
                Sdf::Named { name, child } => match named.iter_mut().find(|(n, _)| *n == name) {
                    Some((_, c)) => c.push(*child),
                    None => named.push((name, vec![*child])),
                },
                other => out.push(other),
            }
        }
        for (name, mut c) in named {
            let child = if c.len() == 1 { c.pop().unwrap() } else { Sdf::Union { children: c, k: 0.0 } };
            out.push(Sdf::Named { name, child: Box::new(child) });
        }
        *v = out;
    }
    Some((by_bone, loose, join))
}

/// The most a smooth union blends bones' parts (`names`) together: when
/// at least two of its children hold some, its fillets join pieces that
/// bones move apart (none: 0).
fn smooth_join(s: &Sdf, names: &[String]) -> f32 {
    fn holds(s: &Sdf, names: &[String]) -> bool {
        match s {
            Sdf::Named { name, child } => names.contains(name) || holds(child, names),
            Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().any(|c| holds(c, names)),
            Sdf::Subtract { base, .. } => holds(base, names),
            Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => holds(base, names),
            other => crate::bounds::single_child(other).is_some_and(|c| holds(c, names)),
        }
    }
    if names.is_empty() {
        return 0.0;
    }
    match s {
        Sdf::Union { children, k } => {
            let here = if *k > 0.0 && children.iter().filter(|c| holds(c, names)).count() >= 2 { *k } else { 0.0 };
            children.iter().map(|c| smooth_join(c, names)).fold(here, f32::max)
        }
        Sdf::Named { child, .. } => smooth_join(child, names),
        Sdf::Intersect { children, .. } => children.iter().map(|c| smooth_join(c, names)).fold(0.0, f32::max),
        Sdf::Subtract { base, .. } | Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => smooth_join(base, names),
        other => crate::bounds::single_child(other).map_or(0.0, |c| smooth_join(c, names)),
    }
}

fn seg(p: Vec3, b: &RigBone) -> f32 {
    let ab = b.tail - b.head;
    let t = if ab.length_squared() > 0.0 { ((p - b.head).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(b.head + ab * t)
}

/// The shape without the parts named `names` (what [`rig::part_field`] takes out).
fn without_parts(sdf: &Sdf, names: &[String]) -> Sdf {
    let w = |c: &Sdf| without_parts(c, names);
    match sdf {
        Sdf::Empty | Sdf::Prim { .. } => sdf.clone(),
        Sdf::Named { name, .. } if names.contains(name) => Sdf::Empty,
        Sdf::Union { children, k } => Sdf::Union { children: children.iter().map(w).collect(), k: *k },
        Sdf::Intersect { children, k } => Sdf::Intersect { children: children.iter().map(w).collect(), k: *k },
        // A cut stays a cut.
        Sdf::Subtract { base, cut, k } => Sdf::Subtract { base: Box::new(w(base)), cut: cut.clone(), k: *k },
        Sdf::Paint { base, region, k, soft } => Sdf::Paint { base: Box::new(w(base)), region: region.clone(), k: *k, soft: *soft },
        Sdf::Picture { base, set } => Sdf::Picture { base: Box::new(w(base)), set: set.clone() },
        other => match crate::bounds::single_child(other) {
            Some(c) => other.with_child(w(c)),
            None => other.clone(),
        },
    }
}

/// A rope's end in a posed scene: an end on the skinned `parent` (its shape, or
/// an object attached to one of its bones), within `reach` of it, goes where the
/// pose takes that spot; an end away from it stays. `p` and the answer are in
/// the parent's space; `parent` must be posed. Returns the moved point and what
/// it followed (a bone's name), or None when it stays.
pub(crate) fn follow_point(parent: &Object, path: &str, p: Vec3, reach: f32, ctx: &mut sdf::Ctx) -> Result<Option<(Vec3, String)>> {
    let Some(sp) = parent.posing.clone() else { return Ok(None) };
    let mut best: Option<(f32, Mat4, String)> = None;
    // The body: the piece nearest to the point, and the bone that moves it.
    let rest = {
        let mut o = parent.clone();
        o.posing = None;
        match &o.shape {
            Some(_) => sdf::compile_object_shape(&o, ctx, path)?,
            None => Sdf::Empty,
        }
    };
    let d = rest.dist(p);
    if d <= reach {
        let j = bone_at(&rest, &sp, p);
        best = Some((d, sp.mats[j], sp.bones[j].name.clone()));
    }
    // Attached objects (at rest: their transforms before the pose).
    for c in &parent.children {
        let (Some((m, before)), Some(_)) = (&c.posed_from, &c.shape) else { continue };
        let mut o = c.clone();
        o.posing = None;
        let s = sdf::compile_object_shape(&o, ctx, &object_path(path, &c.name))?;
        let local = transform_matrix(before).inverse().transform_point3(p);
        let sc = before.scale.iter().fold(f32::INFINITY, |a, &b| a.min(b.abs()));
        let d = s.dist(local) * sc;
        if d <= reach && best.as_ref().is_none_or(|b| d < b.0) {
            best = Some((d, *m, c.attach.clone().unwrap_or_default()));
        }
    }
    Ok(best.map(|(_, m, b)| (m.transform_point3(p), b)))
}

/// The bone that moves the spot `p` of the skinned shape `rest`: the one whose
/// moved pieces (see [`pose_sdf`]) hold the nearest surface.
fn bone_at(rest: &Sdf, sp: &ShapePose, p: Vec3) -> usize {
    let mut best = (f32::INFINITY, 0usize);
    let Some((bound, loose, _)) = pieces(rest.clone(), sp) else { return 0 };
    for (j, (a, b)) in bound.iter().zip(&loose).enumerate() {
        for c in a.iter().chain(b) {
            let d = c.dist(p);
            if d < best.0 {
                best = (d, j);
            }
        }
    }
    best.1
}
