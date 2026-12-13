//! Rigging spike: bones, skin weights derived from the shape tree, poses.
//!
//! Each bone may be bound to named parts of the object's shape. A vertex's weight
//! for a bone combines two distances:
//!
//! - the distance from the vertex to the bone's parts (the part's own field,
//!   cut out of the shape tree). It says *which parts* a vertex belongs to, and
//!   fades out over `blend`, so vertices in a smooth join between two parts are
//!   shared by both parts' bones;
//! - the distance from the vertex to the bone's segment (head to tail). It only
//!   decides between bones bound to the same parts: a mirrored `arms` part bound to
//!   both `arm_l` and `arm_r`, or several bones along one long part. The nearest
//!   bone wins and the others fade out over `blend`, so a bone never reaches the
//!   far side of the body.
//!
//! When some bones have parts, bones without parts are control bones (they move
//! their children, nothing else). When no bone has parts, weights come from bone
//! distance alone.
//!
//! Control: `blend` (per skeleton or per bone) sets how far a bone reaches,
//! `strength` (per bone) how hard it pulls where it overlaps other bones, and
//! `smooth` (per skeleton) blurs the weights along the mesh a few times.
//!
//! Rest frames: by default (`orient: "object"`) a bone's frame is the object's
//! frame moved to the bone's head, so pose rotations are around the object's axes.
//! With `orient: "bone"` the frame is also turned so its Y axis points from head
//! to tail (as in Blender), then twisted by `roll`; pose rotations are then around
//! the bone's own axes.

use std::collections::{BTreeMap, HashMap};

use glam::{Mat4, Quat, Vec3};

use crate::ir::{BonePose, Clip, Orient, Skeleton};
use crate::mesh::Mesh;
use crate::sdf::Sdf;
use crate::tape::{Evaluator, Tape};
use crate::{euler_quat, Error, Result};

/// Influences kept per vertex (glTF `JOINTS_0` / `WEIGHTS_0` hold 4).
pub const MAX_INFLUENCES: usize = 4;
/// Default reach of a bone past its parts, in voxels.
pub const DEFAULT_BLEND_VOXELS: f32 = 8.0;
/// Most rounds of weight smoothing allowed.
pub const MAX_SMOOTH: u32 = 100;

#[derive(Clone, Debug)]
pub struct RigBone {
    pub name: String,
    pub parent: Option<usize>,
    pub head: Vec3,
    pub tail: Vec3,
    pub parts: Vec<String>,
    /// Rest orientation in the object's space (identity for `orient: "object"`).
    pub rest: Quat,
    pub orient: Orient,
    /// Reach past the bone's parts and its fade along a chain (object units).
    pub blend: f32,
    /// Pull where this bone overlaps others (1 = normal).
    pub strength: f32,
}

impl RigBone {
    /// The bone's rest frame in the object's space.
    pub fn rest_frame(&self) -> Mat4 {
        Mat4::from_rotation_translation(self.rest, self.head)
    }

    /// The inverse of [`Self::rest_frame`], built directly (exact for unturned bones).
    pub fn inverse_rest_frame(&self) -> Mat4 {
        if self.rest == Quat::IDENTITY {
            return Mat4::from_translation(-self.head);
        }
        let inv = self.rest.inverse();
        Mat4::from_rotation_translation(inv, -(inv * self.head))
    }
}

/// Rest orientation of an `orient: "bone"` bone: Y along head -> tail, then `roll`
/// degrees around that axis. The turn from Y is the shortest one, so a bone along an
/// object axis keeps the other axes as close to the object's as possible.
pub fn bone_rest(head: Vec3, tail: Vec3, roll_deg: f32) -> Quat {
    let dir = (tail - head).normalize();
    let arc = if dir.dot(Vec3::Y) < -0.999_999 {
        // Pointing straight down: turn half a circle around Z (shortest arc is ambiguous).
        Quat::from_rotation_z(std::f32::consts::PI)
    } else {
        Quat::from_rotation_arc(Vec3::Y, dir)
    };
    (Quat::from_axis_angle(dir, roll_deg.to_radians()) * arc).normalize()
}

/// A validated skeleton with skin weights for one object's mesh.
#[derive(Clone, Debug)]
pub struct Rig {
    pub bones: Vec<RigBone>,
    /// Per mesh vertex: bone indices and weights (summing to 1, unused slots 0).
    pub joints: Vec<[u16; MAX_INFLUENCES]>,
    pub weights: Vec<[f32; MAX_INFLUENCES]>,
    pub poses: BTreeMap<String, BTreeMap<String, BonePose>>,
    /// Vertices outside every bound part (weighted by bone distance only).
    pub unbound_vertices: Vec<u32>,
    /// Rounds of weight smoothing (also used for objects that follow this skin).
    pub smooth: u32,
    /// Bones whose parts are mostly covered by other bones' parts (see [`Crowded`]).
    pub crowded: Vec<Crowded>,
    /// Notes from solving the poses' reaches (out of reach, bent the default way).
    pub ik_notes: Vec<String>,
    /// Animations made of the poses (exported as glTF animations).
    pub clips: BTreeMap<String, Clip>,
}

