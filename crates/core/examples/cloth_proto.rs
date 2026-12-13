//! Research prototype (not part of the library): a cloth falling onto things.
//!
//! A grid of beads joined by constraints (like the ropes, but a sheet), falling
//! under gravity onto the first object of a scene built by the normal pipeline,
//! kept out of it with that object's own distance field. Solved with XPBD (small
//! steps; each constraint has a softness, so the look does not change with the
//! number of steps). Prints how much the cloth stretched, how much of it ended
//! inside things or itself and how long it took, and draws a picture.
//!
//! cargo run --release -p codeto3d-core --example cloth_proto -- out.png [key=value ...]
//!
//!   scene=file.json   what the cloth falls on (its first object; default a table)
//!   w=1.6 d=1.6       cloth size in meters (x and z)
//!   x=0 z=0 height=0.9  where its middle starts
//!   spacing=0.033     bead spacing in meters (the bead count follows from it)
//!   sub=16 iters=2    small steps per frame (1/60 s), constraint rounds per step
//!   seconds=4         how long it falls
//!   bend=1e-3         bending softness (bigger: floppier); stretch=0 shear=1e-7
//!   friction=0.4      how much it grips what it lies on
//!   grip=0            extra share of sliding stopped where it touches a thin rail
//!                     or pole (on top of friction there)
//!   pin=none|back|corners   hold the back edge (a curtain) or its two back corners
//!   spread=0.5        a bead pushed by a thin thing (a pole's tip) moves its
//!                     neighbours by this share of the push too
//!   pullk=1           how much the springs' pull into a touched thing counts as
//!                     pressing on it (research knob; 0 = only the push)
//!   thick=0.004       half the cloth's thickness
//!   air=6             air drag: how much of its speed the cloth loses per second
//!                     (without it a hanging curtain swings for ever)
//!   (CLOTH_DEBUG=1 prints the cloth's height every quarter second)
//!
//! Besides the cloth's points (beads, edge middles, square centers) staying out of
//! the object, the object's own surface points push away cloth squares, so poles
//! and bars thinner than the bead spacing catch it.

use codeto3d_core as core;
use core::render::{RenderOptions, Source, View, WorldMesh};
use glam::Vec3;
use std::collections::HashMap;
use std::time::Instant;

