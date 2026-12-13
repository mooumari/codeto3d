//! Settle: an object falls, then tips over until it rests steadily. No physics
//! run: at each rest it checks whether its middle (center of weight) is over what
//! holds it up (the outline of its contact points seen from above); if not, it
//! tips a little around the nearest contact toward where its weight hangs, and
//! falls again. A box on its corner falls onto a face, a plank leans on a wall.
//! The same scene always settles the same way.

use glam::{Mat4, Quat, Vec2, Vec3};

use crate::check::default_tol;
use crate::place::Targets;
use crate::sdf::Sdf;
use crate::spatial::{self, Body};
use crate::{Error, Result};

/// The biggest tip at a time (radians), and the smallest worth trying.
const STEP: f32 = 8.0 * std::f32::consts::PI / 180.0;
const LEAST: f32 = 0.2 * std::f32::consts::PI / 180.0;
/// The small tip that tells a balance from a rest.
const NUDGE: f32 = 6.0 * std::f32::consts::PI / 180.0;
/// The biggest tip at a time once tips keep working (a ball rolling down a ramp,
/// a box tumbling); one that would go too far dips into something and is cut.
const ROLL: f32 = 24.0 * std::f32::consts::PI / 180.0;
/// What holds it up pushes up at least this much (the up part of the surface's
/// direction there): a wall or the side of a ball at the same height does not.
const UP: f32 = 0.15;
/// Held up only by surfaces steeper than this (the up part of their direction;
/// about 37 degrees): too steep to grip, it slides down them (off the side of a
/// ball, off the edge of a ramp) instead of tipping.
const GRIP: f32 = 0.8;
/// Most nudges in all (a ball nudged along a floor goes nowhere).
const NUDGES: usize = 16;
/// Most rests (fall, look, tip) before stopping where it is.
const ROUNDS: usize = 80;

/// How it settled: the world change to apply (after its earlier moves), how far it
/// tipped in all (degrees), and whether it came to rest (false: still tipping
/// after the most rounds, e.g. a ball rolling down a long slope).
pub(crate) struct Settled {
    pub change: Mat4,
    pub tipped: f32,
    pub rested: bool,
    /// It stopped held only from the sides (wedged), nothing under it.
    pub wedged: bool,
}

