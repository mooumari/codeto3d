//! Strands: hair, fur, grass, a brush's bristles, tassels. Thin curves grown
//! from a surface, following guide curves written in code.
//!
//! How a set of strands is made (all in the object's own space):
//!
//! 1. Roots: points spread at random over the `on` surface, only where the
//!    `where` shape is (thinning out over `fade` at its edge). Random points
//!    near the surface are moved onto it along the field's slope.
//! 2. Each strand follows the guides near its root: the guides' shapes are
//!    blended by distance (the nearest few, smoothly, so no seams), each turned
//!    to stand on the strand's own root as it stood on its own. With `gather`
//!    the tips move over to the guides' own tips (hair pulled into a tail).
//! 3. Length: each strand is cut a little shorter at random.
//! 4. Curls or waves, the same for a whole clump unless `random` says not.
//! 5. Clumps: the strands of a clump are pulled toward its middle strand,
//!    more toward the tips. Each level is its own set of clumps; smaller
//!    clumps are made first, then gathered into the bigger ones.
//! 6. Flyaways stray from their clumps, and frizz adds a fine wiggle.
//! 7. Every point is pushed out of the `on` and `avoid` shapes by the field
//!    (the distance field says how far in and which way is out), so no strand
//!    goes into the body.
//!
//! The same settings always give the same strands, to the bit.

use std::sync::Arc;

use glam::{Quat, Vec3};

use crate::bounds::{self, Aabb};
use crate::ir::{Scene, StrandsDef};
use crate::material::Materials;
use crate::sdf::{self, Sdf};
use crate::tape::{Evaluator, Tape};
use crate::{Error, Result};

/// Points along each strand when not told.
pub const DEFAULT_POINTS: u32 = 16;
/// Root and tip width when not told (meters): a stylized hair, a little
/// thicker than a real one (about 0.07 mm), since there are fewer.
pub const DEFAULT_WIDTH: [f32; 2] = [0.00012, 0.00003];
/// More strands than this is warned about (slow to make and draw, a big file).
pub const MANY_STRANDS: u32 = 300_000;
/// More strands than this is an error.
pub const MOST_STRANDS: u32 = 3_000_000;
/// Guides blended for each strand.
const NEAREST_GUIDES: usize = 4;
/// Samples each guide is cut into (evenly along its length).
const GUIDE_SAMPLES: usize = 48;

/// A set of strands, made.
#[derive(Clone, Debug, Default)]
pub struct Strands {
    /// Points per strand (every strand has as many).
    pub per: usize,
    /// All strands' points, one strand after another, root first (object space).
    pub points: Vec<Vec3>,
    /// Width at each point (meters).
    pub widths: Vec<f32>,
    /// The surface's direction at each root (out of the body).
    pub root_normals: Vec<Vec3>,
    /// Each strand's clump in the biggest level (the index of the clump's
    /// middle strand; u32::MAX without clumps). Hair cards are made from
    /// whole clumps.
    pub clump: Vec<u32>,
    /// The strands' material.
    pub material: u32,
    /// How many were asked for.
    pub asked: u32,
    /// Points that ended inside `on` or `avoid` (the push could not get them out).
    pub inside: usize,
    /// Things that likely look wrong (inspect warnings).
    pub warnings: Vec<String>,
}

impl Strands {
    pub fn count(&self) -> usize {
        if self.per == 0 { 0 } else { self.points.len() / self.per }
    }

    /// One strand's points.
    pub fn strand(&self, i: usize) -> &[Vec3] {
        &self.points[i * self.per..(i + 1) * self.per]
    }

    /// Each strand's length along its points.
    pub fn lengths(&self) -> Vec<f32> {
        (0..self.count()).map(|i| self.strand(i).windows(2).map(|w| w[0].distance(w[1])).sum()).collect()
    }

    pub fn bounds(&self) -> Aabb {
        Aabb::from_points(self.points.iter().copied())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::new();
        let u = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
        let f = |b: &mut Vec<u8>, v: f32| b.extend_from_slice(&v.to_bits().to_le_bytes());
        u(&mut b, self.per as u32);
        u(&mut b, self.count() as u32);
        u(&mut b, self.asked);
        u(&mut b, self.inside as u32);
        let w = serde_json::to_vec(&self.warnings).unwrap_or_default();
        u(&mut b, w.len() as u32);
        b.extend_from_slice(&w);
        for p in &self.points {
            p.to_array().iter().for_each(|&v| f(&mut b, v));
        }
        self.widths.iter().for_each(|&v| f(&mut b, v));
        for p in &self.root_normals {
            p.to_array().iter().for_each(|&v| f(&mut b, v));
        }
        self.clump.iter().for_each(|&v| u(&mut b, v));
        b
    }

