//! Cloth: a flat sheet dropped onto the placed scene, lying over what is under it.
//!
//! The sheet is a grid of beads joined by springs (along the weave, across it and
//! two apart, for bending), solved with XPBD in small steps: each spring has a
//! softness, so the look does not change with the number of steps. The beads (and
//! points between them) are kept out of the scene with its distance field; the
//! scene's thin parts (rails, poles, wires thinner than the bead spacing) push the
//! cloth's squares away, so they catch it; the cloth keeps out of itself; and
//! friction holds it where it lies. Then the beads become the object's shape: its
//! triangles made as thick as the cloth (a `sheet`).
//!
//! Runs with ropes and straps, after placing and scattering, in scene order.

use std::collections::HashMap;

use glam::{IVec3, Quat, UVec3, Vec2, Vec3};
use serde_json::{json, Value};

use crate::bounds::Aabb;
use crate::ir::{Cloth, Scene};
use crate::material::Materials;
use crate::mesh::Field;
use crate::prim::closest_on_triangle;
use crate::quadmesh::{FastMap, FastSet};
use crate::spatial::fmt_len;
use crate::{Error, Result};

/// Most beads along a side.
const MOST_BEADS: usize = 100;
/// Small steps per frame (1/60 s) and spring rounds per step.
const SUB: usize = 16;
const ROUNDS: usize = 2;
/// More rounds where the weave is stretched more than `TAUT` (two rings of
/// beads round it): a cloth hanging off a pole's tip, all its weight on a
/// few springs, stretched 42% there (85% a small one, a cone's tip 74%);
/// with these 32%, 23%, 39%, for a tenth more time. (Two more rounds
/// everywhere did as well for half again the time, and gripped rods harder.)
const EXTRA: usize = 4;
const TAUT: f32 = 1.05;
/// Then, where still stretched more than `TIP_TAUT`, turns of a few spring
/// rounds and a push out of the scene (of those beads only): the push out of
/// a sharp rim after the springs pulled the cloth into it stretched a spring
/// there to twice its length (a small cloth on a 6 mm post 80%, a box's top
/// corner 41%; with these 26%, 22%). Rods and table edges grip as before.
/// (From 5% on, a big tablecloth's hanging corners took the turns too, 3.7
/// times the time, and a cloth off the middle of a thin post was pulled off
/// its rim and fell round it.)
const TIP_TURNS: usize = 6;
const TIP_TAUT: f32 = 1.10;
/// Softness of the springs along the weave, across it (shear) and two apart (bending).
const STRETCH: f32 = 0.0;
const SHEAR: f32 = 1e-7;
const BEND: f32 = 3e-4;
/// The spacing `BEND` is for (a tablecloth's default: 1.6 m / 48).
const BEND_SPACING: f32 = 0.033;
/// How often (in frames of 1/60 s) a falling cloth is looked at for being
/// pulled apart, and how stretched a tenth of its weave may be before it is
/// stopped (see `Sim::not_torn`).
const WATCH_FRAMES: usize = 10;
const TORN: f32 = 0.5;
/// Air drag: how much of its speed the cloth loses per second. Without it a
/// hanging curtain swings for ever; with 6 it crept the last few degrees so
/// slowly that after 3 s it still leaned 4 degrees off straight down.
const AIR: f32 = 4.0;
/// A bead pushed by a thin thing (a pole's tip) moves its neighbours along the
/// weave by this share of the push too, as if the tip were a little rounder.
const SPREAD: f32 = 0.5;
/// How much of a bead's press on what it touches lasts to the next step (a
/// hundredth of a second or so: without it towels at 3:1 and 4:1 slip off a
/// rod at friction 0.5; at 0.995 cloth held on a table's edge with 18 cm on
/// top of 50, where real cloth needs 24; at 0.95, a towel 8:1 held at
/// friction 0.5, where real cloth holds up to 4.8:1).
const PRESS_FADE: f32 = 0.8;
/// A bead that held still last step grips this much harder (still friction
/// is higher than sliding friction, for cloth about 1.2 to 1.5 times): with
/// one grip for both, a towel on a rod slipped a hair on each unsteady step
/// and crept off over 16 s.
const STILL: f32 = 1.5;
/// Touching a thing for less than this (seconds) is brushing past it, not
/// being on it (a rag grazing a box's corner on its way down touched it for
/// 0.06 s; a napkin tipping off a ball's edge, 0.11 s).
const BRUSH: f32 = 0.08;

/// What a bead touches this step: the way out, how far it was pushed, and
/// whether the pull of its springs presses it on (not on the flat ground: a heap
/// lying on it would lock its own stretch).
type Touch = Option<(Vec3, f32, bool)>;

fn touch_at(touch: &mut [Touch], k: usize, nrm: Vec3, depth: f32, pulls: bool) {
    if touch[k].is_none_or(|(_, d, _)| d < depth) {
        touch[k] = Some((nrm, depth, pulls));
    }
}

/// Most cells the cloth's surface may cover when meshed (both sides).
const MOST_CELLS: f32 = 4.0e6;

fn mm(x: f32) -> String {
    format!("{} mm", crate::inspect::sig(x * 1000.0))
}

/// A worked-out cloth: its shape (a `sheet` node, world space), a note, its
/// thickness, and its surface (points and triangles, world space, fewer than
/// the shape's where it lies flat) to make its mesh from directly.
pub(crate) struct Made {
    pub shape: Value,
    pub note: String,
    pub thickness: f32,
    pub points: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// The space it went through and could see as it fell (the boxes its
    /// kept check looks at): only something put there could change how it
    /// falls.
    pub went: Aabb,
}

/// The box round boxes `cell` across at `cells`.
fn cells_box(cell: f32, cells: &[[i32; 3]]) -> Aabb {
    let pts = cells.iter().flat_map(|k| {
        let lo = Vec3::new(k[0] as f32, k[1] as f32, k[2] as f32) * cell;
        [lo, lo + Vec3::splat(cell)]
    });
    Aabb::from_points(pts)
}

/// The cloth. Worked out once for what it can touch: the same shapes where
/// it went (and a little round), the same settings and the same program give
/// the same cloth, so it is kept on disk and used again (a change elsewhere in
/// the scene, even close by, or to colors and materials, does not make it fall
/// again).
pub(crate) fn cloth(scene: &Scene, mats: &Materials, c: &Cloth, who: &str, voxel: f32, world: &crate::sdf::Sdf) -> Result<Made> {
    let laps = Laps::default();
    let t = crate::Watch::start();
    let made = simulate(scene, mats, c, who, voxel, world, &laps);
    if std::env::var_os("CODETO3D_TIMES").is_some() {
        // One line a cloth: its name, its time, and the main steps.
        let laps = laps.into_inner().unwrap_or_default();
        let steps: Vec<String> = laps.iter().filter(|(_, s)| *s >= 0.005).map(|(n, s)| format!("{n} {s:.2}")).collect();
        let how = match &made {
            Ok(m) if m.note.contains("kept from then") => " (kept from before)",
            Ok(_) => "",
            Err(_) => " (failed)",
        };
        eprintln!("    cloth {}: {:.2} s{how}{}{}", who.trim_end_matches(": cloth"), t.secs(), if steps.is_empty() { "" } else { ": " }, steps.join(", "));
    }
    made
}

/// A cloth's steps and their seconds (for CODETO3D_TIMES). Passed along, not
/// kept per thread: cloths fall side by side, and a thread waiting on its
/// cloth's work may run part of another's meanwhile.
type Laps = std::sync::Mutex<Vec<(&'static str, f64)>>;

/// `secs` more for step `name`.
fn lap(laps: &Laps, name: &'static str, secs: f64) {
    let Ok(mut l) = laps.lock() else { return };
    match l.iter_mut().find(|(n, _)| *n == name) {
        Some(e) => e.1 += secs,
        None => l.push((name, secs)),
    }
}

/// Where a cloth can go as it falls (a box round where it starts, down to the
/// ground or as far as it falls in its seconds): what its field is made over,
/// and all of the scene it can touch.
pub(crate) fn region(c: &Cloth, has_ground: bool) -> Aabb {
    let [w, d] = c.size;
    let at = Vec3::from(c.at);
    let seconds = c.seconds.unwrap_or(3.0);
    let half = c.thickness.unwrap_or(0.006) * 0.5;
    let reach = w.hypot(d);
    let low = if has_ground && at.y >= 0.0 { -half * 4.0 - 0.01 } else { at.y - reach - 4.9 * seconds * seconds };
    Aabb::new(Vec3::new(at.x - reach, low, at.z - reach), Vec3::new(at.x + reach, at.y + reach * 0.5, at.z + reach))
}

/// Every cloth's settings, and whether its flat sheet starts inside something
/// already there, checked before any of them falls (a mistake in the third
/// cloth was found only after the first two had fallen, minutes later).
/// Cloths that start inside one fallen before them are found when they fall.
/// `world`: the scene's shape (at least round the flat sheets), `voxel` its voxel.
pub(crate) fn check_starts(scene: &Scene, mats: &Materials, cloths: &[(&Cloth, String)], voxel: f32, world: &crate::sdf::Sdf) -> Result<()> {
    let t = crate::Watch::start();
    let out = check_starts_now(scene, mats, cloths, voxel, world);
    if std::env::var_os("CODETO3D_TIMES").is_some() && !cloths.is_empty() {
        eprintln!("    cloth starts checked: {:.2} s", t.secs());
    }
    out
}

fn check_starts_now(scene: &Scene, mats: &Materials, cloths: &[(&Cloth, String)], voxel: f32, world: &crate::sdf::Sdf) -> Result<()> {
    let plans: Vec<Plan> = cloths.iter().map(|(c, who)| plan(c, who, voxel, scene.settings.has_ground())).collect::<Result<_>>()?;
    if plans.is_empty() {
        return Ok(());
    }
    let tape = crate::tape::Tape::compile(world);
    // All of them said at once, not one a run.
    let mut wrong: Vec<String> = Vec::new();
    for (pl, (_, who)) in plans.iter().zip(cloths) {
        let chunks: Vec<&[Vec3]> = pl.start.chunks(512).collect();
        let dist: Vec<f32> = crate::par::par_map_init(&chunks, || crate::tape::Evaluator::new(&tape), |ev, c| {
            let mut d = vec![0.0f32; c.len()];
            ev.eval_many(c, &mut d);
            d
        })
        .concat();
        let half = pl.g.thickness * 0.5;
        // Points next to the held ones may start in what holds them (moved out
        // of it when it falls).
        let holder = in_holder(&pl.start, &pl.inv, &dist, half, pl.g.nx, pl.g.nz);
        let bad = |k: usize| pl.inv[k] > 0.0 && dist[k] < half && !holder[k];
        if let Some(k) = (0..pl.start.len()).filter(|&k| bad(k)).min_by(|&a, &b| dist[a].total_cmp(&dist[b])) {
            let q = pl.start[k];
            wrong.push(starts_inside(who, q, thing_at(scene, mats, q).as_deref()).0);
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(Error(wrong.join("\n")))
    }
}

/// How far along the sheet from a held point the cloth may start inside what
/// holds it (a thick rod, a post), and how far a held point may be moved out
/// of it. More is not a holder but a wall or a beam the sheet was put into: a
/// curtain 15 cm into a side wall, held along its top, was taken for being in
/// its rod down its whole length, and its held edge pushed out sideways
/// bunched it into a wad stretched five times over, for nine minutes.
const HOLDER_DEPTH: f32 = 0.15;

/// The free points that start in what holds the held ones: reached from a held
/// point that is itself inside something, through neighbours on the sheet that
/// all start inside something (`dist` less than `half`), no further than
/// `HOLDER_DEPTH` from a held point that is (as the rows after a curtain's edge
/// still in a thick rod). The sheet is moved out of that, not said to start
/// inside it.
fn in_holder(start: &[Vec3], inv: &[f32], dist: &[f32], half: f32, nx: usize, nz: usize) -> Vec<bool> {
    let mut seen = vec![false; inv.len()];
    let seeds: Vec<usize> = (0..inv.len()).filter(|&k| inv[k] == 0.0 && dist[k] < half).collect();
    let mut todo = seeds.clone();
    for &k in &todo {
        seen[k] = true;
    }
    let near = |k: usize| seeds.iter().any(|&h| start[h].distance(start[k]) <= HOLDER_DEPTH);
    while let Some(k) = todo.pop() {
        let (i, j) = (k % nx, k / nx);
        let mut next = Vec::with_capacity(4);
        if i > 0 { next.push(k - 1) }
        if i + 1 < nx { next.push(k + 1) }
        if j > 0 { next.push(k - nx) }
        if j + 1 < nz { next.push(k + nx) }
        for n in next {
            if !seen[n] && dist[n] < half && near(n) {
                seen[n] = true;
                todo.push(n);
            }
        }
    }
    (0..inv.len()).map(|k| seen[k] && inv[k] > 0.0).collect()
}

/// The middle of the flat sheet (its points' average): where held points
/// inside what holds them go toward, along the sheet. (Toward `at` instead,
/// which for a hanging sheet is the middle of its top edge, slid a held top
/// edge along itself into a bunch.)
fn sheet_middle(start: &[Vec3]) -> Vec3 {
    start.iter().copied().sum::<Vec3>() / start.len().max(1) as f32
}

fn starts_inside(who: &str, q: Vec3, what: Option<&str>) -> Error {
    Error(format!(
        "{who}: the flat sheet starts inside {} at [{:.3}, {:.3}, {:.3}]; start it above what it falls on (at's height is where the flat sheet starts), or clear of it",
        what.unwrap_or("something"),
        q.x,
        q.y,
        q.z
    ))
}

/// The object whose own shape is at `q` (the one it is deepest in), for
/// saying what a cloth starts inside.
fn thing_at(scene: &Scene, mats: &Materials, q: Vec3) -> Option<String> {
    let mut entries = Vec::new();
    crate::place::flatten(&scene.objects, "", &mut Vec::new(), &mut entries);
    let mut best: Option<(f32, String)> = None;
    for e in &entries {
        let o = crate::place::get(&scene.objects, &e.chain);
        if o.shape.is_none() {
            continue;
        }
        let mut ctx = crate::sdf::Ctx::new(&scene.defs, mats);
        let Ok(s) = crate::place::own_sdf(&scene.objects, &e.chain, &e.path, &mut ctx) else { continue };
        let b = crate::bounds::bounds(&s).expand(0.05);
        if b.is_empty() || q.cmplt(b.min).any() || q.cmpgt(b.max).any() {
            continue;
        }
        let d = s.dist(q);
        if d < 0.02 && best.as_ref().is_none_or(|b| d < b.0) {
            best = Some((d, e.path.clone()));
        }
    }
    best.map(|b| b.1)
}

mod cache {
    use super::Made;
    use crate::interval::Interval;
    use crate::ir::Cloth;
    use crate::tape::{IntervalScratch, Tape};
    use glam::Vec3;
    use serde_json::{json, Value};
    use std::hash::{Hash, Hasher};

    /// Kept cloths of the same settings and program (several, each for the
    /// shapes where it went).
    const KEPT: usize = 8;

    /// Where cloths of these settings are kept: none on the web (no disk) or
    /// when CODETO3D_NO_CACHE is set.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn key(c: &Cloth, ground: bool) -> Option<std::path::PathBuf> {
        if std::env::var_os("CODETO3D_NO_CACHE").is_some() {
            return None;
        }
        // The program itself: a new build may work cloth out differently.
        let built = crate::kept::program_hash()?;
        // Paint does not change how it falls.
        let mut c = c.clone();
        c.paint.clear();
        let settings = serde_json::to_string(&c).ok()?;
        let hash = |salt: u8| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            salt.hash(&mut h);
            built.hash(&mut h);
            env!("CARGO_PKG_VERSION").hash(&mut h);
            settings.hash(&mut h);
            ground.hash(&mut h);
            h.finish()
        };
        Some(std::env::temp_dir().join("codeto3d-cloth").join(format!("{:016x}{:016x}.json", hash(1), hash(2))))
    }

    #[cfg(target_arch = "wasm32")]
    pub fn key(_: &Cloth, _: bool) -> Option<std::path::PathBuf> {
        None
    }

    /// The shapes in the boxes `cell` across at `cells`: the program cut down
    /// to each box (what can matter there), or only that nothing is within
    /// `band` of it (nothing a cloth there could touch: how far away does not
    /// change how it falls).
    pub fn print(tape: &Tape, cell: f32, cells: &[[i32; 3]], band: f32) -> u64 {
        let settings = tape.settings_hashes();
        let chunks: Vec<&[[i32; 3]]> = cells.chunks(64).collect();
        let parts = crate::par::par_map_init(&chunks, IntervalScratch::default, |scratch, chunk| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            for k in chunk.iter() {
                let lo = Vec3::new(k[0] as f32, k[1] as f32, k[2] as f32) * cell;
                let hi = lo + Vec3::splat(cell);
                let iv = tape.eval_interval([Interval::new(lo.x, hi.x), Interval::new(lo.y, hi.y), Interval::new(lo.z, hi.z)], scratch);
                k.hash(&mut h);
                if iv.lo > band {
                    0u8.hash(&mut h);
                    continue;
                }
                1u8.hash(&mut h);
                match tape.specialize(&scratch.choices) {
                    Some(t) => t.fingerprint(settings.as_ref(), &mut h),
                    None => tape.fingerprint(settings.as_ref(), &mut h),
                }
            }
            h.finish()
        });
        let mut h = std::collections::hash_map::DefaultHasher::new();
        cell.to_bits().hash(&mut h);
        parts.hash(&mut h);
        h.finish()
    }

    fn entries(path: &std::path::Path) -> Vec<Value> {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v["entries"].as_array().cloned())
            .unwrap_or_default()
    }

    /// A kept cloth whose shapes where it went are the same now.
    pub fn load(path: &std::path::Path, tape: &Tape, band: f32) -> Option<Made> {
        for e in entries(path) {
            let (Some(cell), Ok(cells)) = (e["cell"].as_f64(), serde_json::from_value::<Vec<[i32; 3]>>(e["cells"].clone())) else { continue };
            if e["print"].as_str() != Some(&format!("{:016x}", print(tape, cell as f32, &cells, band))) {
                continue;
            }
            if let Some(mut m) = made(&e["made"]) {
                m.went = super::cells_box(cell as f32, &cells);
                return Some(m);
            }
        }
        None
    }

    fn made(v: &Value) -> Option<Made> {
        let points: Vec<Vec3> = v["points"].as_array()?.iter().map(|p| Some(Vec3::new(p[0].as_f64()? as f32, p[1].as_f64()? as f32, p[2].as_f64()? as f32))).collect::<Option<_>>()?;
        let triangles: Vec<[u32; 3]> = serde_json::from_value(v["triangles"].clone()).ok()?;
        let thickness = v["thickness"].as_f64()? as f32;
        let note = format!("{} (the same as last time: kept from then)", v["note"].as_str()?);
        let shape = v["shape"].clone();
        if shape["op"] != "sheet" {
            return None;
        }
        Some(Made { shape, note, thickness, points, triangles, went: crate::bounds::Aabb::EMPTY })
    }

    pub fn save(path: &std::path::Path, m: &Made, cell: f32, cells: &[[i32; 3]], print: u64) {
        let made = json!({"points": m.points.iter().map(|p| p.to_array()).collect::<Vec<_>>(), "triangles": m.triangles, "thickness": m.thickness, "note": m.note, "shape": m.shape});
        let mut list = vec![json!({"cell": cell, "cells": cells, "print": format!("{print:016x}"), "made": made})];
        list.extend(entries(path).into_iter().take(KEPT - 1));
        let v = json!({ "entries": list });
        // Written whole, then put in place: a reader never sees half a file.
        let Some(dir) = path.parent() else { return };
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        if std::fs::create_dir_all(dir).is_ok() && std::fs::write(&tmp, v.to_string()).is_ok() && std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        // The newest 100 only.
        if let Ok(list) = std::fs::read_dir(dir) {
            let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> =
                list.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
            if files.len() > 100 {
                files.sort();
                for (_, old) in &files[..files.len() - 100] {
                    let _ = std::fs::remove_file(old);
                }
            }
        }
    }
}