/// Settles an object on `targets` (which include the ground). `shape(change)` is
/// the object's world shape after a world change (a turn and a move); its earlier
/// moves `d` are not applied yet.
pub(crate) fn settle(path: &str, shape: &dyn Fn(Mat4) -> Result<Sdf>, d: Vec3, voxel: f32, targets: &Targets) -> Result<Settled> {
    let b0 = Body::new(path.to_string(), path.to_string(), None, &shape(Mat4::from_translation(d))?, voxel);
    if b0.bounds.is_empty() {
        return Err(Error(format!("{path}: settle: it has no shape")));
    }
    let size = b0.bounds.size().max_element();
    let (_, c) = spatial::surface_and_middle(&b0, (size / 24.0).max(voxel * 0.5));
    let tol = 0.5 * default_tol(voxel);
    // Touching what holds it up, for the outline: within this of both surfaces,
    // found in boxes about `leaf` wide.
    let band = 0.5 * tol;
    let leaf = (size / 48.0).max(tol);
    // Close enough to over the outline: a ball on a floor.
    let margin = 2.0 * tol;
    // A tip may dip into something by this much (the fall then lifts it out);
    // more, and the tip is too big (it went past lying flat).
    let dip = 4.0 * tol;
    // Turned by `r` around its middle (after its earlier moves).
    let turn = |r: Quat| Mat4::from_translation(c) * Mat4::from_quat(r) * Mat4::from_translation(-c);
    let body_of = |r: Quat| -> Result<Body> {
        if r == Quat::IDENTITY {
            return Ok(b0.clone());
        }
        Ok(Body::new(path.to_string(), path.to_string(), None, &shape(turn(r) * Mat4::from_translation(d))?, voxel))
    };
    let (mut r, mut o) = (Quat::IDENTITY, Vec3::ZERO);
    let mut body = b0.clone();
    let mut step = STEP;
    let mut rested = false;
    let mut wedged = false;
    // The smallest tip worth trying: finer for big things (a 1 m plank tipped
    // 0.2 degrees moves 3.5 mm at its top).
    let least = LEAST.min(0.25 * tol / size);
    let mut last_axis = Vec3::ZERO;
    // The targets near it (where it is moved by `o`).
    let near_it = |body: &Body, o: Vec3| -> Vec<usize> {
        let b = body.bounds;
        let here = crate::bounds::Aabb::new(b.min + o, b.max + o).expand(band);
        crate::kept_steps::note(here);
        (0..targets.bodies.len())
            .filter(|&i| {
                let (tb, ts) = &targets.bodies[i];
                let tbb = crate::bounds::Aabb::new(tb.bounds.min + *ts, tb.bounds.max + *ts);
                !tbb.is_empty() && !tbb.intersect(&here).is_empty()
            })
            .collect()
    };
    // Where it touches: what holds it up (the surface there faces up enough), and
    // whether anything touches it at all.
    let contacts_of = |body: &Body, o: Vec3| -> (Vec<Vec3>, Vec<Vec3>, Vec3) {
        let mut contacts = Vec::new();
        let mut normals = Vec::new();
        // Which way the side touches push it (sideways).
        let mut side = Vec3::ZERO;
        for i in near_it(body, o) {
            let (tb, ts) = &targets.bodies[i];
            let mut found = spatial::contact_points(tb, body, o - *ts, band, leaf, 40_000);
            // Seen from above, one point per spot is enough.
            let key = |p: &Vec3| ((p.x / leaf).floor() as i64, (p.z / leaf).floor() as i64);
            found.sort_by_key(key);
            found.dedup_by_key(|p| key(p));
            if found.is_empty() {
                // Touching, but between the boxes: the closest points.
                let g = spatial::gap(tb, body, o - *ts, tol);
                if g.upper <= band && g.point_b.is_finite() {
                    found.push(g.point_b);
                }
            }
            let h = tol;
            let probes: Vec<Vec3> = found.iter().flat_map(|&p| [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z].map(|a| p + a * h)).collect();
            // Which way the touch pushes: between the two surfaces' directions there
            // (a face on a face: the same; an edge or corner against a face: that
            // face's own direction wins, since the edge's is in between).
            let f = spatial::field_at(tb, Vec3::ZERO, &probes);
            let g = spatial::field_at(body, o - *ts, &probes);
            let grad = |v: &[f32]| Vec3::new(v[0] - v[1], v[2] - v[3], v[4] - v[5]).normalize_or_zero();
            for (k, p) in found.iter().enumerate() {
                let n = (grad(&f[k * 6..k * 6 + 6]) - grad(&g[k * 6..k * 6 + 6])).normalize_or_zero();
                if n.y > UP {
                    contacts.push(*p + *ts);
                    normals.push(n);
                } else {
                    side += Vec3::new(n.x, 0.0, n.z).normalize_or_zero();
                }
            }
        }
        (contacts, normals, side)
    };
    // The gap left to what is nearest, measured finely (at most the real gap plus
    // a quarter of a tolerance).
    let gap_left = |body: &Body, o: Vec3| -> f32 {
        near_it(body, o).into_iter().map(|i| spatial::gap(&targets.bodies[i].0, body, o - targets.bodies[i].1, tol * 0.25).upper).fold(f32::INFINITY, f32::min)
    };
    let height = |_: &Body, o: Vec3| -> f32 { c.y + o.y };
    // Out of anything it is in (upward), then down onto what is below.
    let fall = |body: &Body, o: &mut Vec3| -> Result<()> {
        for _ in 0..8 {
            let up = targets.back_out(body, *o, Vec3::Y);
            if up <= 0.0 {
                break;
            }
            o.y += up;
        }
        let reach = body.bounds.min.y + o.y + voxel + 1.0;
        match targets.slide(body, *o, -Vec3::Y, reach) {
            Some(s) => o.y -= s,
            None => return Err(Error(format!("{path}: settle: found nothing under it, not even the ground"))),
        }
        // The fall stops within about half a tolerance; close what is left (never
        // more than the straight-line gap, so it cannot go into anything).
        let g = gap_left(body, *o);
        if g.is_finite() && g > 0.3 * tol {
            o.y -= g - 0.25 * tol;
        }
        Ok(())
    };
    let mut nudges = 0;
    for round in 0..=ROUNDS {
        fall(&body, &mut o)?;
        if round == ROUNDS {
            break;
        }
        let (contacts, normals, side) = contacts_of(&body, o);
        let com = c + o;
        let Some((dist, near)) = outline_distance(&contacts, Vec2::new(com.x, com.z)) else {
            // Nothing pushes it up, yet it cannot fall: held from the sides. Pushed
            // one way (a ball against the side of another): it slips off that way.
            // Pushed from both sides alike: wedged.
            let away = side.normalize_or_zero();
            if side.length() > 0.5 {
                let mut no = o + away * (2.0 * tol).max(0.01 * size);
                if !targets.overlaps_any(&body, no) {
                    std::mem::swap(&mut o, &mut no);
                    continue;
                }
            }
            rested = true;
            wedged = side != Vec3::ZERO || contacts.is_empty();
            break;
        };
        if dist <= margin {
            // Over what holds it up. Well inside: it rests. Near the edge of a small
            // or thin outline (on an edge, a point, a round bottom): a small roll
            // around where it touches, under its middle, may show it was only
            // balanced. A nudge is taken when its middle then hangs past what holds
            // it up (an edge, a point), or it ends clearly lower (a round bottom, a
            // ball on a ball).
            if -dist > 0.15 * size || nudges >= NUDGES {
                rested = true;
                break;
            }
            let h0 = height(&body, o);
            let pivot = contacts
                .iter()
                .copied()
                .min_by(|a, b| Vec2::new(a.x - com.x, a.z - com.z).length().total_cmp(&Vec2::new(b.x - com.x, b.z - com.z).length()))
                .unwrap_or(com);
            let mut best: Option<(f32, Quat, Vec3, Body)> = None;
            for way in [Vec3::X, Vec3::Z, -Vec3::X, -Vec3::Z] {
                let q = Quat::from_axis_angle(Vec3::Y.cross(way), NUDGE);
                let nr = q * r;
                let nb = body_of(nr)?;
                let mut no = q * (c + o - pivot) + pivot - c + Vec3::Y * dip;
                if targets.overlaps_any(&nb, no) {
                    continue;
                }
                fall(&nb, &mut no)?;
                let drop = h0 - height(&nb, no);
                // (Its top moved toward `way`; hanging back the other way, it would
                // just tip back.)
                let hangs = {
                    let m = Vec2::new(c.x + no.x, c.z + no.z);
                    outline_distance(&contacts_of(&nb, no).0, m).is_some_and(|(d, n)| d > margin && (m - n).dot(Vec2::new(way.x, way.z)) > 0.0)
                };
                let score = if hangs { f32::INFINITY } else { drop };
                if best.as_ref().is_none_or(|b| score > b.0) {
                    best = Some((score, nr, no, nb));
                }
            }
            match best {
                Some((score, nr, no, nb)) if score > (0.1 * tol).max(size * 1e-4) => {
                    nudges += 1;
                    r = nr;
                    o = no;
                    body = nb;
                    last_axis = Vec3::ZERO;
                    continue;
                }
                _ => {
                    rested = true;
                    break;
                }
            }
        }
        // Tip around the nearest point of the outline, toward where the weight hangs.
        let k = (0..contacts.len())
            .min_by(|&a, &b| Vec2::new(contacts[a].x, contacts[a].z).distance(near).total_cmp(&Vec2::new(contacts[b].x, contacts[b].z).distance(near)));
        let q = Vec3::new(near.x, k.map_or(com.y, |k| contacts[k].y), near.y);
        // Held there by a surface too steep to grip: it slides down it.
        if let Some(n) = k.map(|k| normals[k]).filter(|n| n.y < GRIP) {
            // (Off the surface by a hair first: sliding along a surface it touches
            // cannot be proven clear.)
            let down = (n * n.y - Vec3::Y).normalize_or_zero();
            let reach = 0.1 * size;
            let off = o + n * (0.5 * tol);
            let go = targets.slide(&body, off, down, reach).map_or(reach, |s| s.min(reach));
            if go > tol {
                o = off + down * go;
                continue;
            }
        }
        let out = Vec3::new(com.x - q.x, 0.0, com.z - q.z).normalize();
        let axis = Vec3::Y.cross(out).normalize();
        // Tipping back the way it came: it went past the resting turn; go finer.
        let back = axis.dot(last_axis) < -0.5;
        if back {
            step *= 0.5;
        }
        last_axis = axis;
        loop {
            let r2 = Quat::from_axis_angle(axis, step);
            let (nr, no) = (r2 * r, r2 * (c + o - q) + q - c);
            let nb = body_of(nr)?;
            // Clear once lifted by `dip`: the tip is taken, from there (so the fall
            // need not measure how deep it went).
            let lifted = no + Vec3::Y * dip;
            let ok = !targets.overlaps_any(&nb, lifted);
            if ok {
                r = nr;
                o = lifted;
                body = nb;
                if !back {
                    step = (step * 2.0).min(ROLL);
                }
                break;
            }
            step *= 0.5;
            if step < least {
                break;
            }
        }
        if step < least {
            // Cannot tip any further (wedged): it rests here.
            rested = true;
            break;
        }
    }
    let change = Mat4::from_translation(o) * turn(r);
    // How far it turned in the end (not counting tips it took back).
    let tipped = (2.0 * r.w.abs().min(1.0).acos()).to_degrees();
    Ok(Settled { change, tipped, rested, wedged })
}