    fn from_bytes(b: &[u8]) -> Option<Strands> {
        let mut at = 0usize;
        let mut u = || -> Option<u32> {
            let v = u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?);
            at += 4;
            Some(v)
        };
        let per = u()? as usize;
        let n = u()? as usize;
        let asked = u()?;
        let inside = u()? as usize;
        let wl = u()? as usize;
        let warnings: Vec<String> = serde_json::from_slice(b.get(at..at + wl)?).ok()?;
        at += wl;
        let mut floats = |k: usize| -> Option<Vec<f32>> {
            let s = b.get(at..at + k * 4)?;
            at += k * 4;
            Some(s.chunks_exact(4).map(|c| f32::from_bits(u32::from_le_bytes(c.try_into().unwrap()))).collect())
        };
        let pts = floats(n * per * 3)?;
        let widths = floats(n * per)?;
        let normals = floats(n * 3)?;
        let clump: Vec<u32> = b.get(at..at + n * 4)?.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        if at + n * 4 != b.len() {
            return None;
        }
        Some(Strands {
            per,
            points: pts.chunks_exact(3).map(Vec3::from_slice).collect(),
            widths,
            root_normals: normals.chunks_exact(3).map(Vec3::from_slice).collect(),
            clump,
            material: 0,
            asked,
            inside,
            warnings,
        })
    }
}