/// A cloth's sheet worked out from its settings: its points where they start,
/// which are held (0) or free (1), and the rest.
struct Plan<'s> {
    g: Grid<'s>,
    start: Vec<Vec3>,
    inv: Vec<f32>,
    /// A small move off the flat sheet for each point (empty for none), added
    /// when it falls where it does not put the point inside something.
    ripple: Vec<Vec3>,
}

/// A cloth's own settings checked (nothing of the scene needed): its spacing,
/// thickness, seconds and what is pinned. Run before any placing too, so a
/// mistake shows at once, not after minutes of placing and scattering.
pub(crate) fn settings<'s>(c: &'s Cloth, who: &str) -> Result<(f32, f32, f32, &'s str)> {
    let [w, d] = c.size;
    if !(w > 0.0 && d > 0.0 && w.is_finite() && d.is_finite()) {
        return Err(Error(format!("{who}: size must be two lengths more than 0 (got {:?})", c.size)));
    }
    if !(c.friction >= 0.0 && c.friction <= 2.0) {
        return Err(Error(format!("{who}: friction must be from 0 (slippery) to 2 (more grips no better), usually 0 to 1 (got {})", c.friction)));
    }
    if c.at.iter().any(|v| !v.is_finite()) || !c.turn.is_finite() {
        return Err(Error(format!("{who}: at and turn must be numbers")));
    }
    let long = w.max(d);
    let fewest = long / (MOST_BEADS - 1) as f32;
    let spacing = match c.spacing {
        Some(s) if !(s > 0.0) || !s.is_finite() => return Err(Error(format!("{who}: spacing must be more than 0 (got {s})"))),
        Some(s) if s < fewest * 0.999 => {
            return Err(Error(format!(
                "{who}: spacing {} makes more than {MOST_BEADS} points along the longer side ({}); give at least {} (the longer side / {})",
                mm(s),
                fmt_len(long),
                mm(fewest),
                MOST_BEADS - 1
            )))
        }
        Some(s) => s,
        None => (long / 48.0).max(fewest),
    };
    let thickness = match c.thickness {
        Some(t) if !(t > 0.0) || !t.is_finite() => return Err(Error(format!("{who}: thickness must be more than 0 (got {t})"))),
        Some(t) if t > spacing * 0.75 => {
            return Err(Error(format!(
                "{who}: thickness {} is too much for points {} apart: at most 0.75 of the spacing ({}), or the cloth's own layers could slip between its points; give a larger spacing or a thinner cloth",
                mm(t),
                mm(spacing),
                mm(spacing * 0.75)
            )))
        }
        Some(t) => t,
        None => (spacing * 0.6).min(0.006),
    };
    let seconds = c.seconds.unwrap_or(3.0);
    if !(seconds > 0.0 && seconds <= 30.0) {
        return Err(Error(format!("{who}: seconds must be more than 0 and at most 30 (got {seconds})")));
    }
    let pin = c.pin.as_deref().unwrap_or("none");
    if !matches!(pin, "none" | "back" | "front" | "left" | "right" | "corners") {
        return Err(Error(format!("{who}: pin must be \"back\", \"front\", \"left\", \"right\", \"corners\" or \"none\" (got {pin:?})")));
    }
    if let Some(pw) = c.pin_width {
        if !(pw > 0.0 && pw.is_finite()) {
            return Err(Error(format!("{who}: pinWidth must be more than 0 (got {pw})")));
        }
        if !matches!(pin, "back" | "front" | "left" | "right") {
            return Err(Error(format!("{who}: pinWidth holds part of an edge: give pin \"back\", \"front\", \"left\" or \"right\" with it (or pinPoints for single points)")));
        }
    }
    if let Some(pts) = &c.pin_points {
        if pts.is_empty() || pts.iter().flatten().any(|v| !v.is_finite()) {
            return Err(Error(format!("{who}: pinPoints must be one or more [x, y, z] points")));
        }
    }
    // Held by points alone: pinned all the same.
    let pin = if pin == "none" && c.pin_points.is_some() { "points" } else { pin };
    if let Some(g) = &c.gather {
        if pin != "none" {
            return Err(Error(format!("{who}: gather holds the top edge itself; give no pin, pinWidth or pinPoints with it")));
        }
        if !c.hang {
            return Err(Error(format!("{who}: gather is for a hanging curtain: give hang: true with it")));
        }
        if !(g.width > 0.0 && g.width < w * 0.98) {
            return Err(Error(format!(
                "{who}: gather width must be more than 0 and less than the sheet's width {} (the rod holds it gathered narrower), got {}",
                fmt_len(w),
                fmt_len(g.width)
            )));
        }
        let pleats = gather_pleats(g);
        if pleats == 0 {
            return Err(Error(format!("{who}: gather pleats must be 1 or more")));
        }
        let per = w / spacing / pleats as f32;
        if per < 6.0 {
            return Err(Error(format!(
                "{who}: {pleats} pleats need at least 6 cloth points each across the sheet, it has {per:.1}; give a spacing of at most {} or fewer pleats",
                mm(w / (6.0 * pleats as f32))
            )));
        }
        return Ok((spacing, thickness, seconds, "gather"));
    }
    Ok((spacing, thickness, seconds, pin))
}

/// How many folds a gathered curtain has.
fn gather_pleats(g: &crate::ir::Gather) -> u32 {
    g.pleats.unwrap_or_else(|| ((g.width / 0.1).round() as u32).max(2))
}

/// A gathered curtain's top edge: for each of the `nx` points along it (the
/// sheet `w` wide), where it is on the rod: (across, out to the front). A wave
/// of `pleats` folds over `width`, as deep as makes its length the sheet's
/// width, so the points sit evenly along it.
fn gather_line(g: &crate::ir::Gather, w: f32, nx: usize) -> Vec<(f32, f32)> {
    let pleats = gather_pleats(g) as f32;
    let width = g.width;
    let tau = std::f32::consts::TAU;
    const N: usize = 4000;
    let at = |amp: f32, i: usize| {
        let s = i as f32 / N as f32;
        (s * width - width * 0.5, amp * 0.5 * (tau * pleats * s).sin())
    };
    let length = |amp: f32| (1..=N).map(|i| {
        let (a, b) = (at(amp, i - 1), at(amp, i));
        ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
    }).sum::<f32>();
    // As deep as makes the wave the sheet's width long.
    let (mut lo, mut hi) = (0.0f32, w);
    for _ in 0..50 {
        let mid = (lo + hi) * 0.5;
        if length(mid) < w { lo = mid } else { hi = mid }
    }
    let amp = (lo + hi) * 0.5;
    // Points evenly along it.
    let mut out = Vec::with_capacity(nx);
    let (mut run, mut i) = (0.0f32, 0usize);
    let mut prev = at(amp, 0);
    for k in 0..nx {
        let want = w * k as f32 / (nx - 1) as f32;
        loop {
            if i >= N {
                break;
            }
            let next = at(amp, i + 1);
            let step = ((next.0 - prev.0).powi(2) + (next.1 - prev.1).powi(2)).sqrt();
            if run + step >= want {
                let t = if step > 0.0 { (want - run) / step } else { 0.0 };
                out.push((prev.0 + (next.0 - prev.0) * t, prev.1 + (next.1 - prev.1) * t));
                break;
            }
            run += step;
            prev = next;
            i += 1;
        }
        if out.len() <= k {
            out.push(at(amp, N));
        }
    }
    out
}

/// The flat sheet where it starts (before it falls), as a box: what the scene's
/// size counts a cloth as (see `scene_size`), known without dropping it.
pub(crate) fn flat_box(c: &Cloth) -> Aabb {
    let [w, d] = c.size;
    let at = Vec3::from(c.at);
    let turn = Quat::from_rotation_y(c.turn.to_radians());
    let corners = [(-0.5f32, 0.0f32), (0.5, 0.0), (-0.5, 1.0), (0.5, 1.0)].map(|(x, z)| {
        let (x, z) = (x * w, z * d);
        at + turn * if c.hang { Vec3::new(x, -z, 0.0) } else { Vec3::new(x, 0.0, z - d * 0.5) }
    });
    Aabb::from_points(corners).expand(c.thickness.unwrap_or(0.0) * 0.5)
}