/// A bone (with the bones sharing its parts) that moves few of the vertices near
/// its own parts, because another bone's parts cover them: a thigh sunk inside the
/// rump barely bends.
#[derive(Clone, Debug)]
pub struct Crowded {
    pub bone: usize,
    /// Vertices nearer to this bone than to any other, and how many of them it
    /// (or a bone sharing its parts) moves most.
    pub near: usize,
    pub own: usize,
    /// The bone that moves most of the others.
    pub by: usize,
}

/// Skin weights of an object that bends with its parent's skeleton (`followSkin`).
#[derive(Clone, Debug)]
pub struct SharedSkin {
    /// The object's space -> the parent object's space (where the bones live).
    pub to_parent: Mat4,
    pub joints: Vec<[u16; MAX_INFLUENCES]>,
    pub weights: Vec<[f32; MAX_INFLUENCES]>,
    /// Vertices outside every bound part of the parent.
    pub unbound_vertices: Vec<u32>,
    /// How far the furthest of those is from the parent's surface.
    pub unbound_distance: f32,
    /// The parent's bones' `blend`s (how softly each hands over to the next).
    pub blends: Vec<f32>,
    /// The parent's bones' names (for warnings).
    pub bone_names: Vec<String>,
}

impl SharedSkin {
    pub fn remap(&self, source: &[u32]) -> (Vec<[u16; MAX_INFLUENCES]>, Vec<[f32; MAX_INFLUENCES]>) {
        (
            source.iter().map(|&s| self.joints[s as usize]).collect(),
            source.iter().map(|&s| self.weights[s as usize]).collect(),
        )
    }
}

/// Weights for `mesh` (in its own space, `to_parent` away from the parent) from the
/// parent's rig and shape. Each vertex is weighted as if it sat on the body below
/// it: distances to the parent's parts are measured past the body's surface.
pub fn follow(parent: &Rig, parent_shape: &Sdf, mesh: &Mesh, to_parent: Mat4) -> SharedSkin {
    let pts: Vec<Vec3> = mesh.positions.iter().map(|p| to_parent.transform_point3(Vec3::from(*p))).collect();
    let (mut w, unbound, far) = raw_weights_offset(&parent.bones, parent_shape, &pts, true);
    w.normalize();
    w.smooth(&mesh.indices, parent.smooth);
    let (joints, weights) = w.top_influences();
    SharedSkin { to_parent, joints, weights, unbound_vertices: unbound, unbound_distance: far, blends: parent.bones.iter().map(|b| b.blend).collect(), bone_names: parent.bones.iter().map(|b| b.name.clone()).collect() }
}

impl Rig {
    pub fn bone_index(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name == name)
    }

    /// A bone's rest frame relative to its parent's (the object's for a root bone):
    /// (rotation, translation). This is the glTF joint node's transform.
    pub fn rest_local(&self, i: usize) -> (Quat, Vec3) {
        crate::ik::rest_local(&self.bones, i)
    }

    /// Skinning matrix per bone for a named pose (object space -> object space).
    /// `None` gives the rest pose (all identity).
    pub fn skin_matrices(&self, pose: Option<&str>) -> Vec<Mat4> {
        pose_matrices(&self.bones, pose.and_then(|p| self.poses.get(p)))
    }

    /// How a child attached to bone `attach` (aiming with `aim`, if any) moves,
    /// given this rig's `skin_matrices`. None for a bone it does not have.
    pub fn follow_matrix(&self, mats: &[Mat4], attach: &str, aim: Option<&crate::ir::Aim>) -> Option<Mat4> {
        let b = self.bone_index(attach)?;
        let aim = aim.and_then(|a| Some((Vec3::from(a.pivot), self.bone_index(&a.bone)?, Vec3::from(a.at))));
        Some(attach_matrix(mats, b, aim))
    }

    /// Weights for vertices made by `shading::split_creases` (`source[i]` is the
    /// original vertex of split vertex `i`).
    pub fn remap(&self, source: &[u32]) -> (Vec<[u16; MAX_INFLUENCES]>, Vec<[f32; MAX_INFLUENCES]>) {
        (
            source.iter().map(|&s| self.joints[s as usize]).collect(),
            source.iter().map(|&s| self.weights[s as usize]).collect(),
        )
    }
}

/// A vertex's color in the weights view. The bones' colors are mixed by their
/// weights cubed: the strongest bone shows clearly (two colors mixed half and
/// half make a third color that looks like another bone), and the hand-over
/// still shows as a narrow band.
pub fn weight_color(j: &[u16; MAX_INFLUENCES], w: &[f32; MAX_INFLUENCES]) -> Vec3 {
    let sharp: Vec<f32> = w.iter().map(|x| x.max(0.0).powi(3)).collect();
    let total: f32 = sharp.iter().sum();
    if total <= 0.0 {
        return Vec3::splat(0.35);
    }
    (0..MAX_INFLUENCES).map(|k| bone_color(j[k] as usize) * (sharp[k] / total)).sum()
}

