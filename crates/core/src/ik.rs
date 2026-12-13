//! Reaching (inverse kinematics): a pose can say where a bone's tail should go
//! ("the hand goes here", "the foot stays on the floor"), and the bones up its
//! chain turn so it gets there. Solved once when the rig is built, into plain
//! rotations, so everything that reads poses (previews, frozen builds, inspect)
//! sees ordinary turns.
//!
//! Method: the chain's joints are moved with FABRIK (pull the end to the target and
//! the root back, a few times), the bend is turned toward the pole if one is given,
//! then each bone, from the root down, is turned the shortest way so it points at
//! its new next joint.

use std::collections::BTreeMap;

use glam::{EulerRot, Mat4, Quat, Vec3};

use crate::ir::{BonePose, Reach};
use crate::rig::RigBone;
use crate::{euler_quat, Error, Result};

/// Bones that bend for a reach unless `chain` says otherwise (a forearm and upper arm).
const DEFAULT_CHAIN: usize = 2;

/// A bone's rest frame relative to its parent's (the object's for a root bone).
pub fn rest_local(bones: &[RigBone], i: usize) -> (Quat, Vec3) {
    let b = &bones[i];
    match b.parent {
        None => (b.rest, b.head),
        Some(p) => {
            let pb = &bones[p];
            let inv = pb.rest.inverse();
            ((inv * b.rest).normalize(), inv * (b.head - pb.head))
        }
    }
}

/// Each bone's frame in the object's space for these pose turns and moves.
fn frames(bones: &[RigBone], rot: &[Quat], mov: &[Vec3]) -> Vec<Mat4> {
    let mut world: Vec<Mat4> = Vec::with_capacity(bones.len());
    for (i, b) in bones.iter().enumerate() {
        let parent = b.parent.map_or(Mat4::IDENTITY, |p| world[p]);
        let (rq, rt) = rest_local(bones, i);
        world.push(parent * Mat4::from_rotation_translation(rq, rt) * Mat4::from_translation(mov[i]) * Mat4::from_quat(rot[i]));
    }
    world
}

fn head(w: &Mat4) -> Vec3 {
    w.transform_point3(Vec3::ZERO)
}

fn tail(bones: &[RigBone], w: &[Mat4], i: usize) -> Vec3 {
    w[i].transform_point3(bones[i].inverse_rest_frame().transform_point3(bones[i].tail))
}

/// The pose's turns as degrees around X then Y then Z (what `euler_quat` reads).
fn to_degrees(q: Quat) -> [f32; 3] {
    let (z, y, x) = q.to_euler(EulerRot::ZYX);
    let d = |v: f32| (v.to_degrees() * 1e4).round() / 1e4;
    [d(x), d(y), d(z)]
}