fn plan<'s>(c: &'s Cloth, who: &str, voxel: f32, ground: bool) -> Result<Plan<'s>> {
    let (spacing, thickness, seconds, pin) = settings(c, who)?;
    let [w, d] = c.size;
    // Meshing a thin sheet takes cells of about half its thickness over both
    // its sides: a huge thin cloth would take minutes and millions of triangles.
    let cell = voxel.min(thickness * 0.5);
    let cells = 2.0 * w * d / (cell * cell);
    if cells > MOST_CELLS {
        let fits = (2.0 * w * d / MOST_CELLS).sqrt() * 2.0;
        return Err(Error(format!(
            "{who}: a {} x {} cloth {} thick takes about {:.0} million cells to make (at most {:.0} million); make it at least {} thick, or smaller",
            fmt_len(w),
            fmt_len(d),
            mm(thickness),
            cells / 1e6,
            MOST_CELLS / 1e6,
            mm(fits)
        )));
    }

    let (nx, nz) = (((w / spacing).round() as usize + 1).max(2), ((d / spacing).round() as usize + 1).max(2));
    let (sx, sz) = (w / (nx - 1) as f32, d / (nz - 1) as f32);
    let at = Vec3::from(c.at);
    let turn = Quat::from_rotation_y(c.turn.to_radians());
    // Lying flat with its middle at `at`; or hanging straight down from `at`,
    // its back edge on top (a banner, an apron: no swing down to fold it).
    let mut start: Vec<Vec3> = (0..nx * nz)
        .map(|k| {
            let (x, z) = ((k % nx) as f32 * sx - w * 0.5, (k / nx) as f32 * sz);
            at + turn * if c.hang { Vec3::new(x, -z, 0.0) } else { Vec3::new(x, 0.0, z - d * 0.5) }
        })
        .collect();
    // Gathered on a rod: each column hangs straight down from its place on
    // the rod's wave, the top row held there.
    let gathered = c.gather.as_ref().map(|g| gather_line(g, w, nx));
    if let Some(line) = &gathered {
        for (k, q) in start.iter_mut().enumerate() {
            let (i, j) = (k % nx, k / nx);
            let (x, z) = line[i];
            *q = at + turn * Vec3::new(x, -(j as f32) * sz, z);
        }
    }
    // With `pinWidth`: only the edge's points this near its middle (at least
    // the middle one).
    let near_middle = |along: f32, len: f32| c.pin_width.is_none_or(|pw| (along - len * 0.5).abs() <= (pw * 0.5).max(0.5 * sx.min(sz)) + 1e-6);
    let mut inv: Vec<f32> = (0..nx * nz)
        .map(|k| {
            let (i, j) = (k % nx, k / nx);
            let (x, z) = (i as f32 * sx, j as f32 * sz);
            let held = match pin {
                "back" => j == 0 && near_middle(x, w),
                "front" => j == nz - 1 && near_middle(x, w),
                "left" => i == 0 && near_middle(z, d),
                "right" => i == nx - 1 && near_middle(z, d),
                "corners" => j == 0 && (i == 0 || i == nx - 1),
                "gather" => j == 0,
                _ => false,
            };
            if held { 0.0 } else { 1.0 }
        })
        .collect();
    // Each of `pinPoints`: the sheet's point nearest it.
    let mut held_at: Vec<(usize, Vec3)> = Vec::new();
    for (n, q) in c.pin_points.iter().flatten().enumerate() {
        let q = Vec3::from(*q);
        let k = (0..start.len()).min_by(|&a, &b| start[a].distance(q).total_cmp(&start[b].distance(q))).expect("a sheet has points");
        let off = start[k].distance(q);
        if off > sx.max(sz) * 2.0 {
            return Err(Error(format!(
                "{who}: pinPoints[{n}] [{:.3}, {:.3}, {:.3}] is {} from the flat sheet where it starts; give points on it (the sheet's nearest point is held)",
                q.x,
                q.y,
                q.z,
                fmt_len(off)
            )));
        }
        inv[k] = 0.0;
        held_at.push((k, q));
    }
    // A sheet hanging from some points only (a coat on a hanger narrower
    // than it, a towel on one hook) starts flat in a plane, and everything
    // that moves it (gravity, the pins) lies in that plane: nothing ever
    // pushes it sideways, so it stayed a flat card. A small smooth ripple
    // across it (a few millimeters, growing away from the top, the same
    // every time) lets the free parts buckle into folds as they drop. Kept
    // apart from the flat start: it is added when it falls, only where it
    // does not put a point inside something (a rail just in front of it).
    let mut ripple = Vec::new();
    if c.hang && (c.pin_points.is_some() || c.pin_width.is_some()) {
        let normal = turn * Vec3::Z;
        let amp = (sx.max(sz) * 0.2).min(0.004);
        let tau = std::f32::consts::TAU;
        let wave = (w / 3.0).max(sx * 4.0);
        for k in 0..start.len() {
            let (x, z) = ((k % nx) as f32 * sx, (k / nx) as f32 * sz);
            let down = (z / d.max(1e-6)).min(1.0);
            let r = (tau * x / wave).sin() + 0.5 * (tau * x / (wave * 0.43) + 1.3).sin() + 0.3 * (tau * z / (wave * 0.7) + 0.4).sin();
            ripple.push(normal * (amp * r * (0.2 + 0.8 * down)));
        }
    }
    // Each held point goes onto its pin (not left where the flat sheet's
    // nearest point was): pins closer together than the sheet's points pull
    // them together, and the sheet between gathers.
    for (k, q) in held_at {
        start[k] = q;
    }

    let ground = ground && at.y >= 0.0;
    Ok(Plan { g: Grid { nx, nz, sx, sz, w, d, spacing, thickness, seconds, at, ground, pin }, start, inv, ripple })
}

fn simulate(scene: &Scene, mats: &Materials, c: &Cloth, who: &str, voxel: f32, world: &crate::sdf::Sdf, laps: &Laps) -> Result<Made> {
    let t_plan = crate::Watch::start();
    let Plan { g, start, inv, ripple } = plan(c, who, voxel, scene.settings.has_ground())?;
    lap(laps, "plan", t_plan.secs());
    let half = g.thickness * 0.5;
    // The scene: only its shape (colors and materials do not change how the
    // cloth falls).
    let t_world = crate::Watch::start();
    let sdf = world;
    // Kept from before, when the shapes where it went are the same.
    let key = cache::key(c, g.ground);
    let band = half * 3.0;
    let tape = key.as_ref().map(|_| crate::tape::Tape::compile(sdf));
    lap(laps, "scene", t_world.secs());
    if let (Some(k), Some(t)) = (key.as_deref(), tape.as_ref()) {
        let t_kept = crate::Watch::start();
        let kept = cache::load(k, t, band);
        lap(laps, "kept check", t_kept.secs());
        if let Some(made) = kept {
            return Ok(made);
        }
    }
    let t_field = crate::Watch::start();
    // Quick to measure near its surface over where the cloth can go.
    let region = region(c, scene.settings.has_ground());
    let field = crate::mesh::field_over(sdf, &region, g.spacing.min(g.sx.min(g.sz)) * 0.5);
    lap(laps, "field", t_field.secs());
    let (made, cell, cells) = fall(&field, c, who, start, inv, ripple, g, &|q| thing_at(scene, mats, q), laps)?;
    if let (Some(k), Some(t)) = (key.as_deref(), tape.as_ref()) {
        cache::save(k, &made, cell, &cells, cache::print(t, cell, &cells, band));
    }
    Ok(made)
}

/// The sheet's points and settings, worked out from the cloth's.
struct Grid<'s> {
    nx: usize,
    nz: usize,
    sx: f32,
    sz: f32,
    w: f32,
    d: f32,
    spacing: f32,
    thickness: f32,
    seconds: f32,
    at: Vec3,
    ground: bool,
    pin: &'s str,
}

/// The cloth falling onto the scene (`field`), from `start`; and where it
/// went (boxes `cell` across: what there decides how it falls).
#[allow(clippy::too_many_arguments)]
fn fall(field: &Field, c: &Cloth, who: &str, mut start: Vec<Vec3>, inv: Vec<f32>, ripple: Vec<Vec3>, g: Grid, what: &dyn Fn(Vec3) -> Option<String>, laps: &Laps) -> Result<(Made, f32, Vec<[i32; 3]>)> {
    let Grid { nx, nz, sx, sz, w, d, spacing, thickness, seconds, at, ground, pin } = g;
    let half = thickness * 0.5;
    let long = w.max(d);

    // Held points inside something (a curtain's edge pinned along its rod, a
    // banner's corner in its post) go out of it toward the sheet's middle, so
    // the cloth starts on the side of what holds it instead of running through
    // it (the way out of the middle of a rod or post is anywhere; this way the
    // sheet stays flat).
    let held: Vec<usize> = (0..start.len()).filter(|&k| inv[k] == 0.0).collect();
    // Where the held points were; the free points in the same holder.
    let held_at: Vec<Vec3> = held.iter().map(|&k| start[k]).collect();
    let holder = {
        let mut d = vec![0.0f32; start.len()];
        field.eval_par(&start, &mut d);
        in_holder(&start, &inv, &d, half, nx, nz)
    };
    let middle = sheet_middle(&start);
    let first = start.clone();
    {
        let mut moving = held.clone();
        for _ in 0..40 {
            let mut dist = vec![0.0f32; moving.len()];
            let pts: Vec<Vec3> = moving.iter().map(|&k| start[k]).collect();
            field.eval_par(&pts, &mut dist);
            let mut next = Vec::new();
            for (&k, d) in moving.iter().zip(dist) {
                if d < half {
                    // At least as far as the nearest way out (a step inside cannot
                    // pass the surface), plus the thickness.
                    let toward = (middle - start[k]).normalize_or_zero();
                    start[k] += toward * (half - d).max(half * 0.25);
                    next.push(k);
                }
            }
            moving = next;
            if moving.is_empty() {
                break;
            }
        }
        // Not out (or only far along the sheet): not a holder but a wall or a
        // beam it was put into, said with what it is.
        let mut dist = vec![0.0f32; held.len()];
        let pts: Vec<Vec3> = held.iter().map(|&k| start[k]).collect();
        field.eval_par(&pts, &mut dist);
        let stuck = held.iter().zip(&dist).find(|(&k, &d)| d < half || start[k].distance(first[k]) > HOLDER_DEPTH);
        if let Some((&k, _)) = stuck {
            let q = first[k];
            return Err(Error(format!(
                "{who}: its held edge starts deep inside {} at [{:.3}, {:.3}, {:.3}] (more than {} from its way out along the sheet); a held edge may sit in what holds it (a rod, a post), but not in a wall or beam: move the cloth out of it",
                what(q).as_deref().unwrap_or("something"),
                q.x,
                q.y,
                q.z,
                fmt_len(HOLDER_DEPTH)
            )));
        }
    }

    // Points next to the held ones can start inside the same holder (the row
    // after a curtain's edge is still in a thick rod): the whole sheet moves
    // on out of it, the way the held points went (or toward its middle), so it
    // stays flat and in order.
    if !held.is_empty() {
        let in_holder = |k: usize| holder[k];
        let went: Vec3 = held.iter().zip(&held_at).map(|(&k, h)| start[k] - *h).sum::<Vec3>() / held.len() as f32;
        let centre = held_at.iter().copied().sum::<Vec3>() / held_at.len() as f32;
        let way = if went.length() > 1e-6 { went.normalize() } else { (middle - centre).normalize_or_zero() };
        if way != Vec3::ZERO {
            for _ in 0..40 {
                let mut dist = vec![0.0f32; start.len()];
                field.eval_par(&start, &mut dist);
                let stuck: Vec<usize> = (0..start.len()).filter(|&k| dist[k] < half && in_holder(k)).collect();
                // Only when nothing else is in the way: a sheet that starts in
                // something else is said below.
                if stuck.is_empty() || (0..start.len()).any(|k| dist[k] < half && inv[k] > 0.0 && !in_holder(k)) {
                    break;
                }
                let step = stuck.iter().map(|&k| half - dist[k]).fold(0f32, f32::max).max(half * 0.25);
                for q in start.iter_mut() {
                    *q += way * step;
                }
            }
        }
    }

    // Held points that were moved out of what holds them go back as far as
    // they can while still clear: touching it, not a step past it.
    {
        let moved: Vec<(usize, Vec3)> = held.iter().zip(&held_at).filter(|(&k, h)| start[k].distance(**h) > 1e-6).map(|(&k, h)| (k, *h)).collect();
        if !moved.is_empty() {
            let (mut lo, mut hi) = (vec![0f32; moved.len()], vec![1f32; moved.len()]);
            let ends: Vec<Vec3> = moved.iter().map(|&(k, _)| start[k]).collect();
            let along = |n: usize, t: f32| moved[n].1.lerp(ends[n], t);
            for _ in 0..12 {
                let pts: Vec<Vec3> = (0..moved.len()).map(|n| along(n, (lo[n] + hi[n]) * 0.5)).collect();
                let mut d = vec![0f32; pts.len()];
                field.eval_par(&pts, &mut d);
                for n in 0..moved.len() {
                    let mid = (lo[n] + hi[n]) * 0.5;
                    if d[n] >= half { hi[n] = mid } else { lo[n] = mid }
                }
            }
            for n in 0..moved.len() {
                start[moved[n].0] = along(n, hi[n]);
            }
        }
    }

    // The start ripple (a hanging sheet held at some points), on the free
    // points it does not put inside something.
    if !ripple.is_empty() {
        let moved: Vec<Vec3> = start.iter().zip(&ripple).map(|(p, r)| *p + *r).collect();
        let mut dist = vec![0.0f32; moved.len()];
        field.eval_par(&moved, &mut dist);
        for k in 0..start.len() {
            if inv[k] > 0.0 && dist[k] >= half {
                start[k] = moved[k];
            }
        }
    }

    // Starting inside something, the cloth is thrown out of it anywhere.
    {
        let mut dist = vec![0.0f32; start.len()];
        field.eval_par(&start, &mut dist);
        if let Some(k) = (0..start.len()).filter(|&k| dist[k] < half && inv[k] > 0.0).min_by(|&a, &b| dist[a].total_cmp(&dist[b])) {
            // Said where it was put (not where it was moved out of a holder
            // to), and what is there.
            let q = if start[k].distance(first[k]) > 1e-6 && what(first[k]).is_some() { first[k] } else { start[k] };
            return Err(starts_inside(who, q, what(q).as_deref()));
        }
    }

    let sim = Sim::new(field, start, inv.clone(), nx, nz, sx, sz, half, c.friction, ground);
    let t0 = crate::Watch::start();
    let (p, touched, on_thing, on_end, (cell, cells)) = sim.run(seconds, who, what, laps)?;
    let took = t0.secs() as f32;

    // How it came out: how much its weave stretched (most, and where most of
    // it lies). Not next to held points: they may sit inside what holds them (a
    // curtain's rod), and their neighbours are pushed out of it.
    let mut st = Vec::with_capacity(nx * nz * 2);
    let free = |k: usize| inv[k] > 0.0;
    for j in 0..nz {
        for i in 0..nx {
            let k = j * nx + i;
            if !free(k) || (i + 1 < nx && !free(k + 1)) || (j + 1 < nz && !free(k + nx)) {
                continue;
            }
            if i + 1 < nx {
                st.push(p[k].distance(p[k + 1]) / sx - 1.0);
            }
            if j + 1 < nz {
                st.push(p[k].distance(p[k + nx]) / sz - 1.0);
            }
        }
    }
    st.sort_by(f32::total_cmp);
    let most = st.last().copied().unwrap_or(0.0);
    let typical = st.get(st.len() * 98 / 100).copied().unwrap_or(0.0);
    let lowest = p.iter().map(|q| q.y).fold(f32::MAX, f32::min);
    let middle = p[(nz / 2) * nx + nx / 2];
    let t_sheet = crate::Watch::start();
    let (points, tris, deepest) = sheet(field, ground, &p, nx, nz, half);
    lap(laps, "sheet", t_sheet.secs());
    // Its points are a grid over the flat sheet (twice as fine as the beads):
    // paint in the sheet's own frame finds its place on it from that.
    let shape = json!({"op": "sheet", "points": points.iter().map(|v| v.to_array()).collect::<Vec<_>>(), "triangles": tris, "thickness": thickness, "flat": [(nx * 2 - 1) as f32, (nz * 2 - 1) as f32, w, d]});
    // Its mesh lighter (the shape stays as fine: what lies on it, and the
    // checks of what touches it, see the same cloth as before).
    let (points, tris) = lighter(&points, nx * 2 - 1, nz * 2 - 1, thickness * LIGHTER);
    let mut note = format!(
        "cloth {} x {} ({nx} x {nz} points {} apart, {} thick), fell {seconds} s in {took:.1} s; lowest point at height {}",
        fmt_len(w),
        fmt_len(d),
        fmt_len(spacing),
        mm(thickness),
        fmt_len(lowest)
    );
    // Came off what it was on (a towel slid off its rail): said, as it is
    // seldom meant. Not for pinned cloth (its pins hold it).
    let off = on_thing && !on_end && pin == "none";
    if !touched && off {
        note += "; it came off what it was on and touches nothing at the end (it fell past it)";
    } else if !touched && pin != "none" {
        note += "; it touches nothing: it hangs from its pins alone";
    } else if !touched {
        note += "; it touches nothing: it fell freely the whole time (is something under it?)";
    } else if off {
        note += "; it came off what it was on and ended on the ground";
    }
    let slid = Vec3::new(middle.x - at.x, 0.0, middle.z - at.z).length();
    if slid > long * 0.5 && pin == "none" {
        note += &format!("; its middle slid {} from under where it started", fmt_len(slid));
    }
    if most > 0.15 {
        note += &format!(
            "; stretched up to {:.0}% in places (a sharp tip or a tight fold pulls it), {:.0}% or less in 98% of it",
            most * 100.0,
            typical.max(0.0) * 100.0
        );
    }
    // Sunk into what it lies on (a sharp edge or corner between points far
    // apart): more than a third of its thickness is said.
    if deepest.0 > half * 0.66 {
        let q = deepest.1;
        note += &format!(
            "; sinks up to {} into what it lies on near [{:.3}, {:.3}, {:.3}] (a sharp edge or corner between its points; a smaller spacing follows it closer)",
            mm(deepest.0),
            q.x,
            q.y,
            q.z
        );
    }
    let went = cells_box(cell, &cells);
    Ok((Made { shape, note, thickness, points, triangles: tris, went }, cell, cells))
}