/// A distinct color per bone (linear RGB), for weight previews.
pub fn bone_color(i: usize) -> Vec3 {
    // 18 colors chosen to be told apart (Sasha Trubetskoy's list without white,
    // black and gray), with no two similar hues close together in the order. Past
    // the end they repeat, darker each time round.
    const PALETTE: [u32; 18] = [
        0xE6194B, 0x4363D8, 0x3CB44B, 0xFFE119, 0x911EB4, 0x42D4F4, 0xF58231, 0xF032E6, 0xBFEF45,
        0x800000, 0x469990, 0xFABED4, 0x000075, 0x9A6324, 0xDCBEFF, 0x808000, 0xAAFFC3, 0xFFD8B1,
    ];
    let c = PALETTE[i % PALETTE.len()];
    let dim = 0.6f32.powi((i / PALETTE.len()) as i32);
    let ch = |s: u32| crate::color::srgb_to_linear(((c >> s) & 0xff) as f32 / 255.0) * dim;
    Vec3::new(ch(16), ch(8), ch(0))
}

/// Moves positions and normals by a pose (linear blend skinning).
pub fn skin(
    pos: &[[f32; 3]],
    nrm: &[[f32; 3]],
    joints: &[[u16; MAX_INFLUENCES]],
    weights: &[[f32; MAX_INFLUENCES]],
    mats: &[Mat4],
) -> (Vec<Vec3>, Vec<Vec3>) {
    let mut p_out = Vec::with_capacity(pos.len());
    let mut n_out = Vec::with_capacity(pos.len());
    for i in 0..pos.len() {
        let mut m = Mat4::ZERO;
        for k in 0..MAX_INFLUENCES {
            if weights[i][k] > 0.0 {
                m += mats[joints[i][k] as usize] * weights[i][k];
            }
        }
        p_out.push(m.transform_point3(pos[i].into()));
        n_out.push(m.transform_vector3(nrm[i].into()).normalize_or_zero());
    }
    (p_out, n_out)
}

fn finite(v: [f32; 3]) -> bool {
    v.iter().all(|x| x.is_finite())
}

/// Checks a skeleton against its object's shape. `part_names` are the named parts
/// the shape has; `default_blend` is used when neither the skeleton nor a bone sets one.
pub fn validate(sk: &Skeleton, part_names: &[String], default_blend: f32, path: &str) -> Result<Vec<RigBone>> {
    let err = |m: String| Err(Error(format!("{path}: skeleton: {m}")));
    if sk.bones.is_empty() {
        return err("needs at least one bone".into());
    }
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut bones = Vec::new();
    for (i, b) in sk.bones.iter().enumerate() {
        if b.name.is_empty() {
            return err(format!("bone {i} has no name"));
        }
        if index.insert(b.name.as_str(), i).is_some() {
            return err(format!("two bones are named {:?}", b.name));
        }
        let parent = match &b.parent {
            None => None,
            Some(p) => match index.get(p.as_str()) {
                Some(&j) if j < i => Some(j),
                _ => return err(format!("bone {:?}: parent {p:?} must be a bone listed before it", b.name)),
            },
        };
        if !finite(b.head) || !finite(b.tail) {
            return err(format!("bone {:?}: head and tail must be finite", b.name));
        }
        let orient = b.orient.unwrap_or(sk.orient);
        if !b.roll.is_finite() {
            return err(format!("bone {:?}: roll must be a finite number", b.name));
        }
        let (head, tail) = (Vec3::from(b.head), Vec3::from(b.tail));
        let rest = match orient {
            Orient::Object => {
                if b.roll != 0.0 {
                    return err(format!("bone {:?}: roll needs orient \"bone\"", b.name));
                }
                Quat::IDENTITY
            }
            Orient::Bone => {
                if (tail - head).length() < 1e-6 {
                    return err(format!("bone {:?}: orient \"bone\" needs a tail away from the head", b.name));
                }
                bone_rest(head, tail, b.roll)
            }
        };
        for part in &b.parts {
            if !part_names.contains(part) {
                let mut known = part_names.to_vec();
                known.sort();
                known.dedup();
                return err(format!("bone {:?}: no part named {part:?} in the shape (named parts: {known:?})", b.name));
            }
        }
        if let Some(bl) = b.blend {
            if !(bl.is_finite() && bl > 0.0) {
                return err(format!("bone {:?}: blend must be a positive number, got {bl}", b.name));
            }
        }
        let strength = b.strength.unwrap_or(1.0);
        if !(strength.is_finite() && strength > 0.0 && strength <= 1000.0) {
            return err(format!("bone {:?}: strength must be a number above 0 (at most 1000), got {strength}", b.name));
        }
        let blend = b.blend.or(sk.blend).unwrap_or(default_blend);
        bones.push(RigBone { name: b.name.clone(), parent, head, tail, parts: b.parts.clone(), rest, orient, blend, strength });
    }
    if let Some(bl) = sk.blend {
        if !(bl.is_finite() && bl > 0.0) {
            return err(format!("blend must be a positive number, got {bl}"));
        }
    }
    if let Some(share) = sk.chain_blend {
        if !(share.is_finite() && (0.0..=1.0).contains(&share)) {
            return err(format!("chainBlend must be a share from 0 to 1 of each bone's length, got {share}"));
        }
        chain_blend(&mut bones, share);
    }
    if sk.smooth > MAX_SMOOTH {
        return err(format!("smooth must be at most {MAX_SMOOTH} rounds, got {}", sk.smooth));
    }
    for (pose, map) in &sk.poses {
        for (bone, bp) in map {
            if !index.contains_key(bone.as_str()) {
                return err(format!("pose {pose:?}: unknown bone {bone:?}"));
            }
            if !finite(bp.rotate) || !finite(bp.translate) {
                return err(format!("pose {pose:?}, bone {bone:?}: values must be finite"));
            }
        }
    }
    for (clip, c) in &sk.clips {
        if c.keys.is_empty() {
            return err(format!("clip {clip:?} needs at least one key"));
        }
        let mut last = f32::NEG_INFINITY;
        for crate::ir::ClipKey(t, pose) in &c.keys {
            if !t.is_finite() || *t < 0.0 {
                return err(format!("clip {clip:?}: key times must be seconds from 0, got {t}"));
            }
            if *t <= last {
                return err(format!("clip {clip:?}: key times must go up, {t} comes after {last}"));
            }
            last = *t;
            if pose != "rest" && !sk.poses.contains_key(pose) {
                let known: Vec<&str> = sk.poses.keys().map(String::as_str).collect();
                return err(format!("clip {clip:?}: unknown pose {pose:?} (poses: rest, {})", known.join(", ")));
            }
        }
        if c.looped && c.keys.len() < 2 {
            return err(format!("clip {clip:?} loops, so it needs at least two keys"));
        }
    }
    Ok(bones)
}