/// How far `p` is outside the outline (convex hull, seen from above) of `points`
/// (below 0: how far inside, from its nearest side), and the nearest point of the
/// outline's edge. None without points.
fn outline_distance(points: &[Vec3], p: Vec2) -> Option<(f32, Vec2)> {
    let mut v: Vec<Vec2> = points.iter().map(|q| Vec2::new(q.x, q.z)).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    v.dedup_by(|a, b| a.distance(*b) < 1e-7);
    let cross = |o: Vec2, a: Vec2, b: Vec2| (a - o).perp_dot(b - o);
    // Monotone chain.
    let mut hull: Vec<Vec2> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let it: Box<dyn Iterator<Item = &Vec2>> = if pass == 0 { Box::new(v.iter()) } else { Box::new(v.iter().rev()) };
        for &q in it {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0.0 {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    if hull.is_empty() {
        hull.push(v[0]);
    }
    let inside = hull.len() >= 3 && (0..hull.len()).all(|i| cross(hull[i], hull[(i + 1) % hull.len()], p) >= 0.0);
    let mut best = (f32::INFINITY, hull[0]);
    for i in 0..hull.len() {
        let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
        let ab = b - a;
        let t = if ab.length_squared() > 0.0 { ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
        let x = a + ab * t;
        let dd = x.distance(p);
        if dd < best.0 {
            best = (dd, x);
        }
    }
    Some(if inside { (-best.0, best.1) } else { best })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_inside_outside_and_on_a_line() {
        let sq: Vec<Vec3> = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.5, 0.5)].iter().map(|&(x, z)| Vec3::new(x, 0.0, z)).collect();
        assert!((outline_distance(&sq, Vec2::new(0.3, 0.6)).unwrap().0 + 0.3).abs() < 1e-6);
        let (d, n) = outline_distance(&sq, Vec2::new(1.5, 0.5)).unwrap();
        assert!((d - 0.5).abs() < 1e-6 && (n - Vec2::new(1.0, 0.5)).length() < 1e-6);
        let line: Vec<Vec3> = [(0.0, 0.0), (1.0, 0.0), (0.5, 0.0)].iter().map(|&(x, z)| Vec3::new(x, 0.0, z)).collect();
        let (d, n) = outline_distance(&line, Vec2::new(0.5, 0.2)).unwrap();
        assert!((d - 0.2).abs() < 1e-6 && (n - Vec2::new(0.5, 0.0)).length() < 1e-6);
        let one = [Vec3::new(2.0, 0.0, 2.0)];
        assert!((outline_distance(&one, Vec2::new(2.0, 2.0)).unwrap().0).abs() < 1e-6);
    }
}