/// Where points are inside the scene (or under the ground), or within two
/// thicknesses of it: the way out and how far to push (0 when only near:
/// cloth lifted off a thick rail for a moment still grips it). The last
/// value: false on the ground.
fn contact(field: &Field, ground: bool, half: f32, pts: &[Vec3]) -> Vec<Touch> {
    let mut d = vec![0.0f32; pts.len()];
    eval_step(field, pts, &mut d);
    let near: Vec<usize> = (0..pts.len()).filter(|&k| d[k] < half * 2.0).collect();
    let e = (half * 0.25).max(1e-4);
    let mut gp = Vec::with_capacity(near.len() * 6);
    for &k in &near {
        for a in [Vec3::X, Vec3::Y, Vec3::Z] {
            gp.push(pts[k] + a * e);
            gp.push(pts[k] - a * e);
        }
    }
    let mut gd = vec![0.0f32; gp.len()];
    eval_step(field, &gp, &mut gd);
    let mut out = vec![None; pts.len()];
    for (m, &k) in near.iter().enumerate() {
        let q = &gd[m * 6..m * 6 + 6];
        let nrm = Vec3::new(q[0] - q[1], q[2] - q[3], q[4] - q[5]).normalize_or_zero();
        if nrm != Vec3::ZERO {
            out[k] = Some((nrm, (half - d[k]).max(0.0), true));
        }
    }
    if ground {
        for k in 0..pts.len() {
            if pts[k].y < half {
                let push = half - pts[k].y;
                if out[k].is_none_or(|(_, d, _)| d < push) {
                    out[k] = Some((Vec3::Y, push, false));
                }
            }
        }
    }
    out
}

/// What `contact` found at each of a set of points (the beads, or the points
/// between them) when last measured: where, the distance there and the way
/// out (zero when not near). A point that has hardly moved since is not
/// measured again: its distance is the one found plus the way out times the
/// move (exact for a flat surface; the way out itself is measured over a
/// quarter of the cloth's half-thickness, far more than these moves). Cloth
/// lying still is then measured hardly at all (a tablecloth's three seconds:
/// most of its time went on measuring beads that did not move).
struct Seen {
    at: Vec<Vec3>,
    d: Vec<f32>,
    nrm: Vec<Vec3>,
    ok: Vec<bool>,
}

impl Seen {
    fn new(n: usize) -> Seen {
        Seen { at: vec![Vec3::ZERO; n], d: vec![0.0; n], nrm: vec![Vec3::ZERO; n], ok: vec![false; n] }
    }
}

/// How far (in gradient steps, `e`) a near point may move before it is
/// measured again.
const SEEN_MOVE: f32 = 0.2;

/// `contact` for points `pts`, point `m` being number `idx[m]` in `seen`.
fn contact_seen(field: &Field, ground: bool, half: f32, seen: &mut Seen, idx: &[usize], pts: &[Vec3]) -> Vec<Touch> {
    let e = (half * 0.25).max(1e-4);
    let still = e * SEEN_MOVE;
    let mut out: Vec<Touch> = vec![None; pts.len()];
    let mut miss: Vec<usize> = Vec::new();
    for (m, &k) in idx.iter().enumerate() {
        if !seen.ok[k] {
            miss.push(m);
            continue;
        }
        let off = pts[m] - seen.at[k];
        let far = seen.d[k] - half * 2.0;
        if far >= 0.0 {
            // Not near: still not, while it moved less than half the way to
            // being near (half: for fields a little steeper than distances).
            if off.length() > far * 0.5 {
                miss.push(m);
            }
            continue;
        }
        if off.length() > still {
            miss.push(m);
            continue;
        }
        let n = seen.nrm[k];
        let d = seen.d[k] + n.dot(off);
        if d < half * 2.0 && n != Vec3::ZERO {
            out[m] = Some((n, (half - d).max(0.0), true));
        }
    }
    if !miss.is_empty() {
        let mp: Vec<Vec3> = miss.iter().map(|&m| pts[m]).collect();
        let mut d = vec![0.0f32; mp.len()];
        eval_step(field, &mp, &mut d);
        let near: Vec<usize> = (0..mp.len()).filter(|&i| d[i] < half * 2.0).collect();
        let mut gp = Vec::with_capacity(near.len() * 6);
        for &i in &near {
            for a in [Vec3::X, Vec3::Y, Vec3::Z] {
                gp.push(mp[i] + a * e);
                gp.push(mp[i] - a * e);
            }
        }
        let mut gd = vec![0.0f32; gp.len()];
        eval_step(field, &gp, &mut gd);
        let mut nrm = vec![Vec3::ZERO; mp.len()];
        for (j, &i) in near.iter().enumerate() {
            let q = &gd[j * 6..j * 6 + 6];
            nrm[i] = Vec3::new(q[0] - q[1], q[2] - q[3], q[4] - q[5]).normalize_or_zero();
        }
        for (i, &m) in miss.iter().enumerate() {
            let k = idx[m];
            seen.at[k] = mp[i];
            seen.d[k] = d[i];
            seen.nrm[k] = nrm[i];
            seen.ok[k] = true;
            if d[i] < half * 2.0 && nrm[i] != Vec3::ZERO {
                out[m] = Some((nrm[i], (half - d[i]).max(0.0), true));
            }
        }
    }
    if ground {
        for k in 0..pts.len() {
            if pts[k].y < half {
                let push = half - pts[k].y;
                if out[k].is_none_or(|(_, d, _)| d < push) {
                    out[k] = Some((Vec3::Y, push, false));
                }
            }
        }
    }
    out
}

/// How far (in cloth thicknesses) the lighter surface may stray from the fine
/// one (a tenth: as far as a cloth's mesh may be simplified, see `rope.rs`).
const LIGHTER: f32 = 0.1;

/// The sheet's surface with fewer triangles: squares of the grid (`mx` x `mz`
/// points) that lie flat within `tol` merge into bigger ones (two, four, eight
/// squares across), each a fan round its middle point; folds keep their small
/// squares. A big square's sides pass through every corner of its smaller
/// neighbours, so there are no cracks. (A napkin lying flat came out with
/// 24 000 triangles, as many as one in folds.) Only the way across the
/// surface counts inside (sliding along it changes nothing); along the
/// cloth's rim, every way (its outline).
fn lighter(q: &[Vec3], mx: usize, mz: usize, tol: f32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let (w, h) = (mx - 1, mz - 1);
    let at = |i: usize, j: usize| q[j * mx + i];
    let rim = |i: usize, j: usize| i == 0 || j == 0 || i == w || j == h;
    // Whether the square at (i0, j0), `s` across, lies within `tol` of its fan.
    let flat = |i0: usize, j0: usize, s: usize| -> bool {
        let hs = s / 2;
        let c = at(i0 + hs, j0 + hs);
        let corner = [at(i0, j0), at(i0 + s, j0), at(i0 + s, j0 + s), at(i0, j0 + s)];
        let nrm: [Vec3; 4] = std::array::from_fn(|k| (corner[k] - c).cross(corner[(k + 1) % 4] - c).normalize_or_zero());
        if nrm.iter().any(|n| *n == Vec3::ZERO) {
            return false;
        }
        for j in j0..=j0 + s {
            for i in i0..=i0 + s {
                // Where in the fan (from its middle, in grid steps).
                let (u, v) = (i as f32 - (i0 + hs) as f32, j as f32 - (j0 + hs) as f32);
                let k = if v <= -u.abs() { 0 } else if u >= v.abs() { 1 } else if v >= u.abs() { 2 } else { 3 };
                // The point of the fan's triangle at this spot (its weights on
                // the middle and the two corners).
                let (a, b) = (corner[k], corner[(k + 1) % 4]);
                let pa = [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)];
                let (ua, ub) = (pa[k] * hs as f32, pa[(k + 1) % 4] * hs as f32);
                let det = ua.x * ub.y - ua.y * ub.x;
                let wa = (u * ub.y - v * ub.x) / det;
                let wb = (ua.x * v - ua.y * u) / det;
                let want = c + (a - c) * wa + (b - c) * wb;
                let off = at(i, j) - want;
                let far = if rim(i, j) { off.length() } else { off.dot(nrm[k]).abs() };
                if far > tol {
                    return false;
                }
                // Not folded over within it either.
                if i < i0 + s && j < j0 + s {
                    let f = (at(i + 1, j) - at(i, j)).cross(at(i + 1, j + 1) - at(i, j)).normalize_or_zero();
                    if f.dot(nrm[k]) < 0.7 {
                        return false;
                    }
                }
            }
        }
        true
    };
    // The leaves: squares (i0, j0, s), from the biggest down.
    let mut big = 1usize;
    while big * 2 <= w.max(h) && big < 64 {
        big *= 2;
    }
    let mut leaves: Vec<(usize, usize, usize)> = Vec::new();
    let mut todo: Vec<(usize, usize, usize)> = Vec::new();
    for j0 in (0..h).step_by(big) {
        for i0 in (0..w).step_by(big) {
            todo.push((i0, j0, big));
        }
    }
    while let Some((i0, j0, s)) = todo.pop() {
        if i0 >= w || j0 >= h {
            continue;
        }
        if s == 1 || (i0 + s <= w && j0 + s <= h && flat(i0, j0, s)) {
            leaves.push((i0, j0, s));
            continue;
        }
        let hs = s / 2;
        for (di, dj) in [(0, 0), (hs, 0), (0, hs), (hs, hs)] {
            todo.push((i0 + di, j0 + dj, hs));
        }
    }
    leaves.sort_unstable_by_key(|&(i0, j0, _)| (j0, i0));
    // The points kept: every leaf's corners and the middles of the big ones.
    let mut used = vec![false; mx * mz];
    for &(i0, j0, s) in &leaves {
        for (i, j) in [(i0, j0), (i0 + s, j0), (i0 + s, j0 + s), (i0, j0 + s)] {
            used[j * mx + i] = true;
        }
        if s > 1 {
            used[(j0 + s / 2) * mx + i0 + s / 2] = true;
        }
    }
    let mut new_of = vec![u32::MAX; mx * mz];
    let mut points = Vec::new();
    for k in 0..mx * mz {
        if used[k] {
            new_of[k] = points.len() as u32;
            points.push(q[k]);
        }
    }
    let id = |i: usize, j: usize| new_of[j * mx + i];
    let mut tris = Vec::new();
    for &(i0, j0, s) in &leaves {
        if s == 1 {
            let (a, b, c, d) = (id(i0, j0), id(i0 + 1, j0), id(i0 + 1, j0 + 1), id(i0, j0 + 1));
            tris.push([a, b, c]);
            tris.push([a, c, d]);
            continue;
        }
        // Round its sides (the same way as the small squares' triangles turn),
        // through every kept point on them.
        let mut ring: Vec<u32> = Vec::new();
        for i in i0..i0 + s {
            if used[j0 * mx + i] {
                ring.push(id(i, j0));
            }
        }
        for j in j0..j0 + s {
            if used[j * mx + i0 + s] {
                ring.push(id(i0 + s, j));
            }
        }
        for i in (i0 + 1..=i0 + s).rev() {
            if used[(j0 + s) * mx + i] {
                ring.push(id(i, j0 + s));
            }
        }
        for j in (j0 + 1..=j0 + s).rev() {
            if used[j * mx + i0] {
                ring.push(id(i0, j));
            }
        }
        let m = id(i0 + s / 2, j0 + s / 2);
        for k in 0..ring.len() {
            tris.push([m, ring[k], ring[(k + 1) % ring.len()]]);
        }
    }
    (points, tris)
}