const TABLE: &str = r##"{"version":2,"objects":[{"name":"table","material":{"color":"#8a5a3c"},"shape":{"op":"union","children":[
  {"op":"transform","translate":[0,0.73,0],"child":{"op":"box","size":[1.2,0.04,0.8],"round":0.01}},
  {"op":"transform","translate":[0.55,0.355,0.35],"child":{"op":"box","size":[0.05,0.71,0.05]}},
  {"op":"transform","translate":[-0.55,0.355,0.35],"child":{"op":"box","size":[0.05,0.71,0.05]}},
  {"op":"transform","translate":[0.55,0.355,-0.35],"child":{"op":"box","size":[0.05,0.71,0.05]}},
  {"op":"transform","translate":[-0.55,0.355,-0.35],"child":{"op":"box","size":[0.05,0.71,0.05]}}]}}]}"##;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = args.get(1).cloned().unwrap_or_else(|| "cloth.png".into());
    let opt: HashMap<String, String> = args.iter().skip(2).filter_map(|a| a.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let num = |k: &str, d: f32| opt.get(k).and_then(|v| v.parse::<f32>().ok()).unwrap_or(d);

    let json = opt.get("scene").map(|p| std::fs::read_to_string(p).unwrap()).unwrap_or_else(|| TABLE.to_string());
    let scene = core::parse_scene(&json).unwrap();
    let mats = core::Materials::from_scene(&scene).unwrap();
    let table = core::build_objects(&scene, &mats).unwrap().remove(0);
    let field = table.field.clone();

    let (w, dpt) = (num("w", 1.6), num("d", 1.6));
    let spacing = num("spacing", 0.033);
    let (nx, nz) = (((w / spacing).round() as usize + 1).max(2), ((dpt / spacing).round() as usize + 1).max(2));
    let (sx, sz) = (w / (nx - 1) as f32, dpt / (nz - 1) as f32);
    let thick = num("thick", 0.004);
    let idx = |i: usize, j: usize| j * nx + i;
    let n = nx * nz;
    let (cx, cz, start) = (num("x", 0.0), num("z", 0.0), num("height", 0.9));
    let mut p: Vec<Vec3> = (0..n).map(|k| Vec3::new(cx + (k % nx) as f32 * sx - w / 2.0, start, cz + (k / nx) as f32 * sz - dpt / 2.0)).collect();
    let mut prev = p.clone();
    // Inverse mass: 0 holds a bead in place.
    let pin = opt.get("pin").map(String::as_str).unwrap_or("none");
    let inv: Vec<f32> = (0..n)
        .map(|k| {
            let (i, j) = (k % nx, k / nx);
            let held = match pin {
                "back" => j == 0,
                "corners" => j == 0 && (i == 0 || i == nx - 1),
                _ => false,
            };
            if held { 0.0 } else { 1.0 }
        })
        .collect();
    // Constraints: (a, b, rest length, softness). Along the weave, across it
    // (shear) and two apart (bending).
    let (stretch, shear, bend) = (num("stretch", 0.0), num("shear", 1e-7), num("bend", 1e-3));
    let mut cons: Vec<(usize, usize, f32, f32)> = Vec::new();
    let mut weave = Vec::new();
    let diag = (sx * sx + sz * sz).sqrt();
    for j in 0..nz {
        for i in 0..nx {
            let a = idx(i, j);
            if i + 1 < nx {
                weave.push(cons.len());
                cons.push((a, idx(i + 1, j), sx, stretch));
            }
            if j + 1 < nz {
                weave.push(cons.len());
                cons.push((a, idx(i, j + 1), sz, stretch));
            }
            if i + 1 < nx && j + 1 < nz {
                cons.push((a, idx(i + 1, j + 1), diag, shear));
                cons.push((idx(i + 1, j), idx(i, j + 1), diag, shear));
            }
            if i + 2 < nx { cons.push((a, idx(i + 2, j), sx * 2.0, bend)); }
            if j + 2 < nz { cons.push((a, idx(i, j + 2), sz * 2.0, bend)); }
        }
    }
    // Extra collision points between beads (edge middles and square centers), so
    // a pole thinner than the bead spacing cannot slip between them: (beads, weight).
    let mut samples: Vec<(Vec<usize>, f32)> = Vec::new();
    for j in 0..nz {
        for i in 0..nx {
            if i + 1 < nx { samples.push((vec![idx(i, j), idx(i + 1, j)], 0.5)); }
            if j + 1 < nz { samples.push((vec![idx(i, j), idx(i, j + 1)], 0.5)); }
            if i + 1 < nx && j + 1 < nz { samples.push((vec![idx(i, j), idx(i + 1, j), idx(i, j + 1), idx(i + 1, j + 1)], 0.25)); }
        }
    }

    let t0 = Instant::now();
    let sub = num("sub", 16.0) as usize;
    let iters = num("iters", 2.0) as usize;
    let dt = 1.0 / 60.0 / sub as f32;
    let g = Vec3::new(0.0, -9.81, 0.0);
    let steps = (num("seconds", 4.0) * 60.0) as usize * sub;
    let mu = num("friction", 0.4);
    let grip = num("grip", 0.0).clamp(0.0, 1.0);
    let spread = num("spread", 0.5).clamp(0.0, 1.0);
    let pullk = num("pullk", 1.0);
    let mut weave_c = vec![false; cons.len()];
    for &c in &weave {
        weave_c[c] = true;
    }
    // Air drag, as a share of the speed kept each small step.
    let keep = (-num("air", 6.0) * dt).exp();
    let mut probe = field.probe();
    let e = 0.001f32;
    let mut lambda = vec![0.0f32; cons.len()];
    // Each bead's constraints and the bead at their other end.
    let mut around: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    for (c, &(a, b, _, _)) in cons.iter().enumerate() {
        around[a].push((c, b));
        around[b].push((c, a));
    }
    // What each bead touches this step: the way out, how far it was pushed, and
    // whether the pull of its springs presses it on (not on the flat floor: a
    // heap lying through itself there would lock its own stretch).
    let mut touch: Vec<Option<(Vec3, f32, bool)>> = vec![None; n];
    fn touch_at(touch: &mut [Option<(Vec3, f32, bool)>], k: usize, nrm: Vec3, depth: f32, pulls: bool) {
        if touch[k].is_none_or(|(_, d, _)| d < depth) {
            touch[k] = Some((nrm, depth, pulls));
        }
    }
    // Where points are inside the object (or under the ground): the way out and how
    // far.
    // (The last value: true on the floor.)
    let mut contact = |pts: &[Vec3]| -> Vec<Option<(Vec3, f32, bool)>> {
        let mut d = vec![0.0f32; pts.len()];
        probe.eval_many(pts, &mut d);
        // Within two thicknesses counts as touching (for friction; pushed out
        // only inside one): cloth lifted off a thick rail for a moment still
        // grips it.
        let near: Vec<usize> = (0..pts.len()).filter(|&k| d[k] < thick * 2.0).collect();
        let mut gp = Vec::with_capacity(near.len() * 6);
        for &k in &near {
            for a in [Vec3::X, Vec3::Y, Vec3::Z] {
                gp.push(pts[k] + a * e);
                gp.push(pts[k] - a * e);
            }
        }
        let mut gd = vec![0.0f32; gp.len()];
        probe.eval_many(&gp, &mut gd);
        let mut outv = vec![None; pts.len()];
        for (m, &k) in near.iter().enumerate() {
            let q = &gd[m * 6..m * 6 + 6];
            let nrm = Vec3::new(q[0] - q[1], q[2] - q[3], q[4] - q[5]).normalize_or_zero();
            outv[k] = Some((nrm, (thick - d[k]).max(0.0), false));
        }
        for k in 0..pts.len() {
            if pts[k].y < thick {
                let push = thick - pts[k].y;
                if outv[k].is_none_or(|(_, d, _)| d < push) {
                    outv[k] = Some((Vec3::Y, push, true));
                }
            }
        }
        outv
    };
    // Push beads out; friction takes back this step's sideways move, at most
    // `mu` times the push. Both grow with the square of the step (a force times
    // the step squared), so the grip does not depend on the number of steps;
    // and a bead whose sideways pull is under `mu` times its push stops dead
    // (moved back, not only slowed: the springs would drag it on again).
    let mut collide = |p: &mut [Vec3], touch: &mut [Option<(Vec3, f32, bool)>]| {
        let hits = contact(p);
        for (k, h) in hits.iter().enumerate() {
            if let (Some((nrm, depth, floor)), true) = (h, inv[k] > 0.0) {
                p[k] += *nrm * *depth;
                touch_at(touch, k, *nrm, *depth, !floor);
            }
        }
        // Points between beads: a push there moves the beads around it.
        let pts: Vec<Vec3> = samples.iter().map(|(b, wgt)| b.iter().map(|&k| p[k]).sum::<Vec3>() * *wgt).collect();
        let hits = contact(&pts);
        for (m, h) in hits.iter().enumerate() {
            if let Some((nrm, depth, floor)) = h {
                for &k in &samples[m].0 {
                    if inv[k] > 0.0 {
                        p[k] += *nrm * *depth;
                        touch_at(touch, k, *nrm, *depth, !floor);
                    }
                }
            }
        }
    };
    // The object's own surface points (its mesh vertices, thinned to about half a
    // bead spacing): each pushes away the cloth squares it would pass through,
    // toward the side they came from. Catches poles and bars thinner than the
    // bead spacing, which the cloth's own points step over.
    // Only where the object is thinner than the bead spacing (a pole, a bar, a
    // wire): elsewhere the cloth's own points keep out well, and a square folding
    // over a thick edge would only confuse which side it is on.
    let obj_pts: Vec<Vec3> = {
        let cell = sx.min(sz) * 0.5;
        let mut seen = std::collections::HashSet::new();
        // Points spread evenly over the surface (a simplified mesh has vertices
        // only at a bar's ends), with the field's normal at each.
        let m = &table.mesh;
        let area: f32 = m.indices.chunks_exact(3).map(|t| {
            let v = [t[0], t[1], t[2]].map(|i| Vec3::from(m.positions[i as usize]));
            (v[1] - v[0]).cross(v[2] - v[0]).length() * 0.5
        }).sum();
        let want = ((area / (cell * cell)) as usize).clamp(1, 400_000);
        let pts: Vec<Vec3> = core::sanity::surface_points(&m.positions, &m.indices, want)
            .into_iter()
            .filter(|q| seen.insert((*q / cell).floor().as_ivec3()))
            .collect();
        let mut gp = Vec::with_capacity(pts.len() * 6);
        for q in &pts {
            for a in [Vec3::X, Vec3::Y, Vec3::Z] {
                gp.push(*q + a * e);
                gp.push(*q - a * e);
            }
        }
        let mut gd = vec![0.0f32; gp.len()];
        field.probe().eval_many(&gp, &mut gd);
        let cand: Vec<(Vec3, Vec3)> = pts
            .iter()
            .zip(gd.chunks_exact(6))
            .map(|(q, g)| (*q, Vec3::new(g[0] - g[1], g[2] - g[3], g[4] - g[5]).normalize_or_zero()))
            .collect();
        let probe_pts: Vec<Vec3> = cand.iter().map(|(q, nn)| *q - *nn * sx.max(sz)).collect();
        let mut dd = vec![0.0f32; probe_pts.len()];
        field.probe().eval_many(&probe_pts, &mut dd);
        cand.iter().zip(&dd).filter(|(_, d)| **d > 0.0).map(|(c, _)| c.0).collect()
    };
    let squares: Vec<[usize; 4]> = (0..nz - 1).flat_map(|j| (0..nx - 1).map(move |i| [idx(i, j), idx(i + 1, j), idx(i + 1, j + 1), idx(i, j + 1)])).collect();
    let push_squares = |p: &mut [Vec3], prev: &mut [Vec3], touch: &mut [Option<(Vec3, f32, bool)>]| {
        if obj_pts.is_empty() {
            return;
        }
        // The biggest push asked of each bead (several points pushing one square
        // must not add up).
        let mut mv_of: HashMap<usize, Vec3> = HashMap::new();
        let cell = sx.max(sz) * 1.5;
        let mut grid: HashMap<glam::IVec3, Vec<usize>> = HashMap::new();
        for (q, sq) in squares.iter().enumerate() {
            let c = sq.iter().map(|&k| p[k]).sum::<Vec3>() * 0.25;
            grid.entry((c / cell).floor().as_ivec3()).or_default().push(q);
        }
        for &o in &obj_pts {
            let c = (o / cell).floor().as_ivec3();
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let Some(list) = grid.get(&(c + glam::IVec3::new(dx, dy, dz))) else { continue };
                        for &q in list {
                            let sq = squares[q];
                            // Each square as its two triangles. The nearest point of
                            // the triangle to the object point (not its plane: where
                            // the cloth folds over a bar the fold itself is nearest,
                            // and must be lifted, not pushed sideways).
                            for tri in [[sq[0], sq[1], sq[2]], [sq[0], sq[2], sq[3]]] {
                                let [a, b, cc] = tri.map(|k| p[k]);
                                let (near, bary) = closest_on_triangle(o, a, b, cc);
                                let nrm = (b - a).cross(cc - a).normalize_or_zero();
                                // Which side the point was on a step ago.
                                let [pa, pb, pc] = tri.map(|k| prev[k]);
                                let pn = (pb - pa).cross(pc - pa).normalize_or_zero();
                                let before = (o - pa).dot(pn);
                                let off = o - near;
                                let dist = off.length();
                                // Through it: now on the other side of the triangle than
                                // a step ago. In its middle that is enough; at an edge only
                                // when the point is mostly in front of or behind it (not off
                                // to the side, past the edge, where the side means little).
                                let inner = bary.iter().all(|&x| x > 0.02);
                                let front = off.dot(nrm).abs() > dist * 0.5;
                                let crossed = (inner || (front && dist < thick * 2.0)) && before * off.dot(nrm) < 0.0;
                                let mv = if crossed {
                                    // Went through the middle: back to its old side.
                                    let sign = if before >= 0.0 { 1.0 } else { -1.0 };
                                    nrm * (-(thick + off.dot(nrm).abs()) * sign)
                                } else if dist < thick && dist > 1e-7 {
                                    -off / dist * (thick - dist)
                                } else {
                                    // Close (bent round a rail, lifted for a moment):
                                    // still touching, for friction.
                                    if dist < thick * 2.0 && dist > 1e-7 {
                                        for (i, &k) in tri.iter().enumerate() {
                                            if bary[i] > 0.25 {
                                                touch_at(touch, k, -off / dist, 0.0, true);
                                            }
                                        }
                                    }
                                    continue;
                                };
                                // Share the move by weight, so the nearest point moves
                                // by exactly `mv`.
                                let s2: f32 = bary.iter().map(|x| x * x).sum();
                                for (i, &k) in tri.iter().enumerate() {
                                    let m = mv * (bary[i] / s2);
                                    let e = mv_of.entry(k).or_insert(Vec3::ZERO);
                                    if m.length_squared() > e.length_squared() {
                                        *e = m;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        // A tip pushes a few beads only, and the springs cannot follow in the
        // same step: the cloth stretched 10 to 88% at a pole's tip. Each bead's
        // neighbours along the weave move by `spread` of its push too (where
        // they move less), as if the tip were a little rounder.
        if spread > 0.0 {
            let own: Vec<(usize, Vec3)> = mv_of.iter().map(|(&k, &m)| (k, m)).collect();
            for (k, m) in own {
                for &(c, o) in &around[k] {
                    if !weave_c[c] {
                        continue;
                    }
                    let mo = m * spread;
                    let e = mv_of.entry(o).or_insert(Vec3::ZERO);
                    if mo.dot(m.normalize_or_zero()) > e.dot(m.normalize_or_zero()) {
                        *e += m.normalize_or_zero() * (mo.length() - e.dot(m.normalize_or_zero()));
                    }
                }
            }
        }
        for (k, mv) in mv_of {
            if inv[k] > 0.0 {
                p[k] += mv;
                touch_at(touch, k, mv.normalize_or_zero(), mv.length(), true);
                // `grip`: an extra share of sliding stopped on a thin rail or
                // pole (0 = only friction).
                if grip > 0.0 {
                    let nrm = mv.normalize_or_zero();
                    let v = p[k] - prev[k];
                    p[k] -= (v - nrm * v.dot(nrm)) * grip;
                }
            }
        }
    };
    for step in 0..steps {
        if std::env::var("CLOTH_DEBUG").is_ok() && step % (sub * 15) == 0 {
            let top = p.iter().map(|q| q.y).fold(f32::MIN, f32::max);
            let low = p.iter().map(|q| q.y).fold(f32::MAX, f32::min);
            let mid = p.iter().sum::<Vec3>() / n as f32;
            eprintln!("t={:.2} top {top:.3} low {low:.3} middle {mid:.3}", step as f32 * dt);
        }
        for k in 0..n {
            if inv[k] == 0.0 {
                continue;
            }
            let v = (p[k] - prev[k]) * keep;
            prev[k] = p[k];
            p[k] += v + g * dt * dt;
        }
        lambda.iter_mut().for_each(|l| *l = 0.0);
        for _ in 0..iters {
            for (c, &(a, b, rest, soft)) in cons.iter().enumerate() {
                let wsum = inv[a] + inv[b];
                if wsum == 0.0 {
                    continue;
                }
                let dl = p[b] - p[a];
                let l = dl.length();
                if l < 1e-9 {
                    continue;
                }
                let alpha = soft / (dt * dt);
                let dlam = (-(l - rest) - alpha * lambda[c]) / (wsum + alpha);
                lambda[c] += dlam;
                let corr = dl / l * dlam;
                p[a] -= corr * inv[a];
                p[b] += corr * inv[b];
            }
        }
        touch.iter_mut().for_each(|t| *t = None);
        collide(&mut p, &mut touch);
        push_squares(&mut p, &mut prev, &mut touch);
        // Friction: this step's sideways move taken back, up to `mu` times how
        // hard the bead presses. Both grow with the square of the step (a force
        // times the step squared), so the grip does not depend on the number of
        // steps, and a bead pulled sideways by less than that stops dead (moved
        // back, not only slowed: the springs would drag it on again). It presses
        // by the push that kept it out, or by the pull of its springs into what
        // it touches, whichever is more: cloth bent over a rail or a table's
        // edge is pressed on by the pull of the sides (so one side may pull
        // about e^(mu * angle) times the other, the rope-round-a-post rule).
        let mut rail = (0usize, 0.0f32, 0.0f32);
        for k in 0..n {
            let Some((nrm, depth, pulls)) = touch[k] else { continue };
            if inv[k] == 0.0 {
                continue;
            }
            // The pulls of the springs along the weave (they carry the weight;
            // bending springs squeezed round a rail push out and would cancel
            // it) added up first, then how much of the total points into the
            // object (a bump on a flat table pulls down one side and up the
            // other: that is no press).
            let pull: f32 = if !pulls {
                0.0
            } else {
                let f: Vec3 = around[k]
                    .iter()
                    .filter(|&&(c, _)| weave_c[c])
                    .map(|&(c, o)| (p[o] - p[k]).normalize_or_zero() * (-lambda[c]))
                    .sum();
                (-f.dot(nrm)).max(0.0)
            };
            let press = depth.max(pull * pullk);
            rail.0 += 1;
            rail.1 += depth;
            rail.2 += pull;
            let v = p[k] - prev[k];
            let side = v - nrm * v.dot(nrm);
            let len = side.length();
            if len > 0.0 {
                p[k] -= side * (mu * press / len).min(1.0);
            }
        }
        if std::env::var("CLOTH_DEBUG").is_ok() && step % (sub * 15) == 0 {
            eprintln!("   touching: {} beads, push {:.2e}, pull {:.2e} (g dt^2 = {:.2e})", rail.0, rail.1, rail.2, 9.81 * dt * dt);
        }
    }
    let took = t0.elapsed().as_secs_f32();

    // How it came out.
    let st: Vec<f32> = weave.iter().map(|&c| {
        let (a, b, rest, _) = cons[c];
        p[a].distance(p[b]) / rest - 1.0
    }).collect();
    let most = st.iter().copied().fold(0.0f32, f32::max);
    if std::env::var("CLOTH_DEBUG").is_ok() {
        let (i, _) = st.iter().enumerate().fold((0, 0.0f32), |a, (i, &x)| if x > a.1 { (i, x) } else { a });
        let (a, b, rest, _) = cons[weave[i]];
        eprintln!("most stretched: beads {a} ({:?}) {b} ({:?}) rest {rest} touch {:?} {:?}", p[a], p[b], touch[a], touch[b]);
    }
    let mean = st.iter().map(|s| s.max(0.0)).sum::<f32>() / st.len().max(1) as f32;
    let mut d = vec![0.0f32; n];
    probe.eval_many(&p, &mut d);
    let inside = d.iter().filter(|&&x| x < 0.0).count();
    let mids: Vec<Vec3> = samples.iter().map(|(b, wgt)| b.iter().map(|&k| p[k]).sum::<Vec3>() * *wgt).collect();
    let mut md = vec![0.0f32; mids.len()];
    probe.eval_many(&mids, &mut md);
    let mids_inside = md.iter().filter(|&&x| x < 0.0).count();
    let low = p.iter().map(|q| q.y).fold(f32::MAX, f32::min);
    // How far the cloth's middle bead slid (a runner creeping off a table).
    let middle = p[idx(nx / 2, nz / 2)] - Vec3::new(cx + (nx / 2) as f32 * sx - w / 2.0, 0.0, cz + (nz / 2) as f32 * sz - dpt / 2.0);
    // The cloth through itself: beads far apart along the cloth but closer than
    // half a spacing in space.
    let mut close = 0;
    {
        let r = sx.min(sz) * 0.5;
        let mut grid: HashMap<glam::IVec3, Vec<usize>> = HashMap::new();
        for (k, q) in p.iter().enumerate() {
            grid.entry((*q / r).floor().as_ivec3()).or_default().push(k);
        }
        for (k, q) in p.iter().enumerate() {
            let c = (*q / r).floor().as_ivec3();
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        for &m in grid.get(&(c + glam::IVec3::new(dx, dy, dz))).map(|v| v.as_slice()).unwrap_or(&[]) {
                            let apart = (k % nx).abs_diff(m % nx).max((k / nx).abs_diff(m / nx));
                            if m > k && apart > 2 && p[m].distance(*q) < r {
                                close += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    // The object through the cloth (a pole's tip poking out): its mesh edges
    // crossing cloth triangles. Cloth lying on a surface keeps its thickness
    // off it, so no edge should cross; the checks above only test the cloth's
    // points against the object, never the object against the cloth.
    let poking = {
        let cell = sx.max(sz) * 1.5;
        let mut grid: HashMap<glam::IVec3, Vec<[usize; 3]>> = HashMap::new();
        for sq in &squares {
            for t in [[sq[0], sq[1], sq[2]], [sq[0], sq[2], sq[3]]] {
                let lo = t.iter().fold(Vec3::splat(f32::MAX), |a, &k| a.min(p[k]));
                let hi = t.iter().fold(Vec3::splat(f32::MIN), |a, &k| a.max(p[k]));
                let (a, b) = ((lo / cell).floor().as_ivec3(), (hi / cell).floor().as_ivec3());
                for x in a.x..=b.x {
                    for y in a.y..=b.y {
                        for z in a.z..=b.z {
                            grid.entry(glam::IVec3::new(x, y, z)).or_default().push(t);
                        }
                    }
                }
            }
        }
        let m = &table.mesh;
        let mut edges = std::collections::HashSet::new();
        for t in m.indices.chunks_exact(3) {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                edges.insert((a.min(b), a.max(b)));
            }
        }
        let mut count = 0;
        for (a, b) in edges {
            let (pa, pb) = (Vec3::from(m.positions[a as usize]), Vec3::from(m.positions[b as usize]));
            // Walk the edge in steps of a cell, checking the triangles there.
            let steps = ((pb - pa).length() / cell).ceil().max(1.0) as usize;
            let mut seen = std::collections::HashSet::new();
            let mut hit = false;
            'walk: for s in 0..=steps {
                let c = ((pa + (pb - pa) * (s as f32 / steps as f32)) / cell).floor().as_ivec3();
                for dz in -1..=1 {
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            for t in grid.get(&(c + glam::IVec3::new(dx, dy, dz))).map(|v| v.as_slice()).unwrap_or(&[]) {
                                if seen.insert(*t) && segment_hits_triangle(pa, pb, p[t[0]], p[t[1]], p[t[2]]) {
                                    hit = true;
                                    break 'walk;
                                }
                            }
                        }
                    }
                }
            }
            count += hit as usize;
        }
        count
    };
    println!(
        "{nx}x{nz} beads ({:.3} m apart), {} constraints, {sub} steps/frame x {iters} rounds: {took:.2} s; stretch most {:.1}%, average {:.2}%; inside: {inside} beads, {mids_inside} points between beads; cloth through itself: {close}; object edges poking through the cloth: {poking}; lowest point {:.3} m; middle bead slid x {:.3} z {:.3}, at height {:.3}",
        sx,
        cons.len(),
        most * 100.0,
        mean * 100.0,
        low,
        middle.x,
        middle.z,
        p[idx(nx / 2, nz / 2)].y
    );

    // A picture: the object and the cloth (both sides of the cloth drawn).
    let mut wm = WorldMesh::default();
    let tm = &table.mesh;
    wm.positions = tm.positions.iter().map(|&q| q.into()).collect();
    wm.normals = tm.normals.iter().map(|&q| q.into()).collect();
    wm.colors = tm.colors.iter().map(|&q| q.into()).collect();
    wm.indices = tm.indices.clone();
    let mut nrm = vec![Vec3::ZERO; n];
    let mut tris = Vec::new();
    for j in 0..nz - 1 {
        for i in 0..nx - 1 {
            let (a, b, c, dd) = (idx(i, j), idx(i + 1, j), idx(i + 1, j + 1), idx(i, j + 1));
            for t in [[a, c, b], [a, dd, c]] {
                let f = (p[t[1]] - p[t[0]]).cross(p[t[2]] - p[t[0]]);
                for &v in &t {
                    nrm[v] += f;
                }
                tris.push(t);
            }
        }
    }
    let cloth = Vec3::new(0.75, 0.08, 0.06);
    for side in [1.0f32, -1.0] {
        let off = wm.positions.len() as u32;
        for k in 0..n {
            wm.positions.push(p[k] + nrm[k].normalize_or_zero() * side * thick);
            wm.normals.push(nrm[k].normalize_or_zero() * side);
            wm.colors.push(cloth);
        }
        for t in &tris {
            let t = if side > 0.0 { [t[0], t[1], t[2]] } else { [t[0], t[2], t[1]] };
            wm.indices.extend(t.iter().map(|&v| off + v as u32));
        }
    }
    let opts = RenderOptions { size: 512, views: vec![View::Iso, View::Front], source: Source::Mesh, ..Default::default() };
    let png = core::render::render_mesh_png(&wm, &opts, None).unwrap();
    std::fs::write(&out, png).unwrap();
    println!("picture: {out}");
}

/// The nearest point of triangle abc to p, and its weights on a, b, c.
fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> (Vec3, [f32; 3]) {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, [1.0, 0.0, 0.0]);
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, [0.0, 1.0, 0.0]);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (a + ab * v, [1.0 - v, v, 0.0]);
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, [0.0, 0.0, 1.0]);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (a + ac * w, [1.0 - w, 0.0, w]);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (b + (c - b) * w, [0.0, 1.0 - w, w]);
    }
    let den = 1.0 / (va + vb + vc);
    let (v, w) = (vb * den, vc * den);
    (a + ab * v + ac * w, [1.0 - v - w, v, w])
}

/// Whether segment pq crosses triangle abc.
fn segment_hits_triangle(p: Vec3, q: Vec3, a: Vec3, b: Vec3, c: Vec3) -> bool {
    let n = (b - a).cross(c - a);
    let (dp, dq) = ((p - a).dot(n), (q - a).dot(n));
    if dp * dq > 0.0 || dp == dq {
        return false;
    }
    let x = p + (q - p) * (dp / (dp - dq));
    let inside = |u: Vec3, v: Vec3| (v - u).cross(x - u).dot(n) >= 0.0;
    inside(a, b) && inside(b, c) && inside(c, a)
}