/// Softer bends along chains: each bone that moves the mesh next to another one
/// (its parent or a child, both moving the mesh) reaches at least `share` of the
/// shorter one's length past its parts, so a joint hands over along that much of
/// the chain instead of within a few voxels (a 7-bone tentacle bent at each joint
/// curls instead of folding in sharp corners).
fn chain_blend(bones: &mut [RigBone], share: f32) {
    let any_parts = bones.iter().any(|b| !b.parts.is_empty());
    let deforms = |b: &RigBone| !any_parts || !b.parts.is_empty();
    let len: Vec<f32> = bones.iter().map(|b| b.head.distance(b.tail)).collect();
    let mut want = vec![0.0f32; bones.len()];
    for (j, b) in bones.iter().enumerate() {
        let Some(p) = b.parent else { continue };
        if !(deforms(b) && deforms(&bones[p])) {
            continue;
        }
        let w = share * len[j].min(len[p]);
        want[j] = want[j].max(w);
        want[p] = want[p].max(w);
    }
    for (b, w) in bones.iter_mut().zip(want) {
        b.blend = b.blend.max(w);
    }
}

/// Skinning matrix per bone for a pose given as bone changes (object space ->
/// object space); `None`: the rest pose (all identity). Reaches must be solved
/// already (see `ik::resolve`).
pub fn pose_matrices(bones: &[RigBone], pose: Option<&BTreeMap<String, BonePose>>) -> Vec<Mat4> {
    let empty = BTreeMap::new();
    let pose = pose.unwrap_or(&empty);
    let mut world: Vec<Mat4> = Vec::with_capacity(bones.len());
    for (i, b) in bones.iter().enumerate() {
        let parent_world = b.parent.map_or(Mat4::IDENTITY, |p| world[p]);
        let (rq, rt) = crate::ik::rest_local(bones, i);
        let bp = pose.get(&b.name).cloned().unwrap_or_default();
        // The pose acts in the bone's own frame, around its head.
        let local = Mat4::from_rotation_translation(rq, rt) * Mat4::from_translation(bp.translate.into()) * Mat4::from_quat(euler_quat(bp.rotate));
        world.push(parent_world * local);
    }
    world.iter().zip(bones).map(|(w, b)| *w * b.inverse_rest_frame()).collect()
}

/// How an object attached to bone `bone` moves in a pose (`mats` from
/// [`pose_matrices`]): the bone's move, and with `aim` (pivot, aimed bone, aimed
/// point, at rest) also the turn around the moved pivot that keeps it pointing at
/// where the aimed bone took that point. The turn is the shortest one, so the
/// object keeps the attached bone's twist (a piston's cylinder rolls with the
/// thigh, pointing at its rod's end on the shin).
pub fn attach_matrix(mats: &[Mat4], bone: usize, aim: Option<(Vec3, usize, Vec3)>) -> Mat4 {
    let m = mats[bone];
    let Some((pivot, other, at)) = aim else { return m };
    let p = m.transform_point3(pivot);
    let from = m.transform_vector3(at - pivot);
    let to = mats[other].transform_point3(at) - p;
    if from.length() < 1e-6 || to.length() < 1e-6 {
        return m;
    }
    let q = Quat::from_rotation_arc(from.normalize(), to.normalize());
    Mat4::from_translation(p) * Mat4::from_quat(q) * Mat4::from_translation(-p) * m
}

/// The field of only the parts named `names`, cut out of the shape tree with the
/// transforms and space operations above them. `None` if no such part exists.
pub fn part_field(sdf: &Sdf, names: &[String]) -> Option<Sdf> {
    cut_parts(sdf, names, false)
}

/// [`part_field`] with each part kept under its name (so the parts can still be
/// found by name in what is made from it, as a posed shape's pieces).
pub(crate) fn named_part_field(sdf: &Sdf, names: &[String]) -> Option<Sdf> {
    cut_parts(sdf, names, true)
}