/// The two triangles of each square of the bead grid.
fn triangles(nx: usize, nz: usize) -> Vec<[usize; 3]> {
    let mut t = Vec::with_capacity((nx - 1) * (nz - 1) * 2);
    for j in 0..nz - 1 {
        for i in 0..nx - 1 {
            let (a, b, c, d) = (j * nx + i, j * nx + i + 1, (j + 1) * nx + i + 1, (j + 1) * nx + i);
            t.push([a, b, c]);
            t.push([a, c, d]);
        }
    }
    t
}

/// The sheet's surface (its triangles grown by a ball `half` across). The bead
/// grid is first made twice as fine with a smooth curve through the beads (the
/// four-point rule), so its folds show no flat facets; the new points are then
/// pushed out of the scene like the beads were.
fn sheet(field: &Field, ground: bool, p: &[Vec3], nx: usize, nz: usize, half: f32) -> (Vec<Vec3>, Vec<[u32; 3]>, (f32, Vec3)) {
    fn finer(v: &[Vec3]) -> Vec<Vec3> {
        let n = v.len();
        let mut out = Vec::with_capacity(n * 2 - 1);
        for i in 0..n {
            out.push(v[i]);
            if i + 1 < n {
                out.push(if i >= 1 && i + 2 < n { (v[i] + v[i + 1]) * (9.0 / 16.0) - (v[i - 1] + v[i + 2]) * (1.0 / 16.0) } else { (v[i] + v[i + 1]) * 0.5 });
            }
        }
        out
    }
    let (mx, mz) = (nx * 2 - 1, nz * 2 - 1);
    let rows: Vec<Vec<Vec3>> = (0..nz).map(|j| finer(&p[j * nx..(j + 1) * nx])).collect();
    let mut q = vec![Vec3::ZERO; mx * mz];
    for i in 0..mx {
        let col: Vec<Vec3> = rows.iter().map(|r| r[i]).collect();
        for (j, v) in finer(&col).into_iter().enumerate() {
            q[j * mx + i] = v;
        }
    }
    // Only the new points move.
    let new: Vec<usize> = (0..q.len()).filter(|&k| (k % mx) % 2 == 1 || (k / mx) % 2 == 1).collect();
    let e = (half * 0.25).max(1e-4);
    for _ in 0..4 {
        let pts: Vec<Vec3> = new.iter().map(|&k| q[k]).collect();
        let mut d = vec![0.0f32; pts.len()];
        field.eval_par(&pts, &mut d);
        let inside: Vec<usize> = (0..pts.len()).filter(|&m| d[m] < half).collect();
        let mut gp = Vec::with_capacity(inside.len() * 6);
        for &m in &inside {
            for a in [Vec3::X, Vec3::Y, Vec3::Z] {
                gp.push(pts[m] + a * e);
                gp.push(pts[m] - a * e);
            }
        }
        let mut gd = vec![0.0f32; gp.len()];
        field.eval_par(&gp, &mut gd);
        for (i, &m) in inside.iter().enumerate() {
            let g = &gd[i * 6..i * 6 + 6];
            let nrm = Vec3::new(g[0] - g[1], g[2] - g[3], g[4] - g[5]).normalize_or_zero();
            q[new[m]] += nrm * (half - d[m]);
        }
        if ground {
            for &k in &new {
                q[k].y = q[k].y.max(half);
            }
        }
        if inside.is_empty() {
            break;
        }
    }
    // Last, points all over each finer triangle pushed out too: a triangle
    // bent over a sharp edge (a box's) cuts its corner, by a few millimeters
    // where the beads are a few centimeters apart.
    let tris = triangles(mx, mz);
    const AT: [[f32; 3]; 7] = [
        [1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0],
        [0.6, 0.2, 0.2],
        [0.2, 0.6, 0.2],
        [0.2, 0.2, 0.6],
        [0.5, 0.5, 0.0],
        [0.0, 0.5, 0.5],
        [0.5, 0.0, 0.5],
    ];
    let s2: [f32; 7] = AT.map(|w| w.iter().map(|x| x * x).sum());
    let mut deepest = (0.0f32, Vec3::ZERO);
    for round in 0..30 {
        let pts: Vec<Vec3> = tris.iter().flat_map(|t| AT.iter().map(move |w| (t, w))).map(|(t, w)| q[t[0]] * w[0] + q[t[1]] * w[1] + q[t[2]] * w[2]).collect();
        let hits = contact(field, ground, half, &pts);
        if round == 29 {
            // Still in after all rounds: said.
            for (m, h) in hits.iter().enumerate() {
                if let Some((_, depth, true)) = *h {
                    if depth > deepest.0 {
                        deepest = (depth, pts[m]);
                    }
                }
            }
            break;
        }
        let mut mv: HashMap<usize, Vec3> = HashMap::new();
        for (m, h) in hits.iter().enumerate() {
            let Some((nrm, depth, _)) = *h else { continue };
            if depth <= half * 0.02 {
                continue;
            }
            let (t, a) = (tris[m / AT.len()], m % AT.len());
            for i in 0..3 {
                let want = nrm * depth * (AT[a][i] / s2[a]);
                let e = mv.entry(t[i]).or_insert(Vec3::ZERO);
                if want.length_squared() > e.length_squared() {
                    *e = want;
                }
            }
        }
        if mv.is_empty() {
            break;
        }
        for (k, m) in mv {
            q[k] += m;
        }
    }
    (q, tris.iter().map(|t| t.map(|k| k as u32)).collect(), deepest)
}

struct Sim<'a> {
    field: &'a Field,
    p: Vec<Vec3>,
    inv: Vec<f32>,
    nx: usize,
    sx: f32,
    sz: f32,
    half: f32,
    mu: f32,
    ground: bool,
    /// Springs: (a, b, rest length, softness).
    cons: Vec<(usize, usize, f32, f32)>,
    weave: Vec<bool>,
    /// Each bead's springs and the bead at their other end.
    around: Vec<Vec<(usize, usize)>>,
    /// Points between beads (edge middles and square centers), so a pole thinner
    /// than the spacing cannot slip between them: (beads, weight).
    samples: Vec<(Vec<usize>, f32)>,
    tris: Vec<[usize; 3]>,
    /// The points between beads, and the triangles, each bead is part of.
    samples_of: Vec<Vec<u32>>,
    tris_of: Vec<Vec<u32>>,
    /// For a pinned cloth: each free bead's nearest held bead and how far apart
    /// they started. A bead never gets further from it than that (so a hanging
    /// curtain does not stretch under its own weight: the springs alone pass the
    /// pull along slowly, one bead a round).
    tethers: Vec<(usize, usize, f32)>,
    /// How hard each bead pressed a step ago.
    pressed: Vec<f32>,
    /// Whether each bead held still last step.
    stuck: Vec<bool>,
    /// Where each held bead stuck.
    anchor: Vec<Vec3>,
    /// What the beads and the points between them touched when last measured.
    seen_beads: Seen,
    seen_samples: Seen,
    /// The way out measured for pressing (`press_ways`) at beads touching only
    /// a thin part (no way out kept in `seen_beads`, a few millimeters off
    /// the rail): where, and which way.
    pressed_at: Vec<Option<(Vec3, Vec3)>>,
}