/// Solves every reach in the poses into plain turns. Returns the poses and notes
/// for inspect (a target out of reach, a straight chain bent the default way).
pub fn resolve(
    bones: &[RigBone],
    poses: &BTreeMap<String, BTreeMap<String, BonePose>>,
    path: &str,
) -> Result<(BTreeMap<String, BTreeMap<String, BonePose>>, Vec<String>)> {
    let mut notes = Vec::new();
    let mut out = BTreeMap::new();
    for (name, pose) in poses {
        // A twist turns around the bone's length in its own frame, before `rotate`:
        // folded into `rotate` here, so everything after sees plain turns.
        let mut pose = pose.clone();
        for (b, p) in pose.iter_mut() {
            if p.twist == 0.0 {
                continue;
            }
            if !p.twist.is_finite() {
                return Err(Error(format!("{path}: pose {name:?}: {b:?}: twist must be a finite number")));
            }
            let bone = bones.iter().find(|x| &x.name == b).ok_or_else(|| Error(format!("{path}: pose {name:?}: unknown bone {b:?}")))?;
            let along = bone.tail - bone.head;
            if along.length() < 1e-6 {
                return Err(Error(format!("{path}: pose {name:?}: {b:?}: twist needs a tail away from the head")));
            }
            let axis = (bone.rest.inverse() * along).normalize();
            p.rotate = to_degrees(euler_quat(p.rotate) * Quat::from_axis_angle(axis, p.twist.to_radians()));
            p.twist = 0.0;
        }
        let pose = &pose;
        if pose.values().all(|p| p.reach.is_none() && p.chain.is_none() && p.pole.is_none()) {
            out.insert(name.clone(), pose.clone());
            continue;
        }
        let index = |b: &str| bones.iter().position(|x| x.name == b);
        let mut rot = vec![Quat::IDENTITY; bones.len()];
        let mut mov = vec![Vec3::ZERO; bones.len()];
        for (b, p) in pose {
            let i = index(b).ok_or_else(|| Error(format!("{path}: pose {name:?}: unknown bone {b:?}")))?;
            rot[i] = euler_quat(p.rotate);
            mov[i] = p.translate.into();
        }
        // The reaches, parents first, so a reach lower down sees the body already
        // moved.
        let mut reaches = Vec::new();
        for (e, bone) in bones.iter().enumerate() {
            let Some(p) = pose.get(&bone.name) else { continue };
            let Some(reach) = &p.reach else {
                if p.chain.is_some() || p.pole.is_some() {
                    return Err(Error(format!("{path}: pose {name:?}: {:?}: chain and pole go with reach", bone.name)));
                }
                continue;
            };
            let n = p.chain.map_or(DEFAULT_CHAIN, |c| c as usize);
            if n == 0 {
                return Err(Error(format!("{path}: pose {name:?}: {:?}: chain must be 1 or more bones", bone.name)));
            }
            let mut chain = vec![e];
            while chain.len() < n {
                match bones[*chain.last().unwrap()].parent {
                    Some(up) => chain.push(up),
                    None => break,
                }
            }
            if chain.len() < n {
                let hint = if chain.len() == 1 { " (a bone with no parent reaches with chain: 1)" } else { "" };
                return Err(Error(format!(
                    "{path}: pose {name:?}: {:?}: chain {n} is longer than the bones above it ({} with it){hint}",
                    bone.name,
                    chain.len()
                )));
            }
            chain.reverse();
            let (target, keep) = match reach {
                Reach::Point(t) => (Vec3::from(*t), false),
                Reach::Keep(_) => (bone.tail, true),
            };
            reaches.push((e, chain, target, p.pole.map(Vec3::from), keep));
        }
        // Reaches that share bones (two arms bending one spine) pull against each
        // other: solve them all a few rounds, so each sees the others' result.
        let shared = reaches.iter().enumerate().any(|(i, a)| reaches[i + 1..].iter().any(|b| a.1.iter().any(|c| b.1.contains(c))));
        let rounds = if shared { 8 } else { 1 };
        let mut round_notes = Vec::new();
        // The turns the pose itself gives (before any reach).
        let given = rot.clone();
        for _ in 0..rounds {
            round_notes.clear();
            for (e, chain, target, pole, keep) in &reaches {
                let what = format!("pose {name:?}: {:?}", bones[*e].name);
                // A kept foot also keeps its turn: the bones below the reaching one
                // turn in the world as at rest, plus their own turn in the pose
                // (the hips tilting does not tip the foot into the floor).
                let below: Vec<(usize, Quat)> = if *keep {
                    bones
                        .iter()
                        .enumerate()
                        .filter(|(_, b)| b.parent == Some(*e))
                        .map(|(c, _)| {
                            let mut only = vec![Quat::IDENTITY; bones.len()];
                            only[c] = given[c];
                            (c, frames(bones, &only, &vec![Vec3::ZERO; bones.len()])[c].to_scale_rotation_translation().1)
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                solve(bones, &mut rot, &mov, chain, *target, *pole, &what, &mut round_notes);
                let w = frames(bones, &rot, &mov);
                for (c, was) in below {
                    let now = w[c].to_scale_rotation_translation().1;
                    rot[c] = (rot[c] * (now.inverse() * was)).normalize();
                }
            }
        }
        notes.append(&mut round_notes);
        // A reach another one moved away from its target, though it can reach it.
        if shared {
            let w = frames(bones, &rot, &mov);
            for (e, chain, target, _, _) in &reaches {
                let total: f32 = chain.iter().map(|&c| bones[c].head.distance(bones[c].tail)).sum();
                let off = tail(bones, &w, *e).distance(*target);
                let noted = notes.iter().any(|n| n.starts_with(&format!("pose {name:?}: {:?}: cannot reach", bones[*e].name)));
                if off > total * 1e-3 && !noted {
                    let others: Vec<&str> = reaches.iter().filter(|o| o.0 != *e && o.1.iter().any(|c| chain.contains(c))).map(|o| bones[o.0].name.as_str()).collect();
                    notes.push(format!(
                        "pose {name:?}: {:?}: misses its target by {:.3}: it shares bones with the reach of {} and they pull against each other; give each a shorter chain so they share none",
                        bones[*e].name,
                        off,
                        others.join(", ")
                    ));
                }
            }
        }
        let mut solved = pose.clone();
        for (i, b) in bones.iter().enumerate() {
            if rot[i] == Quat::IDENTITY && !pose.contains_key(&b.name) {
                continue;
            }
            let e = solved.entry(b.name.clone()).or_default();
            e.rotate = to_degrees(rot[i]);
            e.reach = None;
            e.chain = None;
            e.pole = None;
        }
        out.insert(name.clone(), solved);
    }
    Ok((out, notes))
}

/// Turns the chain's bones (root first) so the last one's tail reaches `target`.
#[allow(clippy::too_many_arguments)]
fn solve(bones: &[RigBone], rot: &mut [Quat], mov: &[Vec3], chain: &[usize], target: Vec3, pole: Option<Vec3>, what: &str, notes: &mut Vec<String>) {
    let w = frames(bones, rot, mov);
    let end = *chain.last().unwrap();
    let mut p: Vec<Vec3> = chain.iter().map(|&c| head(&w[c])).collect();
    p.push(tail(bones, &w, end));
    let len: Vec<f32> = p.windows(2).map(|s| s[0].distance(s[1])).collect();
    let total: f32 = len.iter().sum();
    if total <= 0.0 {
        return;
    }
    let root = p[0];
    let n = len.len();
    let axis = |p: &[Vec3]| (target - p[0]).normalize_or_zero();
    // Which way the middle joints go out from the root-target line: toward the pole.
    let side = |pt: Vec3, ax: Vec3| {
        let d = pt - root;
        d - ax * d.dot(ax)
    };
    // A pole almost on the line from the root to the target barely says which way.
    let mut pole = pole;
    if let Some(q) = pole {
        if n >= 2 && side(q, axis(&p)).length() < total * 0.05 {
            notes.push(format!("{what}: the pole is almost on the line from the chain's root to the target, so it cannot choose a side; the bend keeps its side. Move the pole out to the side the elbow or knee should point"));
            pole = None;
        }
    }
    // A straight chain (along its own line, whatever the target) could bend either
    // way; start it bent toward the pole (or the front, +Z, then down).
    if n >= 2 && root.distance(target) < total * 0.9999 {
        let own = (p[n] - root).normalize_or_zero();
        let straight = p[1..n].iter().all(|&j| side(j, own).length() < total * 1e-3);
        if straight {
            let ax = axis(&p);
            let dir = match pole.map(|q| side(q, ax).normalize_or_zero()) {
                Some(d) if d != Vec3::ZERO => d,
                _ => {
                    let d = [Vec3::Z, Vec3::NEG_Y, Vec3::X].into_iter().map(|v| side(root + v, ax)).find(|d| d.length() > 0.1).unwrap();
                    notes.push(format!(
                        "{what}: the chain was straight, so it bends toward {} by default; give a pole (a point the elbow or knee points at) to choose",
                        if d.normalize().dot(Vec3::Z) > 0.5 { "the front (+Z)" } else { "below" }
                    ));
                    d.normalize()
                }
            };
            for j in p.iter_mut().take(n).skip(1) {
                *j += dir * total * 0.02;
            }
        }
    }
    // With no pole the bend keeps the side it had (a knee bent forward stays
    // forward when the foot moves): the side of the first middle joint from the
    // chain's own root-end line, before solving, is the pole.
    if pole.is_none() && n >= 2 {
        let own = (p[n] - root).normalize_or_zero();
        let s = side(p[1], own);
        if s.length() > total * 1e-4 {
            pole = Some(root + s.normalize() * total);
        }
    }
    // FABRIK.
    if root.distance(target) >= total {
        for k in 0..n {
            p[k + 1] = p[k] + (target - p[k]).normalize_or_zero() * len[k];
        }
    } else {
        for _ in 0..100 {
            p[n] = target;
            for k in (0..n).rev() {
                p[k] = p[k + 1] + (p[k] - p[k + 1]).normalize_or_zero() * len[k];
            }
            p[0] = root;
            for k in 0..n {
                p[k + 1] = p[k] + (p[k + 1] - p[k]).normalize_or_zero() * len[k];
            }
            if p[n].distance(target) < total * 1e-6 {
                break;
            }
        }
    }
    // Turn the middle joints together around the root-end line toward the pole
    // (all by the same angle, so no bone changes length).
    if let (Some(pole), true) = (pole, n >= 2) {
        let ax = (p[n] - root).normalize_or_zero();
        let (a, b) = (side(p[1], ax).normalize_or_zero(), side(pole, ax).normalize_or_zero());
        if a != Vec3::ZERO && b != Vec3::ZERO && ax != Vec3::ZERO {
            let angle = a.cross(b).dot(ax).atan2(a.dot(b));
            let turn = Quat::from_axis_angle(ax, angle);
            for j in p.iter_mut().take(n).skip(1) {
                *j = root + turn * (*j - root);
            }
        }
    }
    // Joint places -> turns, root first (each turn moves the bones below it).
    for (k, &c) in chain.iter().enumerate() {
        let w = frames(bones, rot, mov);
        let h = head(&w[c]);
        let from = if k + 1 < chain.len() { head(&w[chain[k + 1]]) } else { tail(bones, &w, end) } - h;
        let to = p[k + 1] - h;
        if from.length() < 1e-9 || to.length() < 1e-9 {
            continue;
        }
        let q = Quat::from_rotation_arc(from.normalize(), to.normalize());
        let (_, wr, _) = w[c].to_scale_rotation_translation();
        rot[c] = (rot[c] * (wr.inverse() * q * wr)).normalize();
    }
    let w = frames(bones, rot, mov);
    let short = tail(bones, &w, end).distance(target);
    if short > total * 1e-3 {
        notes.push(format!("{what}: cannot reach [{:.3}, {:.3}, {:.3}]; it stops {:.3} short, stretched toward it", target.x, target.y, target.z, short));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Orient, ReachWord};

    fn bone(name: &str, parent: Option<usize>, head: [f32; 3], tail: [f32; 3]) -> RigBone {
        RigBone {
            name: name.into(),
            parent,
            head: head.into(),
            tail: tail.into(),
            parts: vec![],
            rest: Quat::IDENTITY,
            orient: Orient::Object,
            blend: 0.1,
            strength: 1.0,
        }
    }

    fn arm() -> Vec<RigBone> {
        // Shoulder at the origin, the arm straight out along +X.
        vec![bone("body", None, [0.0, -1.0, 0.0], [0.0, 0.0, 0.0]), bone("upper", Some(0), [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]), bone("lower", Some(1), [1.0, 0.0, 0.0], [2.0, 0.0, 0.0])]
    }

    fn reached(bones: &[RigBone], pose: &BTreeMap<String, BonePose>) -> Vec<Mat4> {
        let rot: Vec<Quat> = bones.iter().map(|b| pose.get(&b.name).map_or(Quat::IDENTITY, |p| euler_quat(p.rotate))).collect();
        let mov: Vec<Vec3> = bones.iter().map(|b| pose.get(&b.name).map_or(Vec3::ZERO, |p| p.translate.into())).collect();
        frames(bones, &rot, &mov)
    }

    #[test]
    fn degrees_round_trip() {
        for d in [[10.0, 20.0, 30.0], [-80.0, 45.0, 170.0], [0.0, -60.0, 5.0]] {
            let q = euler_quat(d);
            assert!(euler_quat(to_degrees(q)).angle_between(q) < 1e-3, "{d:?}");
        }
    }

    #[test]
    fn a_twist_turns_around_the_bone_before_its_rotate() {
        // The upper arm lies along +X: lowered 40 degrees around Z, twisted 30
        // around its length (X) first.
        let bones = arm();
        let mut pose = BTreeMap::new();
        pose.insert("upper".to_string(), BonePose { rotate: [0.0, 0.0, -40.0], twist: 30.0, ..Default::default() });
        let (out, _) = resolve(&bones, &BTreeMap::from([("p".to_string(), pose)]), "t").unwrap();
        let p = &out["p"]["upper"];
        assert_eq!(p.twist, 0.0);
        let want = Quat::from_rotation_z((-40.0f32).to_radians()) * Quat::from_rotation_x(30.0f32.to_radians());
        assert!(euler_quat(p.rotate).angle_between(want) < 1e-3, "{:?}", p.rotate);
        // A bone with its own frame (Y along it) twists around its Y.
        let mut b = arm();
        b[1].rest = crate::rig::bone_rest(Vec3::ZERO, Vec3::X, 0.0);
        b[1].orient = Orient::Bone;
        let mut pose = BTreeMap::new();
        pose.insert("upper".to_string(), BonePose { twist: 90.0, ..Default::default() });
        let (out, _) = resolve(&b, &BTreeMap::from([("p".to_string(), pose)]), "t").unwrap();
        assert!(euler_quat(out["p"]["upper"].rotate).angle_between(Quat::from_rotation_y(90.0f32.to_radians())) < 1e-3, "{:?}", out["p"]["upper"].rotate);
    }

    #[test]
    fn hand_reaches_with_the_elbow_toward_the_pole() {
        let bones = arm();
        let target = Vec3::new(1.2, 0.8, 0.0);
        let mut pose = BTreeMap::new();
        pose.insert("lower".to_string(), BonePose { reach: Some(Reach::Point(target.into())), pole: Some([0.5, 0.0, -1.0]), ..Default::default() });
        let poses = BTreeMap::from([("reach".to_string(), pose)]);
        let (out, notes) = resolve(&bones, &poses, "t").unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        let w = reached(&bones, &out["reach"]);
        assert!(tail(&bones, &w, 2).distance(target) < 1e-3, "{}", tail(&bones, &w, 2));
        // The elbow went toward -Z (the pole side); the body did not move.
        assert!(head(&w[2]).z < -0.1, "{}", head(&w[2]));
        assert!(head(&w[1]).distance(Vec3::ZERO) < 1e-5);
        assert!(out["reach"].get("body").map_or(true, |p| p.rotate == [0.0; 3]));
    }

    #[test]
    fn out_of_reach_stretches_and_says_so() {
        let bones = arm();
        let mut pose = BTreeMap::new();
        pose.insert("lower".to_string(), BonePose { reach: Some(Reach::Point([0.0, 5.0, 0.0])), ..Default::default() });
        let (out, notes) = resolve(&bones, &BTreeMap::from([("up".to_string(), pose)]), "t").unwrap();
        assert!(notes.iter().any(|n| n.contains("cannot reach")), "{notes:?}");
        let w = reached(&bones, &out["up"]);
        assert!(tail(&bones, &w, 2).distance(Vec3::new(0.0, 2.0, 0.0)) < 1e-3);
    }

    #[test]
    fn a_planted_foot_stays_while_the_hips_go_down() {
        // Hips at y 1, a straight leg down to the floor.
        let bones = vec![bone("hips", None, [0.0, 1.0, 0.0], [0.0, 1.2, 0.0]), bone("thigh", Some(0), [0.0, 1.0, 0.0], [0.0, 0.5, 0.0]), bone("shin", Some(1), [0.0, 0.5, 0.0], [0.0, 0.0, 0.0])];
        let mut pose = BTreeMap::new();
        pose.insert("hips".to_string(), BonePose { translate: [0.0, -0.3, 0.0], ..Default::default() });
        pose.insert("shin".to_string(), BonePose { reach: Some(Reach::Keep(ReachWord::Rest)), ..Default::default() });
        let (out, notes) = resolve(&bones, &BTreeMap::from([("crouch".to_string(), pose)]), "t").unwrap();
        // The knee bent forward by default, and that is noted.
        assert!(notes.iter().any(|n| n.contains("front")), "{notes:?}");
        let w = reached(&bones, &out["crouch"]);
        assert!(tail(&bones, &w, 2).distance(Vec3::ZERO) < 1e-3, "{}", tail(&bones, &w, 2));
        assert!(head(&w[2]).z > 0.1, "knee forward: {}", head(&w[2]));
        assert!((head(&w[0]).y - 0.7).abs() < 1e-5);
    }

    /// A leg: hips at y 1, the knee a little forward (+Z), the foot at the floor,
    /// and a foot bone pointing forward.
    fn leg() -> Vec<RigBone> {
        vec![
            bone("hips", None, [0.0, 1.0, 0.0], [0.0, 1.2, 0.0]),
            bone("thigh", Some(0), [0.0, 1.0, 0.0], [0.0, 0.5, 0.03]),
            bone("shin", Some(1), [0.0, 0.5, 0.03], [0.0, 0.0, 0.0]),
            bone("foot", Some(2), [0.0, 0.0, 0.0], [0.0, 0.0, 0.15]),
        ]
    }

    /// Which side of the hip-foot line the knee is on (along X: + is the front
    /// for a leg in the Y-Z plane, seen from +X... sign only).
    fn knee_side(bones: &[RigBone], w: &[Mat4]) -> f32 {
        let (hip, knee, foot) = (head(&w[1]), head(&w[2]), tail(bones, w, 2));
        (foot - hip).cross(knee - hip).x
    }

    #[test]
    fn a_knee_keeps_bending_forward_when_the_foot_steps_up() {
        let bones = leg();
        let rest = reached(&bones, &BTreeMap::new());
        for target in [[0.0, 0.35, 0.45], [0.0, 0.2, 0.25], [0.0, 0.6, 0.3], [0.0, 0.1, -0.3]] {
            let mut pose = BTreeMap::new();
            pose.insert("shin".to_string(), BonePose { reach: Some(Reach::Point(target)), ..Default::default() });
            let (out, _) = resolve(&bones, &BTreeMap::from([("step".to_string(), pose)]), "t").unwrap();
            let w = reached(&bones, &out["step"]);
            assert!(tail(&bones, &w, 2).distance(target.into()) < 1e-3);
            assert!(knee_side(&bones, &w).signum() == knee_side(&bones, &rest).signum(), "knee flipped for {target:?}: {}", head(&w[2]));
        }
        // The hips tilted forward a lot, the foot kept: still forward.
        let mut pose = BTreeMap::new();
        pose.insert("hips".to_string(), BonePose { rotate: [40.0, 0.0, 0.0], translate: [0.0, -0.25, 0.1], ..Default::default() });
        pose.insert("shin".to_string(), BonePose { reach: Some(Reach::Keep(ReachWord::Rest)), ..Default::default() });
        let (out, _) = resolve(&bones, &BTreeMap::from([("deep".to_string(), pose)]), "t").unwrap();
        let w = reached(&bones, &out["deep"]);
        assert!(knee_side(&bones, &w).signum() == knee_side(&bones, &rest).signum(), "knee flipped: {}", head(&w[2]));
        // And the kept foot stays flat: it points where it did at rest.
        let dir = (tail(&bones, &w, 3) - head(&w[3])).normalize();
        assert!(dir.distance(Vec3::Z) < 1e-3, "foot turned to {dir}");
    }

    #[test]
    fn two_reaches_sharing_bones_are_solved_together_or_named() {
        // A spine with two arms; both arms reach with chain 3 (through the spine).
        let bones = vec![
            bone("spine", None, [0.0, 0.0, 0.0], [0.0, 0.5, 0.0]),
            bone("upper_l", Some(0), [0.0, 0.5, 0.0], [0.3, 0.5, 0.0]),
            bone("lower_l", Some(1), [0.3, 0.5, 0.0], [0.6, 0.5, 0.0]),
            bone("upper_r", Some(0), [0.0, 0.5, 0.0], [-0.3, 0.5, 0.0]),
            bone("lower_r", Some(3), [-0.3, 0.5, 0.0], [-0.6, 0.5, 0.0]),
        ];
        let mut pose = BTreeMap::new();
        let (tl, tr) = ([0.5, 0.3, 0.2], [-0.4, 0.6, 0.3]);
        pose.insert("lower_l".to_string(), BonePose { reach: Some(Reach::Point(tl)), chain: Some(3), ..Default::default() });
        pose.insert("lower_r".to_string(), BonePose { reach: Some(Reach::Point(tr)), chain: Some(3), ..Default::default() });
        let (out, notes) = resolve(&bones, &BTreeMap::from([("both".to_string(), pose)]), "t").unwrap();
        let w = reached(&bones, &out["both"]);
        for (e, t, name) in [(2, tl, "lower_l"), (4, tr, "lower_r")] {
            let off = tail(&bones, &w, e).distance(t.into());
            assert!(off < 1e-3 || notes.iter().any(|n| n.contains(name) && n.contains("pull against")), "{name} off by {off}: {notes:?}");
        }
    }

    #[test]
    fn a_straight_arm_reaching_sideways_is_noted_and_a_pole_on_the_line_too() {
        let bones = arm();
        let mut pose = BTreeMap::new();
        pose.insert("lower".to_string(), BonePose { reach: Some(Reach::Point([0.5, 1.0, 0.5])), ..Default::default() });
        let (_, notes) = resolve(&bones, &BTreeMap::from([("side".to_string(), pose)]), "t").unwrap();
        assert!(notes.iter().any(|n| n.contains("was straight")), "{notes:?}");
        let mut pose = BTreeMap::new();
        pose.insert("lower".to_string(), BonePose { reach: Some(Reach::Point([1.0, 1.0, 0.0])), pole: Some([0.5, 0.5, 0.0]), ..Default::default() });
        let (_, notes) = resolve(&bones, &BTreeMap::from([("pole".to_string(), pose)]), "t").unwrap();
        assert!(notes.iter().any(|n| n.contains("almost on the line")), "{notes:?}");
    }

    #[test]
    fn chain_too_long_is_an_error() {
        let bones = arm();
        let mut pose = BTreeMap::new();
        pose.insert("lower".to_string(), BonePose { reach: Some(Reach::Point([1.0, 1.0, 0.0])), chain: Some(4), ..Default::default() });
        let e = resolve(&bones, &BTreeMap::from([("x".to_string(), pose)]), "t").err().unwrap().to_string();
        assert!(e.contains("chain 4"), "{e}");
    }
}