/// A random number in 0..1 from three numbers (splitmix64): the same numbers
/// always give the same result, so the strands come out the same each time.
fn rnd(seed: u64, i: u64, salt: u64) -> f32 {
    let mix = |mut z: u64| {
        z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let h = mix(seed ^ mix(i ^ mix(salt.wrapping_mul(0x2545_F491_4F6C_DD1D))));
    (h >> 40) as f32 / (1u64 << 24) as f32
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A compiled field to ask distances and directions of.
struct Field {
    tape: Tape,
    eps: f32,
}

impl Field {
    fn new(s: &Sdf, eps: f32) -> Field {
        Field { tape: Tape::compile(s), eps }
    }
}

/// Moves `p` onto the surface of the field (a few steps along its slope).
fn onto(ev: &mut Evaluator, p: Vec3, eps: f32) -> (Vec3, Vec3, f32) {
    let mut p = p;
    let mut n = Vec3::Y;
    let mut d = 0.0;
    for _ in 0..6 {
        d = ev.eval(p);
        let g = ev.gradient(p, eps);
        let gl = g.length();
        if gl < 1e-6 {
            break;
        }
        n = g / gl;
        p -= n * (d / gl.max(0.2));
        if d.abs() < eps * 0.1 {
            break;
        }
    }
    let g = ev.gradient(p, eps).normalize_or(n);
    (p, g, d)
}

/// A curve cut into evenly spaced samples (by length along it).
fn resample(pts: &[Vec3], n: usize) -> (Vec<Vec3>, f32) {
    let mut cum = vec![0.0f32];
    for w in pts.windows(2) {
        cum.push(cum.last().unwrap() + w[0].distance(w[1]));
    }
    let total = *cum.last().unwrap();
    let mut out = Vec::with_capacity(n);
    let mut seg = 0;
    for k in 0..n {
        let s = total * k as f32 / (n - 1) as f32;
        while seg + 2 < cum.len() && cum[seg + 1] < s {
            seg += 1;
        }
        let span = (cum[seg + 1] - cum[seg]).max(1e-12);
        let f = ((s - cum[seg]) / span).clamp(0.0, 1.0);
        out.push(pts[seg].lerp(pts[seg + 1], f));
    }
    (out, total)
}

/// A point `t` (0 root .. 1 tip) along evenly spaced samples; past 1 it goes
/// on straight along the last piece.
fn at(s: &[Vec3], t: f32) -> Vec3 {
    let n = s.len() - 1;
    if t >= 1.0 {
        let d = s[n] - s[n - 1];
        return s[n] + d * ((t - 1.0) * n as f32);
    }
    let x = t.max(0.0) * n as f32;
    let i = (x.floor() as usize).min(n - 1);
    s[i].lerp(s[i + 1], x - i as f32)
}

/// The point at length `len` along a polyline (its end past it).
fn at_length(pts: &[Vec3], len: f32) -> Vec3 {
    let mut left = len.max(0.0);
    for w in pts.windows(2) {
        let l = w[0].distance(w[1]);
        if left <= l {
            return w[0].lerp(w[1], if l > 0.0 { left / l } else { 0.0 });
        }
        left -= l;
    }
    *pts.last().unwrap()
}

fn length(pts: &[Vec3]) -> f32 {
    pts.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// Directions across a strand at each point (two, at right angles to it and
/// each other), turning as little as they can along it; the first starts
/// along `n` (the root's normal).
fn frames(pts: &[Vec3], n: Vec3) -> Vec<(Vec3, Vec3, Vec3)> {
    let m = pts.len();
    let mut out = Vec::with_capacity(m);
    let mut b1 = n;
    for j in 0..m {
        let t = if j + 1 < m { pts[j + 1] - pts[j] } else { pts[j] - pts[j - 1] };
        let t = t.normalize_or(Vec3::Y);
        let mut b = b1 - t * t.dot(b1);
        if b.length_squared() < 1e-12 {
            b = t.any_orthonormal_vector();
        }
        b1 = b.normalize();
        out.push((t, b1, t.cross(b1)));
    }
    out
}

/// A guide, ready to follow.
struct Guide {
    /// Evenly spaced samples, root first.
    s: Vec<Vec3>,
    /// Where it meets the root surface, and the surface's direction there.
    root: Vec3,
    n: Vec3,
}

/// Distinct (by text) strand sets made in this run: render, build and inspect
/// ask more than once.
static MADE: std::sync::Mutex<Vec<(Vec<u8>, Arc<Strands>)>> = std::sync::Mutex::new(Vec::new());

/// The strands of an object, made or kept from before. `material`: the
/// object's own (used when the strands name none).
pub fn make(def: &StrandsDef, scene: &Scene, mats: &Materials, material: u32, path: &str) -> Result<Arc<Strands>> {
    let mat = match &def.material {
        Some(id) => mats.id(id).map_err(|e| Error(format!("{path}: strands: {e}")))?,
        None => material,
    };
    // What the strands depend on: their settings and the shared shapes they
    // may name (not the material: it is set after).
    let mut text = serde_json::to_vec(&StrandsDef { material: None, ..def.clone() }).unwrap_or_default();
    let defs = serde_json::to_vec(&scene.defs).unwrap_or_default();
    text.extend_from_slice(&defs);
    {
        let made = MADE.lock().unwrap();
        if let Some((_, s)) = made.iter().find(|(t, _)| *t == text) {
            let mut s = (**s).clone();
            s.material = mat;
            return Ok(Arc::new(s));
        }
    }
    let t = crate::Watch::start();
    let at_key = crate::kept::key(&[b"strands 1", &text]);
    let (mut s, kept) = match at_key.as_deref().and_then(crate::kept::load_bytes).and_then(|b| Strands::from_bytes(&b)) {
        Some(s) => (s, true),
        None => {
            let s = grow(def, scene, mats, path)?;
            if let Some(k) = &at_key {
                crate::kept::save_bytes(k, &s.to_bytes());
            }
            (s, false)
        }
    };
    if std::env::var_os("CODETO3D_TIMES").is_some() {
        eprintln!("  strands {} ({}) {:.2} s{}", s.count(), path, t.secs(), if kept { " (kept from before)" } else { "" });
    }
    {
        let mut made = MADE.lock().unwrap();
        if made.len() > 16 {
            made.remove(0);
        }
        made.push((text, Arc::new(s.clone())));
    }
    s.material = mat;
    Ok(Arc::new(s))
}

/// Checks the settings that are quick to check (before anything slow).
fn check(def: &StrandsDef, path: &str) -> Result<()> {
    let bad = |m: String| Err(Error(format!("{path}: strands: {m}")));
    if def.count == 0 {
        return bad("count must be at least 1".into());
    }
    if def.count > MOST_STRANDS {
        return bad(format!("count {} is more than {MOST_STRANDS}: use fewer, wider strands", def.count));
    }
    if def.guides.is_empty() {
        return bad("give at least one guide (a list of points from root to tip)".into());
    }
    for (i, g) in def.guides.iter().enumerate() {
        if g.len() < 2 {
            return bad(format!("guide {i} has {} point(s): it needs at least 2 (root to tip)", g.len()));
        }
        if g.iter().flatten().any(|v| !v.is_finite()) {
            return bad(format!("guide {i} has a point that is not a number"));
        }
        let (_, l) = resample(&g.iter().map(|&p| Vec3::from(p)).collect::<Vec<_>>(), 2);
        if !(l > 0.0) {
            return bad(format!("guide {i} has no length (all its points are the same)"));
        }
    }
    let points = def.points.unwrap_or(DEFAULT_POINTS);
    if !(2..=256).contains(&points) {
        return bad(format!("points must be from 2 to 256, got {points}"));
    }
    let w = def.width.unwrap_or(DEFAULT_WIDTH);
    if !(w[0] > 0.0 && w[1] >= 0.0 && w[0].is_finite() && w[1].is_finite()) {
        return bad(format!("width must be [root, tip] in meters, root more than 0, got {w:?}"));
    }
    let unit = |n: &str, v: Option<f32>| -> Result<()> {
        match v {
            Some(v) if !(0.0..=1.0).contains(&v) => bad(format!("{n} must be from 0 to 1, got {v}")),
            _ => Ok(()),
        }
    };
    let meters = |n: &str, v: Option<f32>| -> Result<()> {
        match v {
            Some(v) if !(v >= 0.0 && v.is_finite()) => bad(format!("{n} must be 0 or more (meters), got {v}")),
            _ => Ok(()),
        }
    };
    unit("lengthRandom", def.length_random)?;
    unit("gather", def.gather)?;
    meters("fade", def.fade)?;
    meters("frizz", def.frizz)?;
    meters("gap", def.gap)?;
    if let Some(l) = def.length {
        if !(l > 0.0 && l <= 10.0) {
            return bad(format!("length must be more than 0 (a share of the guides' length; 1 is as long), at most 10, got {l}"));
        }
    }
    for (i, c) in def.clumps.iter().enumerate() {
        if c.count == 0 {
            return bad(format!("clumps[{i}].count must be at least 1"));
        }
        unit(&format!("clumps[{i}].tightness"), c.tightness)?;
        unit(&format!("clumps[{i}].random"), c.random)?;
        if let Some(s) = c.shape {
            if !(s > 0.0 && s <= 10.0) {
                return bad(format!("clumps[{i}].shape must be more than 0 (1: even along the strand), at most 10, got {s}"));
            }
        }
    }
    if let Some(c) = &def.curl {
        meters("curl.radius", Some(c.radius))?;
        if !(c.every > 0.0 && c.every.is_finite()) {
            return bad(format!("curl.every must be more than 0 (meters of strand per turn), got {}", c.every));
        }
        unit("curl.random", c.random)?;
    }
    if let Some(f) = &def.flyaways {
        unit("flyaways.share", Some(f.share))?;
        meters("flyaways.amount", Some(f.amount))?;
    }
    Ok(())
}

/// Makes the strands (see the module's notes).
fn grow(def: &StrandsDef, scene: &Scene, mats: &Materials, path: &str) -> Result<Strands> {
    check(def, path)?;
    let mut ctx = sdf::Ctx::new(&scene.defs, mats);
    let compile = |n: &crate::ir::Node, what: &str, ctx: &mut sdf::Ctx| sdf::compile(n, ctx, sdf::Inherit::default(), &format!("{path}: strands {what}"));
    let on = compile(&def.on, "on", &mut ctx)?;
    let region = def.region.as_ref().map(|n| compile(n, "where", &mut ctx)).transpose()?;
    let avoid = def.avoid.as_ref().map(|n| compile(n, "avoid", &mut ctx)).transpose()?;
    let on_b = bounds::bounds(&on);
    if on_b.is_empty() {
        return Err(Error(format!("{path}: strands: the `on` shape is empty")));
    }
    let scale = on_b.size().max_element().max(1e-6);
    let eps = scale * 1e-4;
    let on_f = Field::new(&on, eps);
    let region_f = region.as_ref().map(|r| Field::new(r, eps));
    let all = match &avoid {
        Some(a) => Sdf::Union { children: vec![on.clone(), a.clone()], k: 0.0 },
        None => on.clone(),
    };
    let all_f = Field::new(&all, eps);
    let seed = def.seed.unwrap_or(0) as u64;
    let per = def.points.unwrap_or(DEFAULT_POINTS) as usize;
    let width = def.width.unwrap_or(DEFAULT_WIDTH);
    let gap = def.gap.unwrap_or(width[0].max(scale * 0.002));
    let mut warnings = Vec::new();
    if def.count > MANY_STRANDS {
        warnings.push(format!(
            "strands: {} strands is a lot: slow to make and draw, and a big file ({} MB). Fewer, wider strands (width) usually read the same",
            def.count,
            (def.count as f64 * per as f64 * 24.0 / 1e6).round()
        ));
    }

    // ---- 1. roots ----
    let fade = def.fade.unwrap_or(0.0);
    let shell = scale / 48.0;
    let mut sample_box = on_b.expand(shell);
    if let Some(r) = &region {
        sample_box = sample_box.intersect(&bounds::bounds(r).expand(fade + shell));
    }
    let mut roots: Vec<(Vec3, Vec3)> = Vec::new();
    if !sample_box.is_empty() {
        const BATCH: usize = 4096;
        let want = def.count as usize;
        let mut next_batch = 0u64;
        let mut tried = 0usize;
        // A round of batches at once; more rounds while roots are missing.
        loop {
            let round: Vec<u64> = (next_batch..next_batch + 64).collect();
            next_batch += 64;
            let found = crate::par::par_map_init(
                &round,
                || (Evaluator::new(&on_f.tape), region_f.as_ref().map(|r| Evaluator::new(&r.tape))),
                |(ev, rev), &k| {
                    let cands: Vec<Vec3> = (0..BATCH as u64)
                        .map(|j| {
                            let i = k * BATCH as u64 + j;
                            sample_box.min + sample_box.size() * Vec3::new(rnd(seed, i, 1), rnd(seed, i, 2), rnd(seed, i, 3))
                        })
                        .collect();
                    let mut d = vec![0.0; BATCH];
                    ev.eval_many(&cands, &mut d);
                    let mut out = Vec::new();
                    for (j, (&c, &dj)) in cands.iter().zip(&d).enumerate() {
                        if dj.abs() > shell {
                            continue;
                        }
                        let (p, n, left) = onto(ev, c, on_f.eps);
                        if left.abs() > shell * 0.05 {
                            continue;
                        }
                        let i = k * BATCH as u64 + j as u64;
                        if let Some(rev) = rev.as_mut() {
                            let w = rev.eval(p);
                            let keep = if fade > 0.0 { (-w / fade).clamp(0.0, 1.0) } else if w <= 0.0 { 1.0 } else { 0.0 };
                            if keep <= 0.0 || (keep < 1.0 && rnd(seed, i, 4) > keep) {
                                continue;
                            }
                        }
                        out.push((p, n));
                    }
                    out
                },
            );
            tried += round.len() * BATCH;
            for f in found {
                roots.extend(f);
            }
            if roots.len() >= want {
                roots.truncate(want);
                break;
            }
            // Nothing in the first round: no root surface there. Else go on
            // until about as many as asked, up to a limit of tries.
            if roots.is_empty() || tried > 40_000_000 {
                break;
            }
        }
    }
    if roots.is_empty() {
        warnings.push(format!(
            "strands: no roots: the `on` surface{} was not found (is `on` the right shape, in the object's own space?)",
            if region.is_some() { " inside `where`" } else { "" }
        ));
        return Ok(Strands { per, asked: def.count, warnings, ..Default::default() });
    }
    if roots.len() < def.count as usize {
        warnings.push(format!(
            "strands: only {} of {} roots found: the `on` surface inside `where` is very small",
            roots.len(),
            def.count
        ));
    }
    let n = roots.len();

    // ---- guides ----
    let guides: Vec<Guide> = {
        let mut ev = Evaluator::new(&on_f.tape);
        def.guides
            .iter()
            .map(|g| {
                let pts: Vec<Vec3> = g.iter().map(|&p| Vec3::from(p)).collect();
                let (s, _) = resample(&pts, GUIDE_SAMPLES);
                let (root, nrm, _) = onto(&mut ev, s[0], on_f.eps);
                Guide { s, root, n: nrm }
            })
            .collect()
    };
    for (i, (g, d)) in guides.iter().zip(&def.guides).enumerate() {
        let len = length(&g.s);
        let off = g.root.distance(Vec3::from(d[0]));
        if off > len * 0.3 && off > gap * 4.0 {
            warnings.push(format!(
                "strands: guide {i} starts {} from the `on` surface ({} long): guides should start at the roots",
                crate::inspect::sig(off),
                crate::inspect::sig(len)
            ));
        }
    }
    // How far apart the guides stand: blends are softened over about this.
    let spacing = if guides.len() > 1 {
        let mut s = 0.0;
        for (i, g) in guides.iter().enumerate() {
            s += guides.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, h)| g.root.distance(h.root)).fold(f32::INFINITY, f32::min);
        }
        s / guides.len() as f32
    } else {
        scale
    };
    let soft = spacing * 0.35;

    // ---- clumps: which clump each strand is in, per level ----
    // Smaller clumps (more of them) first, then gathered into the bigger.
    let mut levels: Vec<&crate::ir::ClumpDef> = def.clumps.iter().collect();
    levels.sort_by(|a, b| b.count.cmp(&a.count));
    let root_pos: Vec<Vec3> = roots.iter().map(|r| r.0).collect();
    let members: Vec<Vec<u32>> = levels.iter().enumerate().map(|(li, c)| clump_centers(&root_pos, &roots, c.count as usize, seed ^ (0x51 + li as u64 * 7919))).collect();

    // ---- 2-4. each strand from the guides, its length, curls ----
    let gather = def.gather.unwrap_or(0.0);
    let length_scale = def.length.unwrap_or(1.0);
    let length_random = def.length_random.unwrap_or(0.15);
    let curl = def.curl.clone();
    let biggest = members.last();
    let idx: Vec<usize> = (0..n).collect();
    let mut curves: Vec<Vec<Vec3>> = crate::par::par_map(&idx, |&i| {
        let (r, nrm) = roots[i];
        // The nearest guides, weighted so a guide's weight falls to 0 just as
        // it stops being among the nearest (no seams between strands).
        let mut near: Vec<(f32, usize)> = guides.iter().enumerate().map(|(k, g)| (g.root.distance_squared(r), k)).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let cut = near.get(NEAREST_GUIDES).map_or(0.0, |&(d, _)| 1.0 / (d + soft * soft));
        let mut ws: Vec<(f32, usize)> = near
            .iter()
            .take(NEAREST_GUIDES)
            .map(|&(d, k)| {
                // Guides on the far side of the body (facing away) count little.
                let facing = ((guides[k].n.dot(nrm) + 1.0) * 0.5).powi(4);
                ((1.0 / (d + soft * soft) - cut).max(0.0) * facing, k)
            })
            .collect();
        let total: f32 = ws.iter().map(|w| w.0).sum();
        if total <= 1e-20 {
            ws = vec![(1.0, near[0].1)];
        } else {
            ws.iter_mut().for_each(|w| w.0 /= total);
        }
        let turns: Vec<Quat> = ws.iter().map(|&(_, k)| Quat::from_rotation_arc(guides[k].n, nrm)).collect();
        let point = |t: f32| -> Vec3 {
            let mut own = r;
            let mut theirs = Vec3::ZERO;
            for (&(w, k), q) in ws.iter().zip(&turns) {
                let g = &guides[k];
                let p = at(&g.s, t);
                own += *q * (p - g.s[0]) * w;
                theirs += p * w;
            }
            let pull = gather * smoothstep(0.0, 1.0, t.min(1.0));
            own + (theirs - own) * pull
        };
        let len = length_scale * (1.0 - length_random * rnd(seed, i as u64, 11));
        let mut pts: Vec<Vec3> = (0..per).map(|j| point(len * j as f32 / (per - 1) as f32)).collect();
        if let Some(c) = &curl {
            if c.radius > 0.0 {
                // A clump curls together (its phase), unless `random`.
                let group = biggest.map_or(i as u64, |m| m[i] as u64);
                let phase = std::f32::consts::TAU * (rnd(seed, group, 12) + c.random.unwrap_or(0.0) * rnd(seed, i as u64, 13));
                let fr = frames(&pts, nrm);
                let mut s = 0.0;
                let base = pts.clone();
                for j in 1..per {
                    s += base[j].distance(base[j - 1]);
                    let a = std::f32::consts::TAU * s / c.every + phase;
                    let grow = smoothstep(0.0, c.every * 0.5, s);
                    let (_, b1, b2) = fr[j];
                    let d = if c.flat { b2 * a.sin() } else { b1 * a.cos() + b2 * a.sin() };
                    pts[j] = base[j] + d * (c.radius * grow);
                }
            }
        }
        pts
    });

    // ---- 5. clumps ----
    let fly_share = def.flyaways.as_ref().map_or(0.0, |f| f.share);
    let flyaway: Vec<bool> = (0..n).map(|i| fly_share > 0.0 && rnd(seed, i as u64, 21) < fly_share).collect();
    for (li, c) in levels.iter().enumerate() {
        let tight = c.tightness.unwrap_or(0.8);
        let shape = c.shape.unwrap_or(0.7);
        let random = c.random.unwrap_or(0.3);
        let of = &members[li];
        let snapshot = curves.clone();
        curves = crate::par::par_map(&idx, |&i| {
            let center = of[i] as usize;
            let mut pts = snapshot[i].clone();
            if center == i {
                return pts;
            }
            let c = &snapshot[center];
            let (ls, lc) = (length(&pts), length(c));
            let squeeze = if ls > lc && ls > 0.0 { lc / ls } else { 1.0 };
            let mut tau = tight * (1.0 - random * rnd(seed, i as u64, 31 + li as u64));
            if flyaway[i] {
                tau *= 0.2;
            }
            let mut s = 0.0;
            let orig = pts.clone();
            for j in 1..per {
                s += orig[j].distance(orig[j - 1]);
                let t = j as f32 / (per - 1) as f32;
                let target = at_length(c, s * squeeze);
                pts[j] = orig[j] + (target - orig[j]) * (tau * t.powf(shape));
            }
            pts
        });
    }

    // ---- 6. flyaways and frizz, 7. out of the body ----
    let frizz = def.frizz.unwrap_or(0.0);
    let fly_amount = def.flyaways.as_ref().map_or(0.0, |f| f.amount);
    let results = crate::par::par_map_init(
        &idx,
        || Evaluator::new(&all_f.tape),
        |ev, &i| {
            let nrm = roots[i].1;
            let mut pts = curves[i].clone();
            let fr = frames(&pts, nrm);
            let r = |salt: u64| rnd(seed, i as u64, salt);
            let wiggle = frizz + if flyaway[i] { fly_amount * 0.12 } else { 0.0 };
            if wiggle > 0.0 || flyaway[i] {
                // A smooth random wiggle: two waves across the strand each way.
                let ph = [r(41), r(42), r(43), r(44)].map(|v| v * std::f32::consts::TAU);
                let fq = [2.0 + 3.0 * r(45), 5.0 + 5.0 * r(46)];
                let stray = if flyaway[i] {
                    let a = r(47) * std::f32::consts::TAU;
                    let (_, b1, b2) = fr[per - 1];
                    (b1 * a.cos() + b2 * a.sin() + nrm * 0.7).normalize_or(nrm)
                } else {
                    Vec3::ZERO
                };
                let base = pts.clone();
                for j in 1..per {
                    let t = j as f32 / (per - 1) as f32;
                    let (_, b1, b2) = fr[j];
                    let w1 = (fq[0] * t * std::f32::consts::TAU + ph[0]).sin() * 0.6 + (fq[1] * t * std::f32::consts::TAU + ph[1]).sin() * 0.4;
                    let w2 = (fq[0] * t * std::f32::consts::TAU + ph[2]).sin() * 0.6 + (fq[1] * t * std::f32::consts::TAU + ph[3]).sin() * 0.4;
                    let mut d = (b1 * w1 + b2 * w2) * (wiggle * t);
                    if flyaway[i] {
                        d += stray * (fly_amount * t.powf(1.6));
                    }
                    pts[j] = base[j] + d;
                }
            }
            // Out of the body: each point at least `gap` outside, pushed along
            // the field's slope; part of each push is passed on to the next
            // point, so the strand bends away smoothly instead of kinking.
            let mut d = vec![0.0; per];
            for _ in 0..4 {
                ev.eval_many(&pts, &mut d);
                let mut moved = false;
                let mut carry = Vec3::ZERO;
                for j in 1..per {
                    pts[j] += carry;
                    carry = Vec3::ZERO;
                    if d[j] < gap {
                        let g = ev.gradient(pts[j], all_f.eps);
                        let gl = g.length();
                        let dir = if gl > 1e-6 { g / gl } else { nrm };
                        let now = ev.eval(pts[j]);
                        if now < gap {
                            let push = dir * ((gap - now) / gl.clamp(0.3, 1.0));
                            pts[j] += push;
                            carry = push * 0.5;
                            moved = true;
                        }
                    }
                }
                if !moved {
                    break;
                }
            }
            ev.eval_many(&pts, &mut d);
            let inside = d[1..].iter().filter(|&&v| v < 0.0).count();
            (pts, inside)
        },
    );
    let mut points = Vec::with_capacity(n * per);
    let mut inside = 0;
    for (p, k) in results {
        points.extend(p);
        inside += k;
    }
    if inside * 100 > points.len().max(1) {
        warnings.push(format!(
            "strands: {inside} of {} points stayed inside `on` or `avoid` (the push out could not free them): a guide likely runs deep inside the body",
            points.len()
        ));
    }
    let widths: Vec<f32> = (0..n)
        .flat_map(|_| (0..per).map(move |j| {
            let t = j as f32 / (per - 1) as f32;
            width[0] + (width[1] - width[0]) * t.powf(1.5)
        }))
        .collect();
    let clump = match members.last() {
        Some(m) => m.clone(),
        None => vec![u32::MAX; n],
    };
    Ok(Strands {
        per,
        points,
        widths,
        root_normals: roots.iter().map(|r| r.1).collect(),
        clump,
        material: 0,
        asked: def.count,
        inside,
        warnings,
    })
}

/// Picks `count` clump middles among the roots (at random) and puts each
/// root in the clump of the nearest middle (preferring middles on the same
/// side of the body). Returns, for each root, its middle's index.
fn clump_centers(pos: &[Vec3], roots: &[(Vec3, Vec3)], count: usize, seed: u64) -> Vec<u32> {
    let n = pos.len();
    let count = count.clamp(1, n);
    // A partial shuffle: the first `count` are the middles.
    let mut order: Vec<u32> = (0..n as u32).collect();
    for k in 0..count {
        let j = k + ((rnd(seed, k as u64, 1) * (n - k) as f32) as usize).min(n - k - 1);
        order.swap(k, j);
    }
    let centers: Vec<u32> = order[..count].to_vec();
    // A grid over the middles, to find the nearest quickly.
    let b = Aabb::from_points(centers.iter().map(|&c| pos[c as usize]));
    let cell = {
        let s = b.size().max(Vec3::splat(1e-6));
        // About two middles per cell on a surface.
        let area = (s.x * s.y + s.y * s.z + s.z * s.x).max(1e-12);
        (area / count as f32 * 2.0).sqrt().max(s.max_element() / 256.0)
    };
    let key = |p: Vec3| -> (i32, i32, i32) {
        let q = ((p - b.min) / cell).floor();
        (q.x as i32, q.y as i32, q.z as i32)
    };
    let mut grid: std::collections::HashMap<(i32, i32, i32), Vec<u32>> = Default::default();
    for &c in &centers {
        grid.entry(key(pos[c as usize])).or_default().push(c);
    }
    let idx: Vec<usize> = (0..n).collect();
    crate::par::par_map(&idx, |&i| {
        let p = pos[i];
        let k = key(p);
        let mut best = (f32::INFINITY, u32::MAX);
        let mut ring: i32 = 0;
        loop {
            for dx in -ring..=ring {
                for dy in -ring..=ring {
                    for dz in -ring..=ring {
                        if dx.abs().max(dy.abs()).max(dz.abs()) != ring {
                            continue;
                        }
                        if let Some(list) = grid.get(&(k.0 + dx, k.1 + dy, k.2 + dz)) {
                            for &c in list {
                                let q = &roots[c as usize];
                                // A middle facing away is as if farther.
                                let away = (1.0 - q.1.dot(roots[i].1)).max(0.0);
                                let d = q.0.distance_squared(p) * (1.0 + 4.0 * away);
                                if d < best.0 || (d == best.0 && c < best.1) {
                                    best = (d, c);
                                }
                            }
                        }
                    }
                }
            }
            // Found one, and the next ring cannot hold a nearer one.
            if best.1 != u32::MAX && (ring as f32 * cell) * (ring as f32 * cell) > best.0 {
                break;
            }
            ring += 1;
            if ring > 512 {
                break;
            }
        }
        best.1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_is_even() {
        let (s, l) = resample(&[Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0)], 5);
        assert!((l - 2.0).abs() < 1e-6);
        assert!(s[2].distance(Vec3::X) < 1e-6);
        assert!(at(&s, 1.5).distance(Vec3::new(1.0, 2.0, 0.0)) < 1e-5);
    }

    #[test]
    fn bytes_round_trip() {
        let s = Strands {
            per: 2,
            points: vec![Vec3::ZERO, Vec3::X],
            widths: vec![0.1, 0.05],
            root_normals: vec![Vec3::Y],
            clump: vec![0],
            material: 0,
            asked: 3,
            inside: 1,
            warnings: vec!["w".into()],
        };
        let b = Strands::from_bytes(&s.to_bytes()).unwrap();
        assert_eq!(b.points, s.points);
        assert_eq!(b.warnings, s.warnings);
        assert_eq!(b.asked, 3);
    }
}