impl<'a> Sim<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(field: &'a Field, p: Vec<Vec3>, inv: Vec<f32>, nx: usize, nz: usize, sx: f32, sz: f32, half: f32, mu: f32, ground: bool) -> Self {
        let idx = |i: usize, j: usize| j * nx + i;
        let diag = sx.hypot(sz);
        // The same cloth bends the same however fine its points: a point's mass
        // goes with the area it stands for (spacing squared), and a bending
        // spring's give with the spacing squared too, so against the point's
        // weight the softness goes with the spacing to the fourth.
        let bend = BEND * (sx * sz / (BEND_SPACING * BEND_SPACING)).powi(2);
        let mut cons = Vec::new();
        let mut weave = Vec::new();
        for j in 0..nz {
            for i in 0..nx {
                let a = idx(i, j);
                if i + 1 < nx {
                    cons.push((a, idx(i + 1, j), sx, STRETCH));
                    weave.push(true);
                }
                if j + 1 < nz {
                    cons.push((a, idx(i, j + 1), sz, STRETCH));
                    weave.push(true);
                }
                if i + 1 < nx && j + 1 < nz {
                    cons.push((a, idx(i + 1, j + 1), diag, SHEAR));
                    cons.push((idx(i + 1, j), idx(i, j + 1), diag, SHEAR));
                    weave.extend([false, false]);
                }
                if i + 2 < nx {
                    cons.push((a, idx(i + 2, j), sx * 2.0, bend));
                    weave.push(false);
                }
                if j + 2 < nz {
                    cons.push((a, idx(i, j + 2), sz * 2.0, bend));
                    weave.push(false);
                }
            }
        }
        let mut around = vec![Vec::new(); nx * nz];
        for (c, &(a, b, _, _)) in cons.iter().enumerate() {
            around[a].push((c, b));
            around[b].push((c, a));
        }
        let mut samples = Vec::new();
        for j in 0..nz {
            for i in 0..nx {
                if i + 1 < nx {
                    samples.push((vec![idx(i, j), idx(i + 1, j)], 0.5));
                }
                if j + 1 < nz {
                    samples.push((vec![idx(i, j), idx(i, j + 1)], 0.5));
                }
                if i + 1 < nx && j + 1 < nz {
                    samples.push((vec![idx(i, j), idx(i + 1, j), idx(i, j + 1), idx(i + 1, j + 1)], 0.25));
                }
            }
        }
        let tris = triangles(nx, nz);
        let mut samples_of = vec![Vec::new(); nx * nz];
        for (i, (b, _)) in samples.iter().enumerate() {
            for &k in b {
                samples_of[k].push(i as u32);
            }
        }
        let mut tris_of = vec![Vec::new(); nx * nz];
        for (q, t) in tris.iter().enumerate() {
            for &k in t {
                tris_of[k].push(q as u32);
            }
        }
        let held: Vec<usize> = (0..p.len()).filter(|&k| inv[k] == 0.0).collect();
        let tethers = if held.is_empty() {
            Vec::new()
        } else {
            (0..p.len())
                .filter(|&k| inv[k] > 0.0)
                .map(|k| {
                    let h = *held.iter().min_by(|&&a, &&b| p[a].distance_squared(p[k]).total_cmp(&p[b].distance_squared(p[k]))).unwrap();
                    (k, h, p[h].distance(p[k]))
                })
                .collect()
        };
        let pressed = vec![0.0; p.len()];
        let stuck = vec![false; p.len()];
        let (seen_beads, seen_samples) = (Seen::new(p.len()), Seen::new(samples.len()));
        Sim { field, p, inv, nx, sx, sz, half, mu, ground, cons, weave, around, samples, tris, samples_of, tris_of, tethers, pressed, anchor: vec![Vec3::ZERO; nx * nz], stuck, seen_beads, seen_samples, pressed_at: vec![None; nx * nz] }
    }

    /// Where points are inside the scene (or under the ground), or within two
    /// thicknesses of it: the way out and how far to push (0 when only near:
    /// cloth lifted off a thick rail for a moment still grips it). The last
    /// value: false on the ground.
    fn contact(&self, pts: &[Vec3]) -> Vec<Touch> {
        contact(self.field, self.ground, self.half, pts)
    }

    /// The scene's surface points on parts thinner than the bead spacing (rails,
    /// poles, wires), which the cloth's own points could step over.
    fn thin_points(&self) -> Vec<Vec3> {
        let cell = self.sx.min(self.sz) * 0.5;
        // First a coarse look: the points in groups of 4 x 4 x 4, each group
        // measured at its middle, and only the groups that can hold a point
        // near the surface looked at point by point (the same points as
        // measuring all: a room's walls round two blankets took 1.6 s each,
        // nearly all of it far from any surface).
        const G: u32 = 4;
        let boxes = self.field.surface_boxes();
        let dims: Vec<(UVec3, UVec3)> = boxes
            .iter()
            .map(|b| {
                let n = (b.size() / cell).ceil().as_uvec3();
                (n, (n + UVec3::splat(G - 1)) / G)
            })
            .collect();
        let mut mids = Vec::new();
        let mut reach = Vec::new();
        for (b, &(n, g)) in boxes.iter().zip(&dims) {
            for gi in 0..g.x {
                for gj in 0..g.y {
                    for gk in 0..g.z {
                        let lo = UVec3::new(gi, gj, gk) * G;
                        let hi = (lo + UVec3::splat(G)).min(n);
                        mids.push(b.min + (lo + hi).as_vec3() * 0.5 * cell);
                        reach.push((hi - lo - UVec3::ONE).as_vec3().length() * 0.5 * cell);
                    }
                }
            }
        }
        let mut md = vec![0.0f32; mids.len()];
        self.field.eval_par(&mids, &mut md);
        // (A tenth more, for fields a little steeper than a distance.)
        let keep: Vec<bool> = md.iter().zip(&reach).map(|(d, r)| d.abs() < (r + cell) * 1.1).collect();
        let mut q = Vec::new();
        let mut first = 0;
        for (b, &(n, g)) in boxes.iter().zip(&dims) {
            for i in 0..n.x {
                for j in 0..n.y {
                    for k in 0..n.z {
                        let at = first + (((i / G) * g.y + j / G) * g.z + k / G) as usize;
                        if keep[at] {
                            q.push(b.min + (Vec3::new(i as f32, j as f32, k as f32) + 0.5) * cell);
                        }
                    }
                }
            }
            first += (g.x * g.y * g.z) as usize;
        }
        let mut d = vec![0.0f32; q.len()];
        self.field.eval_par(&q, &mut d);
        let mut pts: Vec<Vec3> = q.iter().zip(&d).filter(|(_, v)| v.abs() < cell).map(|(p, _)| *p).collect();
        let e = cell * 0.05;
        let grad = |pts: &[Vec3]| -> Vec<Vec3> {
            let mut g = Vec::with_capacity(pts.len() * 6);
            for p in pts {
                for a in [Vec3::X, Vec3::Y, Vec3::Z] {
                    g.push(*p + a * e);
                    g.push(*p - a * e);
                }
            }
            let mut v = vec![0.0f32; g.len()];
            self.field.eval_par(&g, &mut v);
            v.chunks_exact(6).map(|v| Vec3::new(v[0] - v[1], v[2] - v[3], v[4] - v[5]).normalize_or_zero()).collect()
        };
        // Onto the surface (a few steps, for fields that are not exact). One
        // point per cell is kept in the end: after the first step the points
        // landing in one cell are as good as one (the two layers of the
        // lattice on either side of a face land together), so only one goes on.
        for step in 0..3 {
            let mut v = vec![0.0f32; pts.len()];
            self.field.eval_par(&pts, &mut v);
            let g = grad(&pts);
            for i in 0..pts.len() {
                pts[i] -= g[i] * v[i];
            }
            if step == 0 {
                let mut seen = std::collections::HashSet::new();
                pts.retain(|p| seen.insert((*p / cell).floor().as_ivec3()));
            }
        }
        let mut seen = std::collections::HashSet::new();
        pts.retain(|p| seen.insert((*p / cell).floor().as_ivec3()));
        // Thin: a spacing in from the surface is outside again.
        let n = grad(&pts);
        let far: Vec<Vec3> = pts.iter().zip(&n).map(|(p, n)| *p - *n * self.sx.max(self.sz)).collect();
        let mut fd = vec![0.0f32; far.len()];
        self.field.eval_par(&far, &mut fd);
        pts.into_iter().zip(n.iter().zip(&fd)).filter(|(_, (n, f))| **n != Vec3::ZERO && **f > 0.0).map(|(p, _)| p).collect()
    }

    /// The beads where they came to rest, whether the cloth touched anything at
    /// the end, whether it ever touched a thing (not the ground), and whether it
    /// still does at the end.
    fn run(mut self, seconds: f32, who: &str, what: &dyn Fn(Vec3) -> Option<String>, laps: &Laps) -> Result<(Vec<Vec3>, bool, bool, bool, (f32, Vec<[i32; 3]>))> {
        let n = self.p.len();
        let dt = 1.0 / 60.0 / SUB as f32;
        let g = Vec3::new(0.0, -9.81, 0.0);
        let steps = ((seconds * 60.0).round() as usize).max(1) * SUB;
        let keep = (-AIR * dt).exp();
        let t_thin = crate::Watch::start();
        let thin = ThinGrid::new(&self.thin_points(), self.sx.max(self.sz) * 1.5);
        self::lap(laps, "thin points", t_thin.secs());
        let mut prev = self.p.clone();
        let mut lambda = vec![0.0f32; self.cons.len()];
        let mut touch: Vec<Touch> = vec![None; n];
        let mut own = SelfNear::default();
        let mut rebuilds = 0usize;
        let mut on_steps = 0usize;
        // Where the beads went, in boxes two spacings across.
        let vc = self.sx.max(self.sz) * 2.0;
        let box_of = |p: Vec3| (p / vc).floor().as_ivec3();
        let mut last: Vec<IVec3> = self.p.iter().map(|&p| box_of(p)).collect();
        let mut went: FastSet<IVec3> = last.iter().copied().collect();
        let times = std::env::var_os("CODETO3D_TIMES").is_some();
        let mut tt = [0.0f64; 8];
        let mut tw = crate::Watch::start();
        let mut lap = |i: usize, tw: &mut crate::Watch| {
            if times {
                tt[i] += tw.secs();
                *tw = crate::Watch::start();
            }
        };
        for step in 0..steps {
            if step > 0 && step % (SUB * WATCH_FRAMES) == 0 {
                self.not_torn(step as f32 * dt, who, what)?;
            }
            for k in 0..n {
                if self.inv[k] == 0.0 {
                    continue;
                }
                let v = (self.p[k] - prev[k]) * keep;
                prev[k] = self.p[k];
                self.p[k] += v + g * dt * dt;
            }
            lambda.iter_mut().for_each(|l| *l = 0.0);
            for round in 0..ROUNDS {
                self.springs(&mut lambda, dt, round % 2 == 1);
            }
            let taut = self.taut();
            for round in 0..EXTRA {
                self.springs_of(&taut, &mut lambda, dt, round % 2 == 1);
            }
            for &(k, h, rest) in &self.tethers {
                let off = self.p[k] - self.p[h];
                let l = off.length();
                if l > rest {
                    self.p[k] = self.p[h] + off * (rest / l);
                }
            }
            lap(0, &mut tw);
            touch.iter_mut().for_each(|t| *t = None);
            self.collide(&mut touch);
            lap(1, &mut tw);
            self.push_squares(&thin, &prev, &mut touch, None);
            lap(2, &mut tw);
            for _ in 0..TIP_TURNS {
                let (taut, near) = self.taut_near(TIP_TAUT);
                if taut.is_empty() {
                    break;
                }
                for round in 0..2 {
                    self.springs_of(&taut, &mut lambda, dt, round % 2 == 1);
                }
                self.collide_some(&mut touch, Some(&near));
                // The springs moved the beads near and the ring round them.
                let mut moved = near.clone();
                for (k, &m) in near.iter().enumerate() {
                    if m {
                        for &(_, o) in &self.around[k] {
                            moved[o] = true;
                        }
                    }
                }
                self.push_squares(&thin, &prev, &mut touch, Some(&moved));
            }
            lap(3, &mut tw);
            if own.stale(&self.p) {
                rebuilds += 1;
                own.rebuild(&self.p, &self.tris, self.nx, self.half * 2.0 + self.sx.max(self.sz) * 0.5, self.sx.max(self.sz) * SELF_SLACK);
            }
            self.keep_apart(&own, &prev);
            lap(4, &mut tw);
            self.press_ways(&mut touch);
            lap(5, &mut tw);
            self.friction(&touch, &prev, &lambda);
            if touch.iter().any(|t| matches!(t, Some((_, _, true)))) {
                on_steps += 1;
            }
            for k in 0..n {
                let b = box_of(self.p[k]);
                if b != last[k] {
                    went.insert(b);
                    last[k] = b;
                }
            }
            lap(6, &mut tw);
        }
        if times {
            let _ = rebuilds;
            for (i, name) in ["springs", "collide", "thin", "tip turns", "self", "press", "friction"].into_iter().enumerate() {
                self::lap(laps, name, tt[i]);
            }
        }
        let touched = touch.iter().any(|t| t.is_some());
        let on_end = touch.iter().any(|t| matches!(t, Some((_, _, true))));
        // Brushing past a thing on the way down is not being on it.
        let on_thing = on_steps as f32 * dt >= BRUSH;
        let on_thin: Vec<bool> = {
            let mut t: Vec<Touch> = vec![None; n];
            self.push_squares(&thin, &prev, &mut t, None);
            t.iter().map(|t| t.is_some()).collect()
        };
        let t_clear = crate::Watch::start();
        self.clear(&on_thin);
        self::lap(laps, "clear", t_clear.secs());
        went.extend(self.p.iter().map(|&p| box_of(p)));
        // And two boxes round: what the points between beads, the thin parts
        // near them and the ways out measured there can see.
        let mut round: FastSet<IVec3> = FastSet::default();
        for b in &went {
            for dz in -2..=2 {
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        round.insert(*b + IVec3::new(dx, dy, dz));
                    }
                }
            }
        }
        let mut cells: Vec<[i32; 3]> = round.into_iter().map(|b| b.to_array()).collect();
        cells.sort_unstable();
        Ok((self.p, touched, on_thing, on_end, (vc, cells)))
    }

    /// Stopped with an error when a tenth of its weave is stretched more than
    /// `TORN` (caught between things that pull it apart: started in a wall,
    /// pinned across something). Such a cloth came out a wad stretched five
    /// times over, after nine minutes; well-made ones stay under 10% there.
    fn not_torn(&self, t: f32, who: &str, what: &dyn Fn(Vec3) -> Option<String>) -> Result<()> {
        let mut st: Vec<(f32, usize)> = Vec::new();
        for (c, &(a, b, rest, _)) in self.cons.iter().enumerate() {
            if self.weave[c] && (self.inv[a] > 0.0 || self.inv[b] > 0.0) {
                st.push((self.p[a].distance(self.p[b]) / rest - 1.0, a));
            }
        }
        if st.len() < 10 {
            return Ok(());
        }
        let at = st.len() * 9 / 10;
        let tenth = st.select_nth_unstable_by(at, |x, y| x.0.total_cmp(&y.0)).1 .0;
        if tenth <= TORN {
            return Ok(());
        }
        let &(most, k) = st.iter().max_by(|x, y| x.0.total_cmp(&y.0)).expect("some springs");
        let q = self.p[k];
        Err(Error(format!(
            "{who}: stopped {t:.2} s into its fall: a tenth of its weave is stretched more than {:.0}% (up to {:.0}%, at [{:.3}, {:.3}, {:.3}]{}), so it would come out a stretched wad after a long time; it is caught between things that pull it apart: does it start in something (a wall, a beam), or is it pinned through or across something?",
            tenth * 100.0,
            most * 100.0,
            q.x,
            q.y,
            q.z,
            what(q).map(|w| format!(", by {w}")).unwrap_or_default()
        )))
    }

    /// Last, points all over each triangle (not only the beads and edge middles)
    /// pushed out of the scene: a triangle bent over a sharp edge (a table's)
    /// cuts its corner by a few millimeters.
    fn clear(&mut self, on_thin: &[bool]) {
        const AT: [[f32; 3]; 7] = [
            [1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0],
            [0.6, 0.2, 0.2],
            [0.2, 0.6, 0.2],
            [0.2, 0.2, 0.6],
            [0.5, 0.5, 0.0],
            [0.0, 0.5, 0.5],
            [0.5, 0.0, 0.5],
        ];
        let s2: [f32; 7] = AT.map(|w| w.iter().map(|x| x * x).sum());
        let mut lambda = vec![0.0f32; self.cons.len()];
        let dt = 1.0 / 60.0 / SUB as f32;
        for round in 0..30 {
            let pts: Vec<Vec3> = self.tris.iter().flat_map(|t| AT.iter().map(move |w| (t, w))).map(|(t, w)| self.p[t[0]] * w[0] + self.p[t[1]] * w[1] + self.p[t[2]] * w[2]).collect();
            let hits = self.contact(&pts);
            let mut mv: std::collections::BTreeMap<usize, Vec3> = Default::default();
            for (m, h) in hits.iter().enumerate() {
                let Some((nrm, depth, _)) = *h else { continue };
                if depth <= self.half * 0.02 {
                    continue;
                }
                let (t, a) = (self.tris[m / AT.len()], m % AT.len());
                for i in 0..3 {
                    let want = nrm * depth * (AT[a][i] / s2[a]);
                    let e = mv.entry(t[i]).or_insert(Vec3::ZERO);
                    if want.length_squared() > e.length_squared() {
                        *e = want;
                    }
                }
            }
            if mv.is_empty() {
                break;
            }
            for (k, m) in mv {
                if self.inv[k] > 0.0 {
                    self.p[k] += m;
                }
            }
            // The beads next to one pushed off a sharp corner follow it (it
            // alone moved, and the spring to the next bead came out 20% long).
            // Only in the first rounds: the pushes after settle it out of the
            // scene (with springs to the end, a tablecloth sank 4.5 mm into
            // the table: the springs pulled it back in each round). Beads on a
            // thin part (a pencil's tip, a sharp corner) hold still meanwhile:
            // the springs pulled the cloth back over a tip, which pokes between
            // the points above.
            if round < 10 {
                let inv = self.inv.clone();
                for (k, &on) in on_thin.iter().enumerate() {
                    if on {
                        self.inv[k] = 0.0;
                    }
                }
                lambda.iter_mut().for_each(|l| *l = 0.0);
                for r in 0..4 {
                    self.springs(&mut lambda, dt, r % 2 == 1);
                }
                self.inv = inv;
            }
        }
    }

    /// One round over the springs, front to back or (`back`) back to front: a
    /// round passes a pull all the way along the cloth in the way it goes, so
    /// rounds both ways pass it both ways.
    fn springs(&mut self, lambda: &mut [f32], dt: f32, back: bool) {
        let all: Vec<usize> = (0..self.cons.len()).collect();
        self.springs_of(&all, lambda, dt, back);
    }

    /// The springs within two rings of beads of a weave spring stretched more
    /// than `TAUT`.
    fn taut(&self) -> Vec<usize> {
        self.taut_near(TAUT).0
    }

    /// `taut` (for springs longer than `over` times their rest), and the beads
    /// those springs join.
    fn taut_near(&self, over: f32) -> (Vec<usize>, Vec<bool>) {
        let n = self.p.len();
        let mut near = vec![false; n];
        let mut ring: Vec<usize> = Vec::new();
        for (c, &(a, b, rest, _)) in self.cons.iter().enumerate() {
            if self.weave[c] && self.p[a].distance_squared(self.p[b]) > (rest * over).powi(2) {
                for k in [a, b] {
                    if !near[k] {
                        near[k] = true;
                        ring.push(k);
                    }
                }
            }
        }
        if ring.is_empty() {
            return (Vec::new(), near);
        }
        for _ in 0..2 {
            let mut next = Vec::new();
            for &k in &ring {
                for &(_, o) in &self.around[k] {
                    if !near[o] {
                        near[o] = true;
                        next.push(o);
                    }
                }
            }
            ring = next;
        }
        ((0..self.cons.len()).filter(|&c| near[self.cons[c].0] || near[self.cons[c].1]).collect(), near)
    }

    /// `springs`, for some of them only.
    fn springs_of(&mut self, list: &[usize], lambda: &mut [f32], dt: f32, back: bool) {
        let n = list.len();
        for i in 0..n {
            let c = list[if back { n - 1 - i } else { i }];
            let (a, b, rest, soft) = self.cons[c];
            let wsum = self.inv[a] + self.inv[b];
            if wsum == 0.0 {
                continue;
            }
            let dl = self.p[b] - self.p[a];
            let l = dl.length();
            if l < 1e-9 {
                continue;
            }
            let alpha = soft / (dt * dt);
            let dlam = (-(l - rest) - alpha * lambda[c]) / (wsum + alpha);
            lambda[c] += dlam;
            let corr = dl / l * dlam;
            self.p[a] -= corr * self.inv[a];
            self.p[b] += corr * self.inv[b];
        }
    }

    /// Beads, then points between them, pushed out of the scene.
    fn collide(&mut self, touch: &mut [Touch]) {
        self.collide_some(touch, None);
    }

    /// `collide`, for the beads marked in `only` (and the points next to
    /// them) when given.
    fn collide_some(&mut self, touch: &mut [Touch], only: Option<&[bool]>) {
        let beads: Vec<usize> = match only {
            Some(m) => (0..self.p.len()).filter(|&k| m[k]).collect(),
            None => (0..self.p.len()).collect(),
        };
        let at: Vec<Vec3> = beads.iter().map(|&k| self.p[k]).collect();
        let hits = contact_seen(self.field, self.ground, self.half, &mut self.seen_beads, &beads, &at);
        for (&k, h) in beads.iter().zip(&hits) {
            if let (Some((nrm, depth, pulls)), true) = (h, self.inv[k] > 0.0) {
                self.p[k] += *nrm * *depth;
                touch_at(touch, k, *nrm, *depth, *pulls);
            }
        }
        let which: Vec<usize> = match only {
            Some(_) => touching(&beads, &self.samples_of, self.samples.len()),
            None => (0..self.samples.len()).collect(),
        };
        let pts: Vec<Vec3> = which.iter().map(|&i| &self.samples[i]).map(|(b, wgt)| b.iter().map(|&k| self.p[k]).sum::<Vec3>() * *wgt).collect();
        let hits = contact_seen(self.field, self.ground, self.half, &mut self.seen_samples, &which, &pts);
        for (&m, h) in which.iter().zip(&hits) {
            if let Some((nrm, depth, pulls)) = h {
                let beads = &self.samples[m].0;
                for &k in beads {
                    if self.inv[k] > 0.0 {
                        self.p[k] += *nrm * *depth;
                        touch_at(touch, k, *nrm, *depth, *pulls);
                    }
                }
            }
        }
    }

    /// The scene's thin parts push away the cloth triangles they would pass
    /// through, back toward the side they came from. With `only`, just the
    /// triangles with a bead marked there (the rest have not moved since).
    fn push_squares(&mut self, thin: &ThinGrid, prev: &[Vec3], touch: &mut [Touch], only: Option<&[bool]>) {
        if thin.cells.is_empty() {
            return;
        }
        let half = self.half;
        let cell = thin.cell;
        let tris: Vec<usize> = match only {
            Some(m) => touching(&(0..m.len()).filter(|&k| m[k]).collect::<Vec<_>>(), &self.tris_of, self.tris.len()),
            None => (0..self.tris.len()).collect(),
        };
        // Only the triangles with a thin point in their cell or the next,
        // picked out here: most steps leave few or none, which this thread
        // then does alone. (Handing all 6,000 of a blanket's triangles to the
        // threads each step, to skip nearly all of them there, made the
        // threads wait on each other: with other programs busy, 16 s of a
        // blanket's 40 s fall went to it, for 0.6 s of work.)
        let tris: Vec<usize> = tris
            .into_iter()
            .filter(|&q| {
                let [a, b, cc] = self.tris[q].map(|k| self.p[k]);
                thin.near.contains(&(((a + b + cc) / 3.0) / cell).floor().as_ivec3())
            })
            .collect();
        // Each triangle against the thin points near it (in parallel): the
        // pushes it asks of its beads, and the beads it only touches.
        let found = par_chunks(tris.len(), SELF_CHUNK, |range| {
            let mut pushes: Vec<(usize, Vec3)> = Vec::new();
            let mut near: Vec<(usize, Vec3)> = Vec::new();
            for &q in &tris[range] {
                let tri = self.tris[q];
                let [a, b, cc] = tri.map(|k| self.p[k]);
                let mid = (a + b + cc) / 3.0;
                let c = (mid / cell).floor().as_ivec3();
                // A thin point further from the middle than the corners, twice
                // the thickness and the most a corner moved this step (twice)
                // can neither touch the triangle nor have passed through it.
                let moved = tri.iter().map(|&k| self.p[k].distance_squared(prev[k])).fold(0.0f32, f32::max).sqrt();
                let reach = [a, b, cc].iter().map(|v| v.distance(mid)).fold(0.0f32, f32::max) + half * 2.0 + moved * 2.0;
                let reach2 = reach * reach;
                let nrm = (b - a).cross(cc - a).normalize_or_zero();
                let [pa, pb, pc] = tri.map(|k| prev[k]);
                let pn = (pb - pa).cross(pc - pa).normalize_or_zero();
                // Only the cells (of the 27 round its own) that reach can touch.
                let lo = ((mid - Vec3::splat(reach)) / cell).floor().as_ivec3().max(c - IVec3::ONE);
                let hi = ((mid + Vec3::splat(reach)) / cell).floor().as_ivec3().min(c + IVec3::ONE);
                for dz in lo.z - c.z..=hi.z - c.z {
                    for dy in lo.y - c.y..=hi.y - c.y {
                        for dx in lo.x - c.x..=hi.x - c.x {
                            let Some(list) = thin.cells.get(&(c + IVec3::new(dx, dy, dz))) else { continue };
                            for &o in list {
                                if o.distance_squared(mid) > reach2 {
                                    continue;
                                }
                                // Two thicknesses or more off the triangle's plane, on the
                                // side it was on a step ago: it neither passed through nor
                                // touches (the nearest point lies in the plane, so is at
                                // least that far). Most points round a rail are; the
                                // nearest-point sum for each was most of a canopy's time.
                                let side = (o - a).dot(nrm);
                                if side.abs() >= half * 2.0 && side * (o - pa).dot(pn) > 0.0 {
                                    continue;
                                }
                                // The nearest point of the triangle (not its plane: where the
                                // cloth folds over a bar the fold is nearest, and is lifted).
                                let (closest, bary) = closest_on_triangle(o, a, b, cc);
                                let before = (o - pa).dot(pn);
                                let off = o - closest;
                                let dist = off.length();
                                // Through it: on the other side than a step ago. In the middle
                                // that is enough; at an edge only when the point is mostly in
                                // front of or behind it.
                                let inner = bary.iter().all(|&x| x > 0.02);
                                let front = off.dot(nrm).abs() > dist * 0.5;
                                let crossed = (inner || (front && dist < half * 2.0)) && before * off.dot(nrm) < 0.0;
                                let mv = if crossed {
                                    let sign = if before >= 0.0 { 1.0 } else { -1.0 };
                                    nrm * (-(half + off.dot(nrm).abs()) * sign)
                                } else if dist < half && dist > 1e-7 {
                                    -off / dist * (half - dist)
                                } else {
                                    // Close: still touching, for friction.
                                    if dist < half * 2.0 && dist > 1e-7 {
                                        for (i, &k) in tri.iter().enumerate() {
                                            if bary[i] > 0.25 {
                                                near.push((k, -off / dist));
                                            }
                                        }
                                    }
                                    continue;
                                };
                                // Shared by weight, so the nearest point moves by exactly `mv`.
                                let s2: f32 = bary.iter().map(|x| x * x).sum();
                                for (i, &k) in tri.iter().enumerate() {
                                    pushes.push((k, mv * (bary[i] / s2)));
                                }
                            }
                        }
                    }
                }
            }
            (pushes, near)
        });
        // The biggest push asked of each bead (several points pushing one
        // triangle must not add up).
        let mut mv_of: std::collections::BTreeMap<usize, Vec3> = Default::default();
        for (pushes, near) in &found {
            for &(k, nrm) in near {
                touch_at(touch, k, nrm, 0.0, true);
            }
            for &(k, m) in pushes {
                let e = mv_of.entry(k).or_insert(Vec3::ZERO);
                if m.length_squared() > e.length_squared() {
                    *e = m;
                }
            }
        }
        // A tip pushes a few beads only, and the springs cannot follow within the
        // step: the neighbours along the weave move by a share of the push too.
        let own: Vec<(usize, Vec3)> = mv_of.iter().map(|(&k, &m)| (k, m)).collect();
        for (k, m) in own {
            let dir = m.normalize_or_zero();
            for &(c, o) in &self.around[k] {
                if !self.weave[c] {
                    continue;
                }
                let want = m.length() * SPREAD;
                let e = mv_of.entry(o).or_insert(Vec3::ZERO);
                let has = e.dot(dir);
                if want > has {
                    *e += dir * (want - has);
                }
            }
        }
        for (k, mv) in mv_of {
            if self.inv[k] > 0.0 {
                self.p[k] += mv;
                touch_at(touch, k, mv.normalize_or_zero(), mv.length(), true);
            }
        }
    }

    /// The cloth keeps out of itself: a bead that went through one of the
    /// cloth's own triangles (not its neighbours') goes back to its side, and
    /// one closer than the thickness is pushed off.
    fn keep_apart(&mut self, own: &SelfNear, prev: &[Vec3]) {
        let gap = self.half * 2.0;
        let n = self.p.len();
        // Each bead against the triangles near it (in parallel): the moves
        // asked of it and of the triangles' beads.
        let found = par_chunks(n, SELF_CHUNK, |range| {
            let mut asks: Vec<(usize, Vec3)> = Vec::new();
            for k in range {
                for &q in own.of(k) {
                    let tri = self.tris[q as usize];
                    let [a, b, c] = tri.map(|v| self.p[v]);
                    let (near, bary) = closest_on_triangle(self.p[k], a, b, c);
                    let off = self.p[k] - near;
                    let dist = off.length();
                    if dist > own.reach {
                        continue;
                    }
                    let nrm = (b - a).cross(c - a).normalize_or_zero();
                    let [pa, pb, pc] = tri.map(|v| prev[v]);
                    let pn = (pb - pa).cross(pc - pa).normalize_or_zero();
                    let before = (prev[k] - pa).dot(pn);
                    let now = off.dot(nrm);
                    let inner = bary.iter().all(|&x| x > 1e-3);
                    // The whole move needed, bead and triangle together.
                    let need = if inner && before * now < 0.0 {
                        nrm * (gap * before.signum() - now)
                    } else if dist < gap && inner {
                        let side = if now != 0.0 { now.signum() } else { before.signum() };
                        nrm * (gap * side - now)
                    } else if dist < gap && dist > 1e-7 {
                        off / dist * (gap - dist)
                    } else {
                        continue;
                    };
                    let tri_free = tri.iter().any(|&v| self.inv[v] > 0.0);
                    let share = match (self.inv[k] > 0.0, tri_free) {
                        (true, true) => 0.5,
                        (true, false) => 1.0,
                        (false, true) => 0.0,
                        (false, false) => continue,
                    };
                    asks.push((k, need * share));
                    let s2: f32 = bary.iter().map(|x| x * x).sum();
                    for (i, &v) in tri.iter().enumerate() {
                        asks.push((v, -need * (1.0 - share) * (bary[i] / s2)));
                    }
                }
            }
            asks
        });
        let mut mv = vec![Vec3::ZERO; n];
        let mut count = vec![0u16; n];
        for asks in &found {
            for &(k, m) in asks {
                mv[k] += m;
                count[k] += 1;
            }
        }
        for k in 0..n {
            if count[k] > 0 && self.inv[k] > 0.0 {
                self.p[k] += mv[k] / count[k] as f32;
            }
        }
    }

    /// Each touching bead pressed on along the way out of the scene at the bead
    /// itself, not at the point between beads that touched: round a rod each
    /// bead its own way (as spokes), so the cloth's turn over it presses, as a
    /// rope's round a post does.
    fn press_ways(&mut self, touch: &mut [Touch]) {
        let e = (self.half * 0.25).max(1e-4);
        // A bead that has hardly moved since it was measured keeps the way out
        // found then (see `Seen`).
        let mut ks: Vec<usize> = Vec::new();
        for k in 0..touch.len() {
            if !matches!(touch[k], Some((_, _, true))) {
                continue;
            }
            let s = &self.seen_beads;
            let kept = if s.ok[k] && s.nrm[k] != Vec3::ZERO && self.p[k].distance(s.at[k]) <= e * SEEN_MOVE {
                Some(s.nrm[k])
            } else {
                self.pressed_at[k].filter(|(at, _)| self.p[k].distance(*at) <= e * SEEN_MOVE).map(|(_, n)| n)
            };
            match kept {
                Some(n) => {
                    if let (Some(t), true) = (touch[k].as_mut(), n != Vec3::ZERO) {
                        t.0 = n;
                    }
                }
                None => ks.push(k),
            }
        }
        if ks.is_empty() {
            return;
        }
        let mut gp = Vec::with_capacity(ks.len() * 6);
        for &k in &ks {
            for a in [Vec3::X, Vec3::Y, Vec3::Z] {
                gp.push(self.p[k] + a * e);
                gp.push(self.p[k] - a * e);
            }
        }
        let mut gd = vec![0.0f32; gp.len()];
        eval_step(self.field, &gp, &mut gd);
        for (m, &k) in ks.iter().enumerate() {
            let q = &gd[m * 6..m * 6 + 6];
            let nrm = Vec3::new(q[0] - q[1], q[2] - q[3], q[4] - q[5]).normalize_or_zero();
            self.pressed_at[k] = Some((self.p[k], nrm));
            if let (Some(t), true) = (touch[k].as_mut(), nrm != Vec3::ZERO) {
                t.0 = nrm;
            }
        }
    }

    /// This step's sideways move taken back, up to `mu` times how hard the bead
    /// presses: by the push that kept it out, or by the pull of its springs into
    /// what it touches, whichever is more (cloth over a rail is pressed on by the
    /// pull of its sides). Both grow with the step squared, so the grip does not
    /// depend on the number of steps; a bead pulled less than that stops dead.
    fn friction(&mut self, touch: &[Touch], prev: &[Vec3], lambda: &[f32]) {
        for k in 0..self.p.len() {
            let Some((nrm, depth, pulls)) = touch[k] else {
                self.pressed[k] = 0.0;
                self.stuck[k] = false;
                continue;
            };
            if self.inv[k] == 0.0 {
                continue;
            }
            let pull = if pulls {
                let f: Vec3 = self.around[k]
                    .iter()
                    // All of them, those bent round a point between beads too:
                    // pressed on along the way out at the bead (`press_ways`),
                    // a bead at a rod's side is pressed by the turn there.
                    // (Leaving those out, for a table's edge, made the grip on
                    // a rod hang on the spacing: 2:1 at friction 0.5 slid off
                    // with beads 2.5 cm apart, 8:1 held with 1.5.)
                    .filter(|&&(c, _)| self.weave[c])
                    .map(|&(c, o)| (self.p[o] - self.p[k]).normalize_or_zero() * (-lambda[c]))
                    .sum();
                (-f.dot(nrm)).max(0.0)
            } else {
                0.0
            };
            // How hard it presses jumps from step to step (the springs do not
            // settle within one): a bead resting on a rod slipped a little on each
            // weak step and crept off. The press fades over some steps instead.
            // Only the pull lasts: a push out of something is a knock, not a
            // press (cloth that swung into a table's edge stuck to it).
            let held = pull.max(self.pressed[k] * PRESS_FADE);
            self.pressed[k] = held;
            let press = depth.max(held);
            let v = self.p[k] - prev[k];
            let side = v - nrm * v.dot(nrm);
            let len = side.length();
            let mu = if self.stuck[k] { self.mu * STILL } else { self.mu };
            if self.stuck[k] {
                // Held: back to where it stuck, while that is within the grip
                // (a held bead slipped a little on each weak step, and over
                // seconds a towel crept off its rod: now a weak step's slip is
                // taken back on the next).
                let off = self.p[k] - self.anchor[k];
                let back = off - nrm * off.dot(nrm);
                if back.length() <= mu * press {
                    self.p[k] -= back;
                    continue;
                }
            }
            if len > 0.0 {
                self.p[k] -= side * (mu * press / len).min(1.0);
            }
            self.stuck[k] = len <= mu * press;
            self.anchor[k] = self.p[k];
        }
    }
}