fn cut_parts(sdf: &Sdf, names: &[String], keep: bool) -> Option<Sdf> {
    // The same operation around a new child, without copying the old subtree.
    let rewrap = |child: Sdf| -> Sdf {
        let child = Box::new(child);
        match sdf {
            Sdf::Transform { t, rot, inv_rot, s, s_min, .. } => {
                Sdf::Transform { t: *t, rot: *rot, inv_rot: *inv_rot, s: *s, s_min: *s_min, child }
            }
            Sdf::Mirror { axes, .. } => Sdf::Mirror { axes: *axes, child },
            Sdf::Repeat { spacing, count, .. } => Sdf::Repeat { spacing: *spacing, count: *count, child },
            Sdf::Twist { k, .. } => Sdf::Twist { k: *k, child },
            Sdf::Bend { k, .. } => Sdf::Bend { k: *k, child },
            Sdf::Lift { map, .. } => Sdf::Lift { map: map.clone(), child },
            Sdf::Warp { warp, .. } => Sdf::Warp { warp: warp.clone(), child },
            Sdf::Round { r, .. } => Sdf::Round { r: *r, child },
            Sdf::Shell { t, .. } => Sdf::Shell { t: *t, child },
            Sdf::Displace { amp, freq, seed, .. } => Sdf::Displace { amp: *amp, freq: *freq, seed: *seed, child },
            Sdf::Band { band, .. } => Sdf::Band { band: band.clone(), child },
            Sdf::RadialRepeat { count, phase, .. } => Sdf::RadialRepeat { count: *count, phase: *phase, child },
            Sdf::Slice { n, off, .. } => Sdf::Slice { n: *n, off: *off, child },
            _ => unreachable!("not a single-child space or surface operation"),
        }
    };
    let many = |list: Vec<&Sdf>| -> Option<Sdf> {
        let found: Vec<Sdf> = list.into_iter().filter_map(|c| cut_parts(c, names, keep)).collect();
        match found.len() {
            0 => None,
            1 => found.into_iter().next(),
            _ => Some(Sdf::Union { children: found, k: 0.0 }),
        }
    };
    match sdf {
        Sdf::Empty | Sdf::Prim { .. } => None,
        Sdf::Named { name, child } => {
            if names.contains(name) {
                Some(if keep { sdf.clone() } else { (**child).clone() })
            } else {
                cut_parts(child, names, keep)
            }
        }
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => many(children.iter().collect()),
        // A part inside a cut is empty space, not body: look in the cut only when
        // the base has no such part.
        Sdf::Subtract { base, cut, .. } => cut_parts(base, names, keep).or_else(|| cut_parts(cut, names, keep)),
        Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => cut_parts(base, names, keep),
        Sdf::Transform { child, .. }
        | Sdf::Mirror { child, .. }
        | Sdf::Repeat { child, .. }
        | Sdf::Twist { child, .. }
        | Sdf::Bend { child, .. }
        | Sdf::Lift { child, .. }
        | Sdf::Warp { child, .. }
        | Sdf::Round { child, .. }
        | Sdf::Shell { child, .. }
        | Sdf::Displace { child, .. }
        | Sdf::Band { child, .. }
        | Sdf::RadialRepeat { child, .. }
        | Sdf::Slice { child, .. } => cut_parts(child, names, keep).map(rewrap),
    }
}