/// The scene's thin points by grid cell (a cell as wide as one and a half
/// bead spacings, so the triangles near a point are in its cell or the next).
struct ThinGrid {
    cell: f32,
    cells: FastMap<IVec3, Vec<Vec3>>,
    /// The cells with a thin point in them or in a cell next to them.
    near: FastSet<IVec3>,
}

impl ThinGrid {
    fn new(points: &[Vec3], cell: f32) -> ThinGrid {
        let mut cells: FastMap<IVec3, Vec<Vec3>> = FastMap::default();
        for &o in points {
            cells.entry((o / cell).floor().as_ivec3()).or_default().push(o);
        }
        let mut near: FastSet<IVec3> = FastSet::default();
        for c in cells.keys() {
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        near.insert(*c + IVec3::new(dx, dy, dz));
                    }
                }
            }
        }
        ThinGrid { cell, cells, near }
    }
}

/// The cloth's own triangles by grid cell, each in the cell of its middle;
/// the cells are big enough that every triangle within `reach` of a point is
/// in the point's cell or the next.
#[derive(Default)]
struct SelfGrid {
    cells: FastMap<IVec3, Vec<u32>>,
    cell: f32,
    reach: f32,
    /// Each triangle's middle and how far its corners are from it: a point
    /// further than that and `reach` from the middle is not near it.
    mids: Vec<Vec3>,
    radii: Vec<f32>,
    /// The few widest triangles (wider by half than all but a fiftieth: pulled
    /// long over a pole's tip),
    /// looked at from every point instead of setting the cells' size (with
    /// one of them a whole awning was in a few cells: 43 s of 122).
    big: Vec<u32>,
}

impl SelfGrid {
    fn build(&mut self, p: &[Vec3], tris: &[[usize; 3]], reach: f32) {
        self.cells.clear();
        self.reach = reach;
        self.mids = tris.iter().map(|t| (p[t[0]] + p[t[1]] + p[t[2]]) / 3.0).collect();
        self.radii = tris.iter().zip(&self.mids).map(|(t, m)| t.iter().map(|&k| p[k].distance(*m)).fold(0.0f32, f32::max)).collect();
        let mut sorted = self.radii.clone();
        let at = sorted.len() * 49 / 50;
        let wide = match sorted.len() {
            0 => 0.0,
            n => *sorted.select_nth_unstable_by(at.min(n - 1), f32::total_cmp).1 * 1.5,
        };
        self.cell = (wide + reach).max(1e-6);
        self.big.clear();
        for (q, m) in self.mids.iter().enumerate() {
            if self.radii[q] > wide {
                self.big.push(q as u32);
            } else {
                self.cells.entry((*m / self.cell).floor().as_ivec3()).or_default().push(q as u32);
            }
        }
    }
}

/// The items (of `n`) that any of `beads` is part of (`of`), in order.
fn touching(beads: &[usize], of: &[Vec<u32>], n: usize) -> Vec<usize> {
    let mut hit = vec![false; n];
    let mut out = Vec::new();
    for &k in beads {
        for &i in &of[k] {
            if !hit[i as usize] {
                hit[i as usize] = true;
                out.push(i as usize);
            }
        }
    }
    out.sort_unstable();
    out
}

/// `f` over `0..n` cut into runs of `chunk`, in parallel, in order.
fn par_chunks<R: Send>(n: usize, chunk: usize, f: impl Fn(std::ops::Range<usize>) -> R + Sync + Send) -> Vec<R> {
    let runs: Vec<std::ops::Range<usize>> = (0..n.div_ceil(chunk)).map(|i| i * chunk..((i + 1) * chunk).min(n)).collect();
    if runs.len() <= 1 {
        return runs.into_iter().map(f).collect();
    }
    crate::par::par_map(&runs, |r| f(r.clone()))
}

/// Beads in each parallel job of the cloth's steps. Big on purpose: a step
/// takes a millisecond or so, and a job handed to each of many threads
/// thousands of times a second waited on the slowest of them (with other
/// programs busy, the cloth's own checks took 20 to 50 times their work).
const SELF_CHUNK: usize = 4096;

/// The field at `pts`, on this thread when they are few, else in runs of
/// `SELF_CHUNK` (not the field's own runs of 512: a step's 18,000 points
/// went to every thread, and with other programs busy each step waited on
/// the slowest; the same numbers either way).
fn eval_step(field: &Field, pts: &[Vec3], out: &mut [f32]) {
    if pts.len() <= SELF_CHUNK {
        field.probe().eval_many(pts, out);
    } else {
        let parts = par_chunks(pts.len(), SELF_CHUNK, |r| {
            let mut d = vec![0.0f32; r.len()];
            field.probe().eval_many(&pts[r], &mut d);
            d
        });
        for (o, d) in out.chunks_mut(SELF_CHUNK).zip(parts) {
            o.copy_from_slice(&d);
        }
    }
}

/// How far (in spacings) a bead may move before the cloth's own triangles
/// near it are found again.
const SELF_SLACK: f32 = 0.15;

/// The cloth's own triangles near each bead (not those next to it in the
/// weave), kept until some bead has moved `slack` since they were found: a
/// triangle within `reach` of a bead now was within `reach` and twice the
/// slack of it then, so the same triangles are looked at as when they were
/// found anew each step (a cloth lying still found them once, not 2,880
/// times in 3 s).
#[derive(Default)]
struct SelfNear {
    grid: SelfGrid,
    reach: f32,
    slack: f32,
    /// Where the beads were when the triangles were found.
    at: Vec<Vec3>,
    /// Each bead's triangles: `tris[start[k]..start[k + 1]]`.
    start: Vec<u32>,
    tris: Vec<u32>,
}

impl SelfNear {
    fn stale(&self, p: &[Vec3]) -> bool {
        let s2 = self.slack * self.slack;
        self.at.len() != p.len() || p.iter().zip(&self.at).any(|(a, b)| a.distance_squared(*b) > s2)
    }

    fn of(&self, k: usize) -> &[u32] {
        &self.tris[self.start[k] as usize..self.start[k + 1] as usize]
    }

    fn rebuild(&mut self, p: &[Vec3], tris: &[[usize; 3]], nx: usize, reach: f32, slack: f32) {
        self.reach = reach;
        self.slack = slack;
        let wide = reach + slack * 2.0;
        self.grid.build(p, tris, wide);
        let own = &self.grid;
        let found = par_chunks(p.len(), SELF_CHUNK, |range| {
            let mut count: Vec<u32> = Vec::with_capacity(range.len());
            let mut list: Vec<u32> = Vec::new();
            let mut cand: Vec<u32> = Vec::new();
            for k in range {
                let (ki, kj) = (k % nx, k / nx);
                let c = (p[k] / own.cell).floor().as_ivec3();
                cand.clear();
                for dz in -1..=1 {
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            if let Some(l) = own.cells.get(&(c + IVec3::new(dx, dy, dz))) {
                                cand.extend_from_slice(l);
                            }
                        }
                    }
                }
                cand.extend_from_slice(&own.big);
                let before = list.len();
                for &q in &cand {
                    let r = own.radii[q as usize] + wide;
                    if p[k].distance_squared(own.mids[q as usize]) > r * r {
                        continue;
                    }
                    let tri = tris[q as usize];
                    if tri.iter().any(|&v| (v % nx).abs_diff(ki) <= 1 && (v / nx).abs_diff(kj) <= 1) {
                        continue;
                    }
                    let [a, b, cc] = tri.map(|v| p[v]);
                    if closest_on_triangle(p[k], a, b, cc).0.distance_squared(p[k]) <= wide * wide {
                        list.push(q);
                    }
                }
                count.push((list.len() - before) as u32);
            }
            (count, list)
        });
        self.start.clear();
        self.start.push(0);
        self.tris.clear();
        for (count, list) in found {
            for c in count {
                let last = *self.start.last().unwrap();
                self.start.push(last + c);
            }
            self.tris.extend_from_slice(&list);
        }
        self.at.clear();
        self.at.extend_from_slice(p);
    }
}

/// A cloth's mesh made straight from its surface (object space): a skin on each
/// side, half the thickness out along the surface's normal, and a strip round
/// the rim. Exact and quick: meshed through the field and simplified, a cloth
/// this thin came out with flipped patches and holes on its flat parts.
pub fn sheet_mesh(points: &[Vec3], tris: &[[u32; 3]], half: f32, field: &Field) -> crate::mesh::Mesh {
    let n = points.len();
    let mut nrm = vec![Vec3::ZERO; n];
    for t in tris {
        let [a, b, c] = t.map(|k| points[k as usize]);
        let f = (b - a).cross(c - a);
        for &k in t {
            nrm[k as usize] += f;
        }
    }
    let nrm: Vec<Vec3> = nrm.into_iter().map(|v| v.normalize_or(Vec3::Y)).collect();
    let mut pos: Vec<Vec3> = Vec::with_capacity(n * 2);
    let mut normals: Vec<Vec3> = Vec::with_capacity(n * 2);
    for k in 0..n {
        pos.push(points[k] + nrm[k] * half);
        normals.push(nrm[k]);
    }
    for k in 0..n {
        pos.push(points[k] - nrm[k] * half);
        normals.push(-nrm[k]);
    }
    let mut idx: Vec<u32> = Vec::with_capacity(tris.len() * 6);
    let m = n as u32;
    for t in tris {
        idx.extend([t[0], t[1], t[2]]);
        idx.extend([t[0] + m, t[2] + m, t[1] + m]);
    }
    // The rim: edges of one triangle only, each a strip from the top skin to the
    // bottom one, facing out (away from the triangle's third corner).
    let mut count: HashMap<(u32, u32), u32> = HashMap::new();
    for t in tris {
        for e in 0..3 {
            let (a, b) = (t[e], t[(e + 1) % 3]);
            *count.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    for t in tris {
        for e in 0..3 {
            let (a, b) = (t[e], t[(e + 1) % 3]);
            if count[&(a.min(b), a.max(b))] != 1 {
                continue;
            }
            // Top a, bottom a, top b, bottom b (sharing the skins' corners, so
            // the mesh stays closed; export splits the normals at the sharp rim).
            idx.extend([a, a + m, b, b, a + m, b + m]);
        }
    }
    let mut probe = field.probe();
    let samples: Vec<crate::sdf::Sample> = pos.iter().map(|&p| probe.sample(p)).collect();
    let face_materials = idx.chunks_exact(3).map(|t| samples[t[0] as usize].m).collect();
    crate::mesh::Mesh {
        positions: pos.iter().map(|v| v.to_array()).collect(),
        normals: normals.iter().map(|v| v.to_array()).collect(),
        colors: samples.iter().map(|s| s.c.to_array()).collect(),
        materials: samples.iter().map(|s| s.m).collect(),
        indices: idx,
        face_materials,
        face_regions: Vec::new(),
    }
}

#[cfg(test)]
mod torn {
    use super::*;

    /// A sheet pulled to twice its size is stopped with an error saying where;
    /// one at its size is not.
    #[test]
    fn a_cloth_pulled_apart_is_stopped() {
        let field = crate::mesh::field_over(&crate::sdf::Sdf::Empty, &Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)), 0.05);
        let (n, s) = (10usize, 0.05f32);
        let at = |k: usize, f: f32| Vec3::new((k % n) as f32 * s * f, 0.5, (k / n) as f32 * s * f);
        let sheet = |f: f32| Sim::new(&field, (0..n * n).map(|k| at(k, f)).collect(), vec![1.0; n * n], n, n, s, s, 0.003, 0.4, false);
        assert!(sheet(1.0).not_torn(0.2, "c", &|_| None).is_ok());
        let e = sheet(2.0).not_torn(0.2, "c: cloth", &|_| Some("rod".into())).unwrap_err().0;
        assert!(e.starts_with("c: cloth: stopped 0.20 s into its fall") && e.contains("100%") && e.contains("by rod"), "{e}");
    }
}