fn segment_distance(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let t = if ab.length_squared() > 0.0 { ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
    (p - (a + ab * t)).length()
}

/// 1 inside the part, fading smoothly to 0 at `blend` outside it.
fn falloff(d: f32, blend: f32) -> f32 {
    let t = 1.0 - (d / blend).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn keys(joints: Vec<[u16; MAX_INFLUENCES]>, weights: Vec<[f32; MAX_INFLUENCES]>) -> Vec<crate::simplify::SkinKey> {
    joints.into_iter().zip(weights).collect()
}

/// Part names listed in more than one group of bones (groups are bones with
/// the same sorted part list).
pub(crate) fn shared_parts(keys: &[Vec<String>]) -> Vec<String> {
    let mut seen: BTreeMap<&String, usize> = BTreeMap::new();
    for key in keys {
        for k in key {
            *seen.entry(k).or_default() += 1;
        }
    }
    seen.into_iter().filter(|(_, c)| *c > 1).map(|(k, _)| k.clone()).collect()
}

/// Rough skin weights for the dense mesh, before simplification (no smoothing):
/// the simplifier uses them to keep vertices across joints.
pub fn skin_keys(sk: &Skeleton, shape: &Sdf, mesh: &Mesh, voxel: f32, path: &str) -> Result<Vec<crate::simplify::SkinKey>> {
    let part_names: Vec<String> = crate::bounds::named_parts(shape).into_iter().map(|(n, _)| n).collect();
    let bones = validate(sk, &part_names, voxel * DEFAULT_BLEND_VOXELS, path)?;
    let pts: Vec<Vec3> = mesh.positions.iter().map(|p| Vec3::from(*p)).collect();
    let (mut w, _) = raw_weights(&bones, shape, &pts);
    w.normalize();
    let (j, wt) = w.top_influences();
    Ok(keys(j, wt))
}

/// Like [`skin_keys`], for an object that follows its parent's skin.
pub fn follow_keys(parent: &Rig, parent_shape: &Sdf, mesh: &Mesh, to_parent: Mat4) -> Vec<crate::simplify::SkinKey> {
    let pts: Vec<Vec3> = mesh.positions.iter().map(|p| to_parent.transform_point3(Vec3::from(*p))).collect();
    let (mut w, _, _) = raw_weights_offset(&parent.bones, parent_shape, &pts, true);
    w.normalize();
    let (j, wt) = w.top_influences();
    keys(j, wt)
}

/// Builds the rig: validates the skeleton and computes weights for `mesh`'s vertices.
pub fn build(sk: &Skeleton, shape: &Sdf, mesh: &Mesh, voxel: f32, path: &str) -> Result<Rig> {
    let part_names: Vec<String> = crate::bounds::named_parts(shape).into_iter().map(|(n, _)| n).collect();
    let bones = validate(sk, &part_names, voxel * DEFAULT_BLEND_VOXELS, path)?;
    let pts: Vec<Vec3> = mesh.positions.iter().map(|p| Vec3::from(*p)).collect();
    let (mut w, unbound) = raw_weights(&bones, shape, &pts);
    w.normalize();
    w.smooth(&mesh.indices, sk.smooth);
    let (joints, weights) = w.top_influences();
    let crowded = crowded_bones(&bones, &pts, &joints, &weights);
    // Reaches are solved into plain turns here.
    let (poses, ik_notes) = crate::ik::resolve(&bones, &sk.poses, path)?;
    Ok(Rig { bones, joints, weights, poses, unbound_vertices: unbound, smooth: sk.smooth, crowded, ik_notes, clips: sk.clips.clone() })
}

/// Bones with parts that move under a quarter of the vertices nearest to them (of
/// all the bones), while one bone with other parts moves more of those than they
/// do: a thigh whose part is sunk inside the rump part leaves the hip to the pelvis.
fn crowded_bones(bones: &[RigBone], pts: &[Vec3], joints: &[[u16; MAX_INFLUENCES]], weights: &[[f32; MAX_INFLUENCES]]) -> Vec<Crowded> {
    let dominant: Vec<usize> = joints
        .iter()
        .zip(weights)
        .map(|(j, w)| j[(0..MAX_INFLUENCES).max_by(|&a, &b| w[a].total_cmp(&w[b])).unwrap_or(0)] as usize)
        .collect();
    let key = |b: &RigBone| {
        let mut k = b.parts.clone();
        k.sort();
        k.dedup();
        k
    };
    let keys: Vec<Vec<String>> = bones.iter().map(key).collect();
    // Only bones that deform: with parts (or every bone when none has parts).
    let deforming: Vec<usize> = (0..bones.len()).filter(|&j| !keys[j].is_empty()).collect();
    if deforming.len() < 2 {
        return Vec::new();
    }
    let mut mine: Vec<Vec<usize>> = vec![Vec::new(); bones.len()];
    for (v, &p) in pts.iter().enumerate() {
        let j = deforming
            .iter()
            .copied()
            .min_by(|&a, &b| segment_distance(p, bones[a].head, bones[a].tail).total_cmp(&segment_distance(p, bones[b].head, bones[b].tail)))
            .unwrap();
        mine[j].push(v);
    }
    let mut out = Vec::new();
    for &i in &deforming {
        let verts = &mine[i];
        if verts.len() < 30 {
            continue;
        }
        let mut counts = vec![0usize; bones.len()];
        verts.iter().for_each(|&v| counts[dominant[v]] += 1);
        // Bones sharing the parts (a chain along one limb) count as this one.
        let own: usize = (0..bones.len()).filter(|&j| keys[j] == keys[i]).map(|j| counts[j]).sum();
        let by = (0..bones.len()).filter(|&j| keys[j] != keys[i]).max_by_key(|&j| counts[j]);
        if let Some(by) = by {
            if own * 4 < verts.len() && counts[by] > own {
                out.push(Crowded { bone: i, near: verts.len(), own, by });
            }
        }
    }
    out
}

/// Per-point weights, keeping only the bones that can reach each point (row `i` is
/// `entries[start[i]..start[i + 1]]`). Entries may be 0: a bone near enough to
/// receive weight from smoothing, but not from distance.
#[derive(Clone, Debug, Default)]
pub struct SparseWeights {
    pub start: Vec<u32>,
    pub entries: Vec<(u16, f32)>,
}

impl SparseWeights {
    pub fn row(&self, i: usize) -> &[(u16, f32)] {
        &self.entries[self.start[i] as usize..self.start[i + 1] as usize]
    }

    pub fn len(&self) -> usize {
        self.start.len().saturating_sub(1)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Scales each row to sum to 1.
    pub fn normalize(&mut self) {
        for i in 0..self.len() {
            let (a, b) = (self.start[i] as usize, self.start[i + 1] as usize);
            let sum: f32 = self.entries[a..b].iter().map(|e| e.1).sum();
            if sum > 0.0 {
                self.entries[a..b].iter_mut().for_each(|e| e.1 /= sum);
            }
        }
    }

    /// Blurs normalized weights along mesh edges, `rounds` times: each weight moves
    /// halfway to its neighbors' average. A bone's weight only flows to points the
    /// bone can reach (its row entries), so it never leaks to the far side of a
    /// body. Rows keep summing to 1.
    pub fn smooth(&mut self, indices: &[u32], rounds: u32) {
        let n = self.len();
        if rounds == 0 || n == 0 {
            return;
        }
        let mut nbrs: Vec<Vec<u32>> = vec![Vec::new(); n];
        for t in indices.chunks_exact(3) {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                nbrs[a as usize].push(b);
                nbrs[b as usize].push(a);
            }
        }
        for l in &mut nbrs {
            l.sort_unstable();
            l.dedup();
        }
        let weight_of = |w: &SparseWeights, k: usize, bone: u16| -> f32 {
            w.row(k).iter().find(|e| e.0 == bone).map_or(0.0, |e| e.1)
        };
        let mut next = self.entries.clone();
        for _ in 0..rounds {
            for i in 0..n {
                if nbrs[i].is_empty() {
                    continue;
                }
                let inv = 1.0 / nbrs[i].len() as f32;
                let (a, b) = (self.start[i] as usize, self.start[i + 1] as usize);
                let mut sum = 0.0;
                for e in a..b {
                    let (bone, w) = self.entries[e];
                    let avg: f32 = nbrs[i].iter().map(|&k| weight_of(self, k as usize, bone)).sum::<f32>() * inv;
                    let v = 0.5 * w + 0.5 * avg;
                    next[e] = (bone, v);
                    sum += v;
                }
                if sum > 0.0 {
                    next[a..b].iter_mut().for_each(|e| e.1 /= sum);
                }
            }
            std::mem::swap(&mut self.entries, &mut next);
        }
    }

    /// Keeps the strongest `MAX_INFLUENCES` bones per row, drops tiny ones, and
    /// normalizes so each vertex's weights sum to exactly 1.
    pub fn top_influences(&self) -> (Vec<[u16; MAX_INFLUENCES]>, Vec<[f32; MAX_INFLUENCES]>) {
        let n = self.len();
        let mut joints = Vec::with_capacity(n);
        let mut weights = Vec::with_capacity(n);
        let mut row: Vec<(u16, f32)> = Vec::new();
        for i in 0..n {
            row.clear();
            row.extend_from_slice(self.row(i));
            row.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            let mut j4 = [0u16; MAX_INFLUENCES];
            let mut w4 = [0f32; MAX_INFLUENCES];
            for (k, &(bone, w)) in row.iter().take(MAX_INFLUENCES).enumerate() {
                j4[k] = bone;
                w4[k] = w;
            }
            // Drop tiny influences, then normalize.
            let top = w4[0];
            for w in &mut w4 {
                if *w < top * 0.01 {
                    *w = 0.0;
                }
            }
            let sum: f32 = w4.iter().sum();
            if !(sum > 0.0) {
                // No bone reaches this point: follow the first bone.
                joints.push([0; MAX_INFLUENCES]);
                let mut one = [0.0; MAX_INFLUENCES];
                one[0] = 1.0;
                weights.push(one);
                continue;
            }
            for k in 0..MAX_INFLUENCES {
                w4[k] /= sum;
                if w4[k] == 0.0 {
                    j4[k] = 0;
                }
            }
            // Exact sum of 1: the largest weight takes the rounding error.
            w4[0] = 1.0 - w4[1..].iter().sum::<f32>();
            joints.push(j4);
            weights.push(w4);
        }
        (joints, weights)
    }
}

/// How far past its fade-out a bone may still receive weight from smoothing
/// (in multiples of its `blend`).
const REACH: f32 = 2.0;

/// Weights of the bones that can reach every point, and which points are
/// outside every bound part.
pub fn raw_weights(bones: &[RigBone], shape: &Sdf, pts: &[Vec3]) -> (SparseWeights, Vec<u32>) {
    let (w, unbound, _) = raw_weights_offset(bones, shape, pts, false);
    (w, unbound)
}

/// With `offset`, part distances are measured from the shape's surface instead of
/// from the point (for points outside the shape, like clothes over a body), and
/// points further than every bone's `blend` from the surface count as unbound.
/// Also returns how far the furthest unbound point is from the surface.
fn raw_weights_offset(bones: &[RigBone], shape: &Sdf, pts: &[Vec3], offset: bool) -> (SparseWeights, Vec<u32>, f32) {
    let n = pts.len();
    let nb = bones.len();
    let surface: Vec<f32> = if offset {
        let tape = Tape::compile(shape);
        let mut d = vec![0.0; n];
        Evaluator::new(&tape).eval_many(pts, &mut d);
        d.iter().map(|&d| d.max(0.0)).collect()
    } else {
        Vec::new()
    };
    // Bones are grouped by the set of parts they are bound to. When any bone has
    // parts, bones without parts are control bones: they deform nothing directly,
    // only through their children. With no parts anywhere, every bone is in one group
    // and weights come from bone distance alone.
    let any_parts = bones.iter().any(|b| !b.parts.is_empty());
    let mut keys: Vec<Vec<String>> = Vec::new();
    let mut group: Vec<Option<usize>> = Vec::new();
    let mut group_blend: Vec<f32> = Vec::new();
    for b in bones {
        if any_parts && b.parts.is_empty() {
            group.push(None);
            continue;
        }
        let mut key = b.parts.clone();
        key.sort();
        key.dedup();
        let g = keys.iter().position(|k| *k == key).unwrap_or_else(|| {
            keys.push(key);
            group_blend.push(0.0);
            keys.len() - 1
        });
        // A group reaches as far as its widest-reaching bone.
        group_blend[g] = group_blend[g].max(b.blend);
        group.push(Some(g));
    }
    let max_blend = bones.iter().map(|b| b.blend).fold(0.0f32, f32::max);
    // A part listed in several groups (one "hooves" part on all four pastern
    // bones) is measured on its own: each spot of it belongs to the group with
    // the nearest bone, not to all of them at once.
    let shared = shared_parts(&keys);
    let mut units: Vec<Vec<String>> = Vec::new();
    // (unit, the bones that list it when shared) per group.
    let mut group_units: Vec<Vec<(usize, Option<Vec<usize>>)>> = vec![Vec::new(); keys.len()];
    for (g, key) in keys.iter().enumerate() {
        let own: Vec<String> = key.iter().filter(|k| !shared.contains(*k)).cloned().collect();
        if !own.is_empty() || key.is_empty() {
            units.push(own);
            group_units[g].push((units.len() - 1, None));
        }
    }
    for name in &shared {
        units.push(vec![name.clone()]);
        let listing: Vec<usize> = (0..nb).filter(|&j| group[j].is_some() && bones[j].parts.contains(name)).collect();
        for (g, key) in keys.iter().enumerate() {
            if key.contains(name) {
                group_units[g].push((units.len() - 1, Some(listing.clone())));
            }
        }
    }
    // Distance from each point to each unit's parts (0 for a group without parts).
    let part_dist: Vec<Vec<f32>> = units
        .iter()
        .map(|key| {
            if key.is_empty() {
                return vec![0.0; n];
            }
            let field = part_field(shape, key).expect("validated parts exist");
            let tape = Tape::compile(&field);
            let mut d = vec![0.0; n];
            Evaluator::new(&tape).eval_many(pts, &mut d);
            if offset {
                d.iter_mut().zip(&surface).for_each(|(d, &s)| *d -= s);
            }
            d
        })
        .collect();

    let mut out = SparseWeights { start: Vec::with_capacity(n + 1), entries: Vec::with_capacity(n * 2) };
    out.start.push(0);
    let mut unbound = Vec::new();
    let mut far = 0.0f32;
    let mut dseg = vec![0.0f32; nb];
    let mut dmin = vec![f32::INFINITY; keys.len().max(1)];
    let mut member = vec![0.0f32; keys.len()];
    let mut near = vec![false; keys.len()];
    let mut gnear = vec![f32::INFINITY; keys.len()];
    for (i, &p) in pts.iter().enumerate() {
        gnear.iter_mut().for_each(|d| *d = f32::INFINITY);
        for (j, b) in bones.iter().enumerate() {
            dseg[j] = segment_distance(p, b.head, b.tail);
            if let Some(g) = group[j] {
                gnear[g] = gnear[g].min(dseg[j]);
            }
        }
        for g in 0..keys.len() {
            member[g] = 0.0;
            near[g] = false;
            for (u, listing) in &group_units[g] {
                let d = part_dist[*u][i];
                // A shared part: this group's claim fades as another group's
                // bone is nearer than its own.
                let claim = match listing {
                    None => 1.0,
                    Some(l) => {
                        let best = l.iter().map(|&j| dseg[j]).fold(f32::INFINITY, f32::min);
                        falloff(gnear[g] - best, group_blend[g])
                    }
                };
                member[g] = member[g].max(falloff(d, group_blend[g]) * claim);
                near[g] |= d < group_blend[g] * REACH && claim > 0.0;
            }
        }
        // Outside every part: treat all deforming bones as one group, by distance.
        let bound = member.iter().any(|&m| m > 0.0);
        if !bound || (offset && surface[i] > max_blend) {
            unbound.push(i as u32);
            if offset {
                far = far.max(surface[i]);
            }
        }
        // (group, membership) of bone j at this point, if the bone may reach it.
        let gm = |j: usize| -> Option<(usize, f32)> {
            let g = group[j]?;
            if bound { near[g].then(|| (g, member[g])) } else { Some((0, 1.0)) }
        };
        dmin.iter_mut().for_each(|d| *d = f32::INFINITY);
        for j in 0..nb {
            if let Some((g, m)) = gm(j) {
                if m > 0.0 || !bound {
                    dmin[g] = dmin[g].min(dseg[j]);
                }
            }
        }
        // Within a group, the nearest bone wins and others fade out over their
        // `blend` (a mirrored pair, or a chain along one part). Across groups, part
        // membership mixes them (smooth joins between parts). Bones a little past
        // their fade-out are kept with weight 0, for smoothing.
        for (j, b) in bones.iter().enumerate() {
            if let Some((g, m)) = gm(j) {
                let over = dseg[j] - dmin[g];
                if over < b.blend * REACH {
                    out.entries.push((j as u16, b.strength * m * falloff(over, b.blend)));
                }
            }
        }
        out.start.push(out.entries.len() as u32);
    }
    (out, unbound, far)
}
