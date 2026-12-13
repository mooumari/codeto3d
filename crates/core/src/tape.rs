//! The compiled form of a shape: a flat list of instructions (a "tape").
//!
//! - Point evaluation runs the tape over batches of points (low dispatch cost).
//! - Interval evaluation runs it over a whole box of space and returns a range
//!   guaranteed to contain every value inside the box. If the range excludes 0,
//!   the box provably contains no surface.
//! - While doing that, it records which side of each min/max dominates the
//!   whole box. `specialize` then drops the parts that cannot matter there,
//!   producing a shorter tape valid inside that box. A model with hundreds of
//!   parts only evaluates the few parts near each region.

use std::f32::consts::{PI, TAU};

use glam::{Mat3, Vec3};

use crate::interval::Interval;
use crate::noise::noise3;
use crate::prim::Prim;
use crate::sdf::{smax, smin, Sample, Sdf};

pub const FAR: f32 = 1e9;
/// |noise3| never exceeds this (each gradient term is at most 2, blended convexly).
const NOISE_BOUND: f32 = 2.0;
/// The noise changes by at most this much per unit of distance (in its own
/// space, after the frequency): measured about 3.5 at worst, with room to spare.
const NOISE_SLOPE: f32 = 4.5;

/// The range of `noise3(p * freq, seed)` over the box `b`: its value at the
/// middle, give or take the slope times the half diagonal (never more than
/// [`NOISE_BOUND`]). Without this every box near a bumpy surface looked as if
/// the surface could be anywhere in the bumps' height, however small the box,
/// and searches near it (a stone slid onto bumpy ground) split boxes down to
/// the finest size everywhere.
fn noise_range(b: [Interval; 3], freq: f32, seed: u32) -> Interval {
    let all = Interval::new(-NOISE_BOUND, NOISE_BOUND);
    let lo = Vec3::new(b[0].lo, b[1].lo, b[2].lo) * freq;
    let hi = Vec3::new(b[0].hi, b[1].hi, b[2].hi) * freq;
    // Far out (or unbounded) the floats are too coarse to trust the middle.
    if !(lo.is_finite() && hi.is_finite()) || lo.abs().max(hi.abs()).max_element() > 1e5 {
        return all;
    }
    let mid = (lo + hi) * 0.5;
    // The rounding of the middle and of the noise's own arithmetic: a little extra.
    let r = (hi - lo).length() * 0.5 * NOISE_SLOPE + 1e-4 + mid.abs().max_element() * 1e-6 * NOISE_SLOPE;
    if r >= NOISE_BOUND {
        return all;
    }
    let n = noise3(mid, seed);
    Interval::new((n - r).max(-NOISE_BOUND), (n + r).min(NOISE_BOUND))
}

/// Points per batch in `eval_many`.
pub const BATCH: usize = 64;

pub const BOTH: u8 = 0;
pub const LEFT: u8 = 1;
pub const RIGHT: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comb {
    /// Smooth union.
    Min,
    /// Smooth intersection.
    Max,
    /// Smooth subtraction of `b` from `a` (keeps `a`'s color).
    Sub,
    /// `a`'s shape, painted with `b`'s color and material where `b` is inside.
    Paint,
    /// Paint whose whole look fades out softly over `k` beyond `b` (feather).
    Feather,
}

#[derive(Clone, Debug)]
pub enum Op {
    // ---- point ops: read point register `src`, write `dst` ----
    Transform { src: u32, dst: u32, inv_rot: Mat3, t: Vec3, inv_s: Vec3 },
    Mirror { src: u32, dst: u32, axes: [bool; 3] },
    Repeat { src: u32, dst: u32, spacing: Vec3, count: Vec3 },
    RadialRepeat { src: u32, dst: u32, count: f32, phase: f32 },
    Twist { src: u32, dst: u32, k: f32 },
    Bend { src: u32, dst: u32, k: f32 },
    Lift { src: u32, dst: u32, map: std::sync::Arc<crate::surface::LiftMap> },
    /// Where each point came from under a warp's moves and scales.
    Warp { src: u32, dst: u32, warp: std::sync::Arc<crate::warp::Warp> },
    // ---- value ops: write value register `out` ----
    Prim { p: u32, out: u32, prim: Prim, c: Vec3, m: u32 },
    Combine { a: u32, b: u32, out: u32, kind: Comb, k: f32 },
    Scale { a: u32, out: u32, s: f32 },
    Round { a: u32, out: u32, r: f32 },
    Shell { a: u32, out: u32, t: f32 },
    Displace { a: u32, p: u32, out: u32, amp: f32, freq: f32, seed: u32 },
    /// `a` swollen by a warp's swell brushes, read at the point `p`.
    Swell { a: u32, p: u32, out: u32, warp: std::sync::Arc<crate::warp::Warp> },
    /// A shell on `a`'s surface over a range of angles (see `band`).
    Band { a: u32, p: u32, out: u32, band: std::sync::Arc<crate::band::Band> },
    Far { out: u32 },
    /// `a`'s shape with one color and material all over: a shape used again in
    /// another material is worked out once.
    Recolor { a: u32, out: u32, c: Vec3, m: u32 },
}

#[derive(Clone, Debug)]
pub struct Tape {
    pub ops: Vec<Op>,
    pub n_points: usize,
    pub n_values: usize,
    pub out: u32,
    /// Per value: read by more than one op (a shape used in several places).
    shared: Vec<bool>,
    /// The ops a distance needs, in order: not those only working out where
    /// paint goes (a rocket's panel lines and lettering made every distance
    /// check of its plain body five times the work).
    dist: Vec<u32>,
}

/// The ops (by index) that the distance at `out` reads.
fn distance_ops(ops: &[Op], out: u32, n_points: usize, n_values: usize) -> Vec<u32> {
    let mut need_v = vec![false; n_values];
    let mut need_p = vec![false; n_points];
    if let Some(n) = need_v.get_mut(out as usize) {
        *n = true;
    }
    let mut keep = Vec::new();
    for (i, op) in ops.iter().enumerate().rev() {
        let used = match op {
            Op::Transform { src, dst, .. }
            | Op::Mirror { src, dst, .. }
            | Op::Repeat { src, dst, .. }
            | Op::RadialRepeat { src, dst, .. }
            | Op::Twist { src, dst, .. }
            | Op::Bend { src, dst, .. }
            | Op::Lift { src, dst, .. }
            | Op::Warp { src, dst, .. } => {
                let u = std::mem::take(&mut need_p[*dst as usize]);
                if u {
                    need_p[*src as usize] = true;
                }
                u
            }
            Op::Prim { p, out, .. } => {
                let u = std::mem::take(&mut need_v[*out as usize]);
                if u {
                    need_p[*p as usize] = true;
                }
                u
            }
            Op::Combine { a, b, out, kind, .. } => {
                let u = std::mem::take(&mut need_v[*out as usize]);
                if u {
                    need_v[*a as usize] = true;
                    if !matches!(kind, Comb::Paint | Comb::Feather) {
                        need_v[*b as usize] = true;
                    }
                }
                u
            }
            Op::Scale { a, out, .. } | Op::Round { a, out, .. } | Op::Shell { a, out, .. } | Op::Recolor { a, out, .. } => {
                let u = std::mem::take(&mut need_v[*out as usize]);
                if u {
                    need_v[*a as usize] = true;
                }
                u
            }
            Op::Displace { a, p, out, .. } | Op::Band { a, p, out, .. } | Op::Swell { a, p, out, .. } => {
                let u = std::mem::take(&mut need_v[*out as usize]);
                if u {
                    need_v[*a as usize] = true;
                    need_p[*p as usize] = true;
                }
                u
            }
            Op::Far { out } => std::mem::take(&mut need_v[*out as usize]),
        };
        if used {
            keep.push(i as u32);
        }
    }
    keep.reverse();
    keep
}

// ---------------------------------------------------------------------------
// Compilation
// ---------------------------------------------------------------------------

/// What `emit` made: the value register, an id for its shape (the same for the
/// same shape in other colors), and its color and material when one covers it all.
#[derive(Clone, Copy)]
struct V {
    r: u32,
    g: u32,
    col: Option<Col>,
}

/// A color and material, exactly (as bits, so it can be a key).
type Col = ([u32; 3], u32);

fn col(c: Vec3, m: u32) -> Col {
    ([c.x.to_bits(), c.y.to_bits(), c.z.to_bits()], m)
}

/// A key for an op and its settings, by hashing its debug text (no copy of the
/// text is kept: a polygon's points can be long). Two hashes make a clash of
/// different shapes practically impossible.
fn key(parts: std::fmt::Arguments) -> u128 {
    use std::hash::Hasher;
    struct W(std::collections::hash_map::DefaultHasher, std::collections::hash_map::DefaultHasher);
    impl std::fmt::Write for W {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            self.0.write(s.as_bytes());
            self.1.write(s.as_bytes());
            self.1.write_u8(0x5a);
            Ok(())
        }
    }
    let mut w = W(Default::default(), Default::default());
    w.1.write_u64(0x9e37_79b9_7f4a_7c15);
    let _ = std::fmt::write(&mut w, parts);
    ((w.0.finish() as u128) << 64) | w.1.finish() as u128
}

/// Builds the tape, working out each thing once: the same shape at the same
/// point (a shape used again, as a ref or a variable) reuses the first one's
/// result, and in another color or material it only gets recolored.
#[derive(Default)]
struct Builder {
    ops: Vec<Op>,
    np: u32,
    nv: u32,
    /// Point op (with its input register) -> the register it wrote.
    points: std::collections::HashMap<u128, u32>,
    /// Shape key -> shape id.
    shapes: std::collections::HashMap<u128, u32>,
    /// (shape id, color) -> register, for shapes of one color.
    colored: std::collections::HashMap<(u32, Col), u32>,
    /// Shape id -> the first register with that shape in one color.
    first_colored: std::collections::HashMap<u32, u32>,
    /// Shape id + exact inputs -> register, for shapes of several colors.
    mixed: std::collections::HashMap<u128, u32>,
}

impl Builder {
    fn p(&mut self) -> u32 {
        self.np += 1;
        self.np - 1
    }
    fn v(&mut self) -> u32 {
        self.nv += 1;
        self.nv - 1
    }

    /// A point op reading `src`: the register it writes (an earlier one if the
    /// same op on the same point was already made).
    fn point(&mut self, k: u128, make: impl FnOnce(u32) -> Op) -> u32 {
        if let Some(&d) = self.points.get(&k) {
            return d;
        }
        let dst = self.p();
        self.ops.push(make(dst));
        self.points.insert(k, dst);
        dst
    }

    /// A value op. `shape`: its shape key (inputs by shape id); `exact`: its
    /// inputs by register (used when it has several colors).
    fn value(&mut self, shape: u128, c: Option<Col>, exact: u128, make: impl FnOnce(u32) -> Op) -> V {
        let n = self.shapes.len() as u32;
        let g = *self.shapes.entry(shape).or_insert(n);
        match c {
            Some(cc) => {
                if let Some(&r) = self.colored.get(&(g, cc)) {
                    return V { r, g, col: c };
                }
                // The same shape in another single color: copy it, recolored.
                let other = self.first_colored.get(&g).copied();
                let out = self.v();
                match other {
                    Some(a) => {
                        let cv = Vec3::new(f32::from_bits(cc.0[0]), f32::from_bits(cc.0[1]), f32::from_bits(cc.0[2]));
                        self.ops.push(Op::Recolor { a, out, c: cv, m: cc.1 })
                    }
                    None => self.ops.push(make(out)),
                }
                self.colored.insert((g, cc), out);
                self.first_colored.entry(g).or_insert(out);
                V { r: out, g, col: c }
            }
            None => {
                let k = key(format_args!("{g} {exact}"));
                if let Some(&r) = self.mixed.get(&k) {
                    return V { r, g, col: None };
                }
                let out = self.v();
                self.ops.push(make(out));
                self.mixed.insert(k, out);
                V { r: out, g, col: None }
            }
        }
    }

    fn far(&mut self) -> V {
        self.value(key(format_args!("far")), None, 0, |out| Op::Far { out })
    }

    fn prim(&mut self, p: u32, prim: &Prim, c: Vec3, m: u32) -> V {
        self.value(key(format_args!("prim {p} {prim:?}")), Some(col(c, m)), 0, |out| Op::Prim { p, out, prim: prim.clone(), c, m })
    }

    fn combine(&mut self, a: V, b: V, kind: Comb, k: f32) -> V {
        // A subtraction keeps the base's color; the others mix both sides'.
        let c = match kind {
            Comb::Sub => a.col,
            _ => a.col.filter(|_| a.col == b.col),
        };
        let shape = key(format_args!("comb {kind:?} {k:?} {} {}", a.g, b.g));
        self.value(shape, c, key(format_args!("{} {}", a.r, b.r)), |out| Op::Combine { a: a.r, b: b.r, out, kind, k })
    }

    /// An op on one value that keeps its color.
    fn unary(&mut self, a: V, what: std::fmt::Arguments, make: impl FnOnce(u32, u32) -> Op) -> V {
        let shape = key(format_args!("{what} {}", a.g));
        self.value(shape, a.col, key(format_args!("{}", a.r)), |out| make(a.r, out))
    }

    fn fold(&mut self, children: &[Sdf], p: u32, kind: Comb, k: f32) -> V {
        let Some((first, rest)) = children.split_first() else {
            return self.far();
        };
        let mut acc = self.emit(first, p);
        for ch in rest {
            let b = self.emit(ch, p);
            acc = self.combine(acc, b, kind, k);
        }
        acc
    }

    fn emit(&mut self, s: &Sdf, p: u32) -> V {
        match s {
            Sdf::Empty => self.far(),
            Sdf::Prim { prim, c, m } => self.prim(p, prim, *c, *m),
            Sdf::Slice { n, off, child } => {
                // Subtracting the half space beyond the plane: the child keeps its
                // color, and specialization can drop the cut where it cannot matter.
                let a = self.emit(child, p);
                let (c, m) = (crate::color::DEFAULT_COLOR, crate::material::DEFAULT_MATERIAL);
                let b = self.prim(p, &Prim::HalfSpace { n: *n, off: *off }, c, m);
                self.combine(a, b, Comb::Sub, 0.0)
            }
            Sdf::Named { child, .. } => self.emit(child, p),
            Sdf::Picture { base, .. } => self.emit(base, p),
            Sdf::Union { children, k } => self.fold(children, p, Comb::Min, *k),
            Sdf::Intersect { children, k } => self.fold(children, p, Comb::Max, *k),
            Sdf::Paint { base, region, k, soft } => {
                let a = self.emit(base, p);
                let b = self.emit(region, p);
                self.combine(a, b, if *soft { Comb::Feather } else { Comb::Paint }, *k)
            }
            Sdf::Subtract { base, cut, k } => {
                let a = self.emit(base, p);
                let b = self.emit(cut, p);
                self.combine(a, b, Comb::Sub, *k)
            }
            Sdf::Transform { t, inv_rot, s, s_min, child, .. } => {
                let (inv_rot, inv_s) = (Mat3::from_quat(*inv_rot), s.recip());
                let k = key(format_args!("transform {p} {inv_rot:?} {t:?} {inv_s:?}"));
                let dst = self.point(k, |dst| Op::Transform { src: p, dst, inv_rot, t: *t, inv_s });
                let d = self.emit(child, dst);
                if *s_min == 1.0 {
                    d
                } else {
                    let s = *s_min;
                    self.unary(d, format_args!("scale {s:?}"), |a, out| Op::Scale { a, out, s })
                }
            }
            Sdf::Mirror { axes, child } => {
                let dst = self.point(key(format_args!("mirror {p} {axes:?}")), |dst| Op::Mirror { src: p, dst, axes: *axes });
                self.emit(child, dst)
            }
            Sdf::Repeat { spacing, count, child } => {
                let dst = self.point(key(format_args!("repeat {p} {spacing:?} {count:?}")), |dst| Op::Repeat { src: p, dst, spacing: *spacing, count: *count });
                self.emit(child, dst)
            }
            Sdf::RadialRepeat { count, phase, child } => {
                let dst = self.point(key(format_args!("radial {p} {count:?} {phase:?}")), |dst| Op::RadialRepeat { src: p, dst, count: *count, phase: *phase });
                self.emit(child, dst)
            }
            Sdf::Twist { k, child } => {
                let dst = self.point(key(format_args!("twist {p} {k:?}")), |dst| Op::Twist { src: p, dst, k: *k });
                self.emit(child, dst)
            }
            Sdf::Bend { k, child } => {
                let dst = self.point(key(format_args!("bend {p} {k:?}")), |dst| Op::Bend { src: p, dst, k: *k });
                self.emit(child, dst)
            }
            Sdf::Lift { map, child } => {
                let dst = self.point(key(format_args!("lift {p} {map:?}")), |dst| Op::Lift { src: p, dst, map: map.clone() });
                self.emit(child, dst)
            }
            Sdf::Warp { warp, child } => {
                let text = format!("{warp:?}");
                let dst = if warp.moves_points() {
                    let w = warp.clone();
                    self.point(key(format_args!("warp {p} {text}")), |dst| Op::Warp { src: p, dst, warp: w })
                } else {
                    p
                };
                let a = self.emit(child, dst);
                if warp.swells() {
                    let w = warp.clone();
                    self.unary(a, format_args!("swell {p} {text}"), |a, out| Op::Swell { a, p, out, warp: w })
                } else {
                    a
                }
            }
            Sdf::Round { r, child } => {
                let a = self.emit(child, p);
                let r = *r;
                self.unary(a, format_args!("round {r:?}"), |a, out| Op::Round { a, out, r })
            }
            Sdf::Shell { t, child } => {
                let a = self.emit(child, p);
                let t = *t;
                self.unary(a, format_args!("shell {t:?}"), |a, out| Op::Shell { a, out, t })
            }
            Sdf::Displace { amp, freq, seed, child } => {
                let a = self.emit(child, p);
                let (amp, freq, seed) = (*amp, *freq, *seed);
                self.unary(a, format_args!("displace {p} {amp:?} {freq:?} {seed}"), |a, out| Op::Displace { a, p, out, amp, freq, seed })
            }
            Sdf::Band { band, child } => {
                let a = self.emit(child, p);
                let (b2, text) = (band.clone(), format!("{band:?}"));
                self.unary(a, format_args!("band {p} {text}"), |a, out| Op::Band { a, p, out, band: b2 })
            }
        }
    }
}

/// Which values more than one op reads.
fn shared_values(ops: &[Op], n_values: usize) -> Vec<bool> {
    let mut uses = vec![0u8; n_values];
    let mut read = |r: u32| uses[r as usize] = uses[r as usize].saturating_add(1);
    for op in ops {
        match op {
            Op::Combine { a, b, .. } => {
                read(*a);
                read(*b);
            }
            Op::Scale { a, .. } | Op::Round { a, .. } | Op::Shell { a, .. } | Op::Displace { a, .. } | Op::Band { a, .. } | Op::Swell { a, .. } | Op::Recolor { a, .. } => read(*a),
            _ => {}
        }
    }
    uses.into_iter().map(|u| u > 1).collect()
}

impl Tape {
    /// The registers an op reads and writes: (points read, values read, point
    /// written, value written), as places in the op to rewrite.
    fn regs(op: &mut Op) -> (Vec<&mut u32>, Vec<&mut u32>, Option<&mut u32>, Option<&mut u32>) {
        match op {
            Op::Transform { src, dst, .. }
            | Op::Mirror { src, dst, .. }
            | Op::Repeat { src, dst, .. }
            | Op::RadialRepeat { src, dst, .. }
            | Op::Twist { src, dst, .. }
            | Op::Bend { src, dst, .. }
            | Op::Lift { src, dst, .. }
            | Op::Warp { src, dst, .. } => (vec![src], vec![], Some(dst), None),
            Op::Prim { p, out, .. } => (vec![p], vec![], None, Some(out)),
            Op::Combine { a, b, out, .. } => (vec![], vec![a, b], None, Some(out)),
            Op::Scale { a, out, .. } | Op::Round { a, out, .. } | Op::Shell { a, out, .. } | Op::Recolor { a, out, .. } => (vec![], vec![a], None, Some(out)),
            Op::Displace { a, p, out, .. } | Op::Band { a, p, out, .. } | Op::Swell { a, p, out, .. } => (vec![p], vec![a], None, Some(out)),
            Op::Far { out } => (vec![], vec![], None, Some(out)),
        }
    }

    /// Each op's settings (everything but its registers), hashed, by the
    /// register it writes: (points, values). None when a register is written
    /// twice. Cut-down tapes keep the numbering, so their ops can be looked up
    /// here instead of written out again.
    pub fn settings_hashes(&self) -> Option<(Vec<u64>, Vec<u64>)> {
        use std::hash::{Hash, Hasher};
        let (mut pts, mut vals) = (vec![0u64; self.n_points], vec![0u64; self.n_values]);
        let (mut seen_p, mut seen_v) = (vec![false; self.n_points], vec![false; self.n_values]);
        for op in &self.ops {
            let mut op = op.clone();
            let (rp, rv, wp, wv) = Self::regs(&mut op);
            rp.into_iter().chain(rv).for_each(|r| *r = 0);
            let (wp, wv) = (wp.map(|r| std::mem::replace(r, 0)), wv.map(|r| std::mem::replace(r, 0)));
            let mut h = std::collections::hash_map::DefaultHasher::new();
            format!("{op:?}").hash(&mut h);
            let h = h.finish();
            for (w, table, seen) in [(wp, &mut pts, &mut seen_p), (wv, &mut vals, &mut seen_v)] {
                if let Some(w) = w {
                    if std::mem::replace(&mut seen[w as usize], true) {
                        return None;
                    }
                    table[w as usize] = h;
                }
            }
        }
        Some((pts, vals))
    }

    /// A fingerprint of what the tape works out, not of how its registers are
    /// numbered: the same shape compiled within a bigger scene (whose other
    /// parts shift the numbers) gives the same fingerprint. `settings`: the
    /// whole tape's `settings_hashes`, when this is cut down from it.
    pub fn fingerprint(&self, settings: Option<&(Vec<u64>, Vec<u64>)>, h: &mut impl std::hash::Hasher) {
        use std::collections::HashMap;
        use std::hash::Hash;
        // Registers renumbered in the order the ops write them (point 0 is the
        // input point).
        let mut pts: HashMap<u32, u32> = HashMap::from([(0, 0)]);
        let mut vals: HashMap<u32, u32> = HashMap::new();
        let read = |m: &HashMap<u32, u32>, r: u32| m.get(&r).copied().unwrap_or(u32::MAX);
        for op in &self.ops {
            let mut op = op.clone();
            let (rp, rv, wp, wv) = Self::regs(&mut op);
            let own = match (settings, &wp, &wv) {
                (Some((sp, _)), Some(w), _) => sp.get(**w as usize).copied(),
                (Some((_, sv)), _, Some(w)) => sv.get(**w as usize).copied(),
                _ => None,
            };
            for r in rp {
                *r = read(&pts, *r);
            }
            for r in rv {
                *r = read(&vals, *r);
            }
            if let Some(w) = wp {
                let n = pts.len() as u32;
                pts.insert(*w, n);
                *w = n;
            }
            if let Some(w) = wv {
                let n = vals.len() as u32;
                vals.insert(*w, n);
                *w = n;
            }
            match own {
                // Its settings looked up; its registers as renumbered.
                Some(s) => {
                    s.hash(h);
                    let (rp, rv, wp, wv) = Self::regs(&mut op);
                    rp.iter().for_each(|r| (**r).hash(h));
                    rv.iter().for_each(|r| (**r).hash(h));
                    wp.map(|r| *r).hash(h);
                    wv.map(|r| *r).hash(h);
                }
                None => format!("{op:?}").hash(h),
            }
        }
        read(&vals, self.out).hash(h);
    }
}

impl Tape {
    pub fn compile(sdf: &Sdf) -> Tape {
        let mut b = Builder { np: 1, ..Default::default() };
        let out = b.emit(sdf, 0).r;
        let shared = shared_values(&b.ops, b.nv as usize);
        let dist = distance_ops(&b.ops, out, b.np as usize, b.nv as usize);
        Tape { ops: b.ops, n_points: b.np as usize, n_values: b.nv as usize, out, shared, dist }
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Whether narrowing the tape to a box (see `specialize`) can pay: a long
    /// tape, or a short one with a costly piece (an outline of many corners, a
    /// drawing, a cloth sheet, a sticker), which every point would otherwise pay
    /// for even where it cannot matter (a pond cut into a ground far away).
    pub fn worth_narrowing(&self) -> bool {
        self.ops.len() > 8
            || (self.ops.len() > 2
                && self.ops.iter().any(|o| match o {
                    Op::Prim { prim: Prim::Extrude { poly, .. } | Prim::Revolve { poly }, .. } => poly.len() > 16,
                    Op::Prim { prim: Prim::Drawing { .. } | Prim::Sheet { .. } | Prim::Sticker { .. } | Prim::Mesh { .. }, .. } => true,
                    _ => false,
                }))
    }

    /// Number of primitives this tape still evaluates.
    pub fn prim_count(&self) -> usize {
        self.ops.iter().filter(|o| matches!(o, Op::Prim { .. })).count()
    }
}

// ---------------------------------------------------------------------------
// Shared per-op math
// ---------------------------------------------------------------------------

#[inline]
fn map_point(op: &Op, p: Vec3) -> Vec3 {
    match op {
        Op::Transform { inv_rot, t, inv_s, .. } => (*inv_rot * (p - *t)) * *inv_s,
        Op::Mirror { axes, .. } => {
            let mut q = p;
            if axes[0] {
                q.x = q.x.abs();
            }
            if axes[1] {
                q.y = q.y.abs();
            }
            if axes[2] {
                q.z = q.z.abs();
            }
            q
        }
        Op::Repeat { spacing, count, .. } => repeat_point(p, *spacing, *count),
        Op::RadialRepeat { count, phase, .. } => radial_point(p, *count, *phase),
        Op::Twist { k, .. } => {
            let (sn, cs) = (k * p.y).sin_cos();
            Vec3::new(cs * p.x - sn * p.z, p.y, sn * p.x + cs * p.z)
        }
        Op::Bend { k, .. } => {
            let (sn, cs) = (k * p.x).sin_cos();
            Vec3::new(cs * p.x - sn * p.y, sn * p.x + cs * p.y, p.z)
        }
        Op::Lift { map, .. } => map.unlift(p),
        Op::Warp { warp, .. } => warp.back(p),
        _ => unreachable!("not a point op"),
    }
}

#[inline]
pub fn repeat_point(p: Vec3, spacing: Vec3, count: Vec3) -> Vec3 {
    let mut q = p;
    for i in 0..3 {
        let (n, sp) = (count[i], spacing[i]);
        if n > 1.0 && sp > 0.0 {
            let half = (n - 1.0) * 0.5;
            let id = (q[i] / sp + half).round().clamp(0.0, n - 1.0);
            q[i] -= sp * (id - half);
        }
    }
    q
}

/// Wraps an angle into [-pi, pi].
#[inline]
pub(crate) fn wrap_angle(a: f32) -> f32 {
    if a > PI {
        a - TAU
    } else if a < -PI {
        a + TAU
    } else {
        a
    }
}

/// Rotates `p` around Y by a whole number of sectors (360/count degrees) so it lands
/// in the sector centered on the angle `phase` (angles are atan2(z, x)).
#[inline]
pub fn radial_point(p: Vec3, count: f32, phase: f32) -> Vec3 {
    let sector = TAU / count;
    let k = (wrap_angle(p.z.atan2(p.x) - phase) / sector).round();
    if k == 0.0 {
        return p;
    }
    let (sn, cs) = (-k * sector).sin_cos();
    Vec3::new(cs * p.x - sn * p.z, p.y, sn * p.x + cs * p.z)
}

/// A box containing `radial_point` of every point in the box `b`.
fn radial_interval(b: [Interval; 3], count: f32, phase: f32) -> [Interval; 3] {
    let (x, z) = (b[0], b[2]);
    if !x.is_finite() || !z.is_finite() {
        return [Interval::EVERYTHING, b[1], Interval::EVERYTHING];
    }
    let sector = TAU / count;
    let nearest = |i: Interval| if i.contains(0.0) { 0.0 } else { i.lo.abs().min(i.hi.abs()) };
    let farthest = |i: Interval| i.lo.abs().max(i.hi.abs());
    let (rho_min, rho_max) = (nearest(x).hypot(nearest(z)), farthest(x).hypot(farthest(z)));
    let corners = [(x.lo, z.lo), (x.hi, z.lo), (x.lo, z.hi), (x.hi, z.hi)];

    if !(x.contains(0.0) && z.contains(0.0)) {
        // The box sees the axis under less than 180 degrees: find its angle range.
        let center = z.mid().atan2(x.mid());
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for (cx, cz) in corners {
            let a = wrap_angle(cz.atan2(cx) - center);
            lo = lo.min(a);
            hi = hi.max(a);
        }
        let rel = wrap_angle(center - phase);
        // A little slack, so rounding at a sector edge cannot pick a different sector.
        let k0 = ((rel + lo) / sector - 1e-4).round();
        let k1 = ((rel + hi) / sector + 1e-4).round();
        if k0 == k1 {
            if k0 == 0.0 {
                return b;
            }
            // The whole box turns by one rotation.
            let (sn, cs) = (-k0 * sector).sin_cos();
            let (mx, mz, hx, hz) = (x.mid(), z.mid(), x.radius(), z.radius());
            let (cx, cz) = (cs * mx - sn * mz, sn * mx + cs * mz);
            let (ex, ez) = (cs.abs() * hx + sn.abs() * hz, sn.abs() * hx + cs.abs() * hz);
            let e = 1e-6 * (rho_max + 1.0);
            return [Interval::new(cx - ex - e, cx + ex + e), b[1], Interval::new(cz - ez - e, cz + ez + e)];
        }
    }

    // Several sectors (or the axis) inside the box: bound the whole folded wedge.
    let (a0, a1) = (phase - sector * 0.5, phase + sector * 0.5);
    let (mut xmin, mut xmax, mut zmin, mut zmax) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
    let mut add = |px: f32, pz: f32| {
        xmin = xmin.min(px);
        xmax = xmax.max(px);
        zmin = zmin.min(pz);
        zmax = zmax.max(pz);
    };
    for a in [a0, a1] {
        let (sn, cs) = a.sin_cos();
        add(rho_min * cs, rho_min * sn);
        add(rho_max * cs, rho_max * sn);
    }
    for c in [0.0, 0.5 * PI, PI, 1.5 * PI] {
        if (c - a0).rem_euclid(TAU) <= sector {
            let (sn, cs) = (c as f32).sin_cos();
            add(rho_max * cs, rho_max * sn);
        }
    }
    let e = 1e-5 * (rho_max + 1.0);
    [Interval::new(xmin - e, xmax + e), b[1], Interval::new(zmin - e, zmax + e)]
}

fn repeat_interval(x: Interval, sp: f32, n: f32) -> Interval {
    if !(n > 1.0 && sp > 0.0) {
        return x;
    }
    if !x.is_finite() {
        return Interval::EVERYTHING;
    }
    let half = (n - 1.0) * 0.5;
    let id = |v: f32| (v / sp + half).round().clamp(0.0, n - 1.0);
    let off = |i: f32| sp * (i - half);
    let (i0, i1) = (id(x.lo), id(x.hi));
    if i0 == i1 {
        return x.shift(-off(i0));
    }
    // First cell up to its upper edge, last cell from its lower edge; middle cells
    // fold into [-sp/2, sp/2], which the hull of the two already covers.
    Interval::new(x.lo - off(i0), sp * 0.5).hull(Interval::new(-sp * 0.5, x.hi - off(i1)))
}

#[inline]
pub(crate) fn smin_d(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b + (a - b) * h - k * h * (1.0 - h)
}

#[inline]
pub(crate) fn smax_d(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.max(b);
    }
    let h = (0.5 - 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b + (a - b) * h + k * h * (1.0 - h)
}

#[inline]
fn combine_d(kind: Comb, k: f32, a: f32, b: f32) -> f32 {
    match kind {
        Comb::Min => smin_d(a, b, k),
        Comb::Max => smax_d(a, b, k),
        Comb::Sub => smax_d(a, -b, k),
        Comb::Paint | Comb::Feather => a,
    }
}

fn combine_s(kind: Comb, k: f32, a: Sample, b: Sample) -> Sample {
    match kind {
        Comb::Min => smin(a, b, k),
        Comb::Max => smax(a, b, k),
        Comb::Sub => Sample { d: smax(a, Sample { d: -b.d, ..b }, k).d, ..a },
        Comb::Paint => crate::sdf::paint(a, b, k),
        Comb::Feather => crate::sdf::paint_soft(a, b, k),
    }
}

// ---------------------------------------------------------------------------
// Point evaluation
// ---------------------------------------------------------------------------

/// Reusable scratch space for evaluating one tape. One per thread.
pub struct Evaluator<'a> {
    tape: &'a Tape,
    pts: Vec<Vec3>,
    vals: Vec<f32>,
    pts1: Vec<Vec3>,
    samples: Vec<Sample>,
}

impl<'a> Evaluator<'a> {
    pub fn new(tape: &'a Tape) -> Self {
        Self {
            tape,
            pts: vec![Vec3::ZERO; tape.n_points * BATCH],
            vals: vec![0.0; tape.n_values * BATCH],
            pts1: vec![Vec3::ZERO; tape.n_points],
            samples: vec![Sample::FAR; tape.n_values],
        }
    }

    /// Evaluates `tape` from now on, reusing the scratch space (a tape cut down
    /// from another keeps its numbering, so the space is already big enough;
    /// making a new evaluator per block cost more than measuring).
    pub fn set_tape(&mut self, tape: &'a Tape) {
        if std::ptr::eq(self.tape, tape) {
            return;
        }
        if self.pts1.len() < tape.n_points {
            self.pts.resize(tape.n_points * BATCH, Vec3::ZERO);
            self.pts1.resize(tape.n_points, Vec3::ZERO);
        }
        if self.samples.len() < tape.n_values {
            self.vals.resize(tape.n_values * BATCH, 0.0);
            self.samples.resize(tape.n_values, Sample::FAR);
        }
        self.tape = tape;
    }

    /// Distances at many points.
    pub fn eval_many(&mut self, input: &[Vec3], out: &mut [f32]) {
        assert_eq!(input.len(), out.len());
        let tape = self.tape;
        for (ci, chunk) in input.chunks(BATCH).enumerate() {
            let n = chunk.len();
            self.pts[..n].copy_from_slice(chunk);
            for &i in &tape.dist {
                self.step(&tape.ops[i as usize], n);
            }
            let o = tape.out as usize * BATCH;
            out[ci * BATCH..ci * BATCH + n].copy_from_slice(&self.vals[o..o + n]);
        }
    }

    #[inline]
    pub fn eval(&mut self, p: Vec3) -> f32 {
        let mut o = [0.0];
        self.eval_many(&[p], &mut o);
        o[0]
    }

    /// Unit gradient direction (surface normal) at `p`.
    pub fn normal(&mut self, p: Vec3, eps: f32) -> Vec3 {
        self.gradient(p, eps).normalize_or_zero()
    }

    /// How fast the field grows at `p` and in which direction, from samples
    /// `eps` away (length about 1 on a true surface).
    pub fn gradient(&mut self, p: Vec3, eps: f32) -> Vec3 {
        let k = [Vec3::new(1.0, -1.0, -1.0), Vec3::new(-1.0, -1.0, 1.0), Vec3::new(-1.0, 1.0, -1.0), Vec3::ONE];
        let pts = [p + k[0] * eps, p + k[1] * eps, p + k[2] * eps, p + k[3] * eps];
        let mut d = [0.0; 4];
        self.eval_many(&pts, &mut d);
        (k[0] * d[0] + k[1] * d[1] + k[2] * d[2] + k[3] * d[3]) / (4.0 * eps)
    }

    fn step(&mut self, op: &Op, n: usize) {
        const B: usize = BATCH;
        let (pts, vals) = (&mut self.pts, &mut self.vals);
        match op {
            Op::Transform { src, dst, inv_rot, t, inv_s } => {
                let (s, d) = (*src as usize * B, *dst as usize * B);
                for i in 0..n {
                    pts[d + i] = (*inv_rot * (pts[s + i] - *t)) * *inv_s;
                }
            }
            Op::Mirror { src, dst, .. }
            | Op::Repeat { src, dst, .. }
            | Op::RadialRepeat { src, dst, .. }
            | Op::Twist { src, dst, .. }
            | Op::Bend { src, dst, .. }
            | Op::Lift { src, dst, .. }
            | Op::Warp { src, dst, .. } => {
                let (s, d) = (*src as usize * B, *dst as usize * B);
                for i in 0..n {
                    pts[d + i] = map_point(op, pts[s + i]);
                }
            }
            Op::Prim { p, out, prim, .. } => {
                let (p, o) = (*p as usize * B, *out as usize * B);
                match prim {
                    &Prim::Sphere { r } => {
                        for i in 0..n {
                            vals[o + i] = pts[p + i].length() - r;
                        }
                    }
                    _ => {
                        for i in 0..n {
                            vals[o + i] = prim.dist(pts[p + i]);
                        }
                    }
                }
            }
            Op::Combine { a, b, out, kind, k } => {
                let (a, b, o) = (*a as usize * B, *b as usize * B, *out as usize * B);
                for i in 0..n {
                    vals[o + i] = combine_d(*kind, *k, vals[a + i], vals[b + i]);
                }
            }
            Op::Scale { a, out, s } => {
                let (a, o) = (*a as usize * B, *out as usize * B);
                for i in 0..n {
                    vals[o + i] = vals[a + i] * s;
                }
            }
            Op::Round { a, out, r } => {
                let (a, o) = (*a as usize * B, *out as usize * B);
                for i in 0..n {
                    vals[o + i] = vals[a + i] - r;
                }
            }
            Op::Shell { a, out, t } => {
                let (a, o) = (*a as usize * B, *out as usize * B);
                for i in 0..n {
                    let d = vals[a + i];
                    vals[o + i] = d.max(-(d + t));
                }
            }
            Op::Displace { a, p, out, amp, freq, seed } => {
                let (a, p, o) = (*a as usize * B, *p as usize * B, *out as usize * B);
                for i in 0..n {
                    vals[o + i] = vals[a + i] + amp * noise3(pts[p + i] * *freq, *seed);
                }
            }
            Op::Band { a, p, out, band } => {
                let (a, p, o) = (*a as usize * B, *p as usize * B, *out as usize * B);
                for i in 0..n {
                    vals[o + i] = band.dist(pts[p + i], vals[a + i]);
                }
            }
            Op::Swell { a, p, out, warp } => {
                let (a, p, o) = (*a as usize * B, *p as usize * B, *out as usize * B);
                for i in 0..n {
                    vals[o + i] = vals[a + i] - warp.swell(pts[p + i]);
                }
            }
            Op::Far { out } => {
                let o = *out as usize * B;
                vals[o..o + n].fill(FAR);
            }
            Op::Recolor { a, out, .. } => {
                let (a, o) = (*a as usize * B, *out as usize * B);
                vals.copy_within(a..a + n, o);
            }
        }
    }

    /// Distance and color at one point.
    pub fn sample(&mut self, p: Vec3) -> Sample {
        let (pts, sm) = (&mut self.pts1, &mut self.samples);
        pts[0] = p;
        for op in &self.tape.ops {
            match op {
                Op::Transform { src, dst, .. }
                | Op::Mirror { src, dst, .. }
                | Op::Repeat { src, dst, .. }
                | Op::RadialRepeat { src, dst, .. }
                | Op::Twist { src, dst, .. }
                | Op::Bend { src, dst, .. }
            | Op::Lift { src, dst, .. }
            | Op::Warp { src, dst, .. } => pts[*dst as usize] = map_point(op, pts[*src as usize]),
                Op::Prim { p, out, prim, c, m } => {
                    let q = pts[*p as usize];
                    sm[*out as usize] = Sample::new(prim.dist(q), *c, *m, q)
                }
                Op::Combine { a, b, out, kind, k } => {
                    sm[*out as usize] = combine_s(*kind, *k, sm[*a as usize], sm[*b as usize])
                }
                Op::Scale { a, out, s } => {
                    let x = sm[*a as usize];
                    let mut soft = x.soft;
                    soft.l *= *s;
                    sm[*out as usize] = Sample { d: x.d * s, l: x.l * *s, soft, ..x };
                }
                Op::Round { a, out, r } => {
                    let x = sm[*a as usize];
                    sm[*out as usize] = Sample { d: x.d - r, ..x };
                }
                Op::Shell { a, out, t } => {
                    let x = sm[*a as usize];
                    sm[*out as usize] = Sample { d: x.d.max(-(x.d + t)), ..x };
                }
                Op::Displace { a, p, out, amp, freq, seed } => {
                    let x = sm[*a as usize];
                    let d = x.d + amp * noise3(pts[*p as usize] * *freq, *seed);
                    sm[*out as usize] = Sample { d, ..x };
                }
                Op::Band { a, p, out, band } => {
                    let x = sm[*a as usize];
                    sm[*out as usize] = Sample { d: band.dist(pts[*p as usize], x.d), ..x };
                }
                Op::Swell { a, p, out, warp } => {
                    let x = sm[*a as usize];
                    sm[*out as usize] = Sample { d: x.d - warp.swell(pts[*p as usize]), ..x };
                }
                Op::Far { out } => sm[*out as usize] = Sample::FAR,
                Op::Recolor { a, out, c, m } => sm[*out as usize] = Sample { c: *c, m: *m, soft: crate::sdf::Soft::NONE, ..sm[*a as usize] },
            }
        }
        sm[self.tape.out as usize]
    }
}

/// Scratch space for [`Tape::eval_point`], reusable across tapes (so searches
/// that specialize the tape per box need not allocate per box).
#[derive(Default)]
pub struct PointScratch {
    pts: Vec<Vec3>,
    vals: Vec<f32>,
}

impl Tape {
    /// The distance at one point, with scratch that works for any tape.
    pub fn eval_point(&self, p: Vec3, s: &mut PointScratch) -> f32 {
        if s.pts.len() < self.n_points {
            s.pts.resize(self.n_points, Vec3::ZERO);
        }
        if s.vals.len() < self.n_values {
            s.vals.resize(self.n_values, 0.0);
        }
        let (pts, vals) = (&mut s.pts, &mut s.vals);
        pts[0] = p;
        for &i in &self.dist {
            let op = &self.ops[i as usize];
            match op {
                Op::Transform { src, dst, inv_rot, t, inv_s } => pts[*dst as usize] = (*inv_rot * (pts[*src as usize] - *t)) * *inv_s,
                Op::Mirror { src, dst, .. }
                | Op::Repeat { src, dst, .. }
                | Op::RadialRepeat { src, dst, .. }
                | Op::Twist { src, dst, .. }
                | Op::Bend { src, dst, .. }
            | Op::Lift { src, dst, .. }
            | Op::Warp { src, dst, .. } => pts[*dst as usize] = map_point(op, pts[*src as usize]),
                Op::Prim { p, out, prim, .. } => vals[*out as usize] = prim.dist(pts[*p as usize]),
                Op::Combine { a, b, out, kind, k } => vals[*out as usize] = combine_d(*kind, *k, vals[*a as usize], vals[*b as usize]),
                Op::Scale { a, out, s } => vals[*out as usize] = vals[*a as usize] * s,
                Op::Round { a, out, r } => vals[*out as usize] = vals[*a as usize] - r,
                Op::Shell { a, out, t } => {
                    let d = vals[*a as usize];
                    vals[*out as usize] = d.max(-(d + t));
                }
                Op::Displace { a, p, out, amp, freq, seed } => vals[*out as usize] = vals[*a as usize] + amp * noise3(pts[*p as usize] * *freq, *seed),
                Op::Band { a, p, out, band } => vals[*out as usize] = band.dist(pts[*p as usize], vals[*a as usize]),
                Op::Swell { a, p, out, warp } => vals[*out as usize] = vals[*a as usize] - warp.swell(pts[*p as usize]),
                Op::Far { out } => vals[*out as usize] = FAR,
                Op::Recolor { a, out, .. } => vals[*out as usize] = vals[*a as usize],
            }
        }
        vals[self.out as usize]
    }
}

// ---------------------------------------------------------------------------
// Interval evaluation and specialization
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct IntervalScratch {
    pts: Vec<[Interval; 3]>,
    vals: Vec<Interval>,
    /// Per op: BOTH, LEFT or RIGHT (only meaningful for Combine ops).
    pub choices: Vec<u8>,
    /// Per value: above this it cannot change the result (see `eval_interval`).
    cap: Vec<f32>,
}

impl Tape {
    /// Range of the field over the box `region`, plus per-op choices in `s.choices`.
    pub fn eval_interval(&self, region: [Interval; 3], s: &mut IntervalScratch) -> Interval {
        s.pts.clear();
        s.pts.resize(self.n_points, [Interval::EVERYTHING; 3]);
        s.vals.clear();
        s.vals.resize(self.n_values, Interval::EVERYTHING);
        s.choices.clear();
        s.choices.resize(self.ops.len(), BOTH);
        s.pts[0] = region;

        for (i, op) in self.ops.iter().enumerate() {
            match op {
                Op::Transform { src, dst, inv_rot, t, inv_s } => {
                    let b = s.pts[*src as usize];
                    let c = Vec3::new(b[0].mid(), b[1].mid(), b[2].mid());
                    let h = Vec3::new(b[0].radius(), b[1].radius(), b[2].radius());
                    let abs_rot = Mat3::from_cols(inv_rot.x_axis.abs(), inv_rot.y_axis.abs(), inv_rot.z_axis.abs());
                    let lc = (*inv_rot * (c - *t)) * *inv_s;
                    let lh = (abs_rot * h) * inv_s.abs();
                    s.pts[*dst as usize] = [
                        Interval::new(lc.x - lh.x, lc.x + lh.x),
                        Interval::new(lc.y - lh.y, lc.y + lh.y),
                        Interval::new(lc.z - lh.z, lc.z + lh.z),
                    ];
                }
                Op::Mirror { src, dst, axes } => {
                    let mut b = s.pts[*src as usize];
                    for a in 0..3 {
                        if axes[a] {
                            b[a] = b[a].abs();
                        }
                    }
                    s.pts[*dst as usize] = b;
                }
                Op::Repeat { src, dst, spacing, count } => {
                    let b = s.pts[*src as usize];
                    s.pts[*dst as usize] = [
                        repeat_interval(b[0], spacing.x, count.x),
                        repeat_interval(b[1], spacing.y, count.y),
                        repeat_interval(b[2], spacing.z, count.z),
                    ];
                }
                Op::RadialRepeat { src, dst, count, phase } => {
                    s.pts[*dst as usize] = radial_interval(s.pts[*src as usize], *count, *phase);
                }
                Op::Twist { src, dst, k } => {
                    let b = s.pts[*src as usize];
                    let a = b[1].scale(*k);
                    let (sn, cs) = (a.sin(), a.cos());
                    s.pts[*dst as usize] = [cs * b[0] - sn * b[2], b[1], sn * b[0] + cs * b[2]];
                }
                Op::Bend { src, dst, k } => {
                    let b = s.pts[*src as usize];
                    let a = b[0].scale(*k);
                    let (sn, cs) = (a.sin(), a.cos());
                    s.pts[*dst as usize] = [cs * b[0] - sn * b[1], sn * b[0] + cs * b[1], b[2]];
                }
                Op::Lift { src, dst, map } => s.pts[*dst as usize] = map.unlift_interval(s.pts[*src as usize]),
                Op::Warp { src, dst, warp } => s.pts[*dst as usize] = warp.back_interval(s.pts[*src as usize]),
                Op::Prim { p, out, prim, .. } => s.vals[*out as usize] = prim.interval(s.pts[*p as usize]),
                Op::Combine { a, b, out, kind, k } => {
                    let (x, y, k) = (s.vals[*a as usize], s.vals[*b as usize], *k);
                    let (v, choice) = match kind {
                        Comb::Min => {
                            if x.hi <= y.lo - k {
                                (x, LEFT)
                            } else if y.hi <= x.lo - k {
                                (y, RIGHT)
                            } else {
                                (Interval::new(x.lo.min(y.lo) - k * 0.25, x.hi.min(y.hi)), BOTH)
                            }
                        }
                        Comb::Max => {
                            if x.lo >= y.hi + k {
                                (x, LEFT)
                            } else if y.lo >= x.hi + k {
                                (y, RIGHT)
                            } else {
                                (Interval::new(x.lo.max(y.lo), x.hi.max(y.hi) + k * 0.25), BOTH)
                            }
                        }
                        Comb::Sub => {
                            let ny = -y;
                            // Only the cut may be dropped: the base always provides the color.
                            if x.lo >= ny.hi + k {
                                (x, LEFT)
                            } else {
                                (Interval::new(x.lo.max(ny.lo), x.hi.max(ny.hi) + k * 0.25), BOTH)
                            }
                        }
                        // The region only adds color: drop it where it is surely outside.
                        Comb::Paint | Comb::Feather => (x, if y.lo > k { LEFT } else { BOTH }),
                    };
                    s.vals[*out as usize] = v;
                    s.choices[i] = choice;
                }
                Op::Scale { a, out, s: f } => s.vals[*out as usize] = s.vals[*a as usize].scale(*f),
                Op::Round { a, out, r } => s.vals[*out as usize] = s.vals[*a as usize].shift(-r),
                Op::Shell { a, out, t } => {
                    let d = s.vals[*a as usize];
                    s.vals[*out as usize] = d.max(-d.shift(*t));
                }
                Op::Displace { a, p, out, amp, freq, seed } => {
                    let d = s.vals[*a as usize];
                    let n = noise_range(s.pts[*p as usize], *freq, *seed);
                    let (lo, hi) = if *amp >= 0.0 { (n.lo, n.hi) } else { (-n.hi, -n.lo) };
                    let e = amp.abs();
                    s.vals[*out as usize] = Interval::new(d.lo + e * lo, d.hi + e * hi);
                }
                Op::Band { a, p, out, band } => s.vals[*out as usize] = band.interval(s.pts[*p as usize], s.vals[*a as usize]),
                Op::Swell { a, p, out, warp } => s.vals[*out as usize] = s.vals[*a as usize] - warp.swell_interval(s.pts[*p as usize]),
                Op::Far { out } => s.vals[*out as usize] = Interval::point(FAR),
                Op::Recolor { a, out, .. } => s.vals[*out as usize] = s.vals[*a as usize],
            }
        }
        // A union of many parts is a chain min(min(min(a, b), c), d)...: a far
        // part early in the chain loses to no single neighbor, yet it is surely
        // above the chain's result. Walking back from each chain's end, drop any
        // part whose lowest value is above that result's highest (exact: the
        // minimum never comes from it). Only sharp unions: a smooth one can dip
        // below both sides.
        s.cap.clear();
        s.cap.resize(self.n_values, f32::INFINITY);
        for (i, op) in self.ops.iter().enumerate().rev() {
            if let Op::Combine { a, b, out, kind: Comb::Min, k } = op {
                if *k != 0.0 {
                    continue;
                }
                let c = s.cap[*out as usize].min(s.vals[*out as usize].hi);
                if s.choices[i] == BOTH {
                    if s.vals[*a as usize].lo > c {
                        s.choices[i] = RIGHT;
                    } else if s.vals[*b as usize].lo > c {
                        s.choices[i] = LEFT;
                    }
                }
                // A value other ops read too keeps no cap: they may need it whole.
                if s.choices[i] != RIGHT && !self.shared[*a as usize] {
                    s.cap[*a as usize] = c;
                }
                if s.choices[i] != LEFT && !self.shared[*b as usize] {
                    s.cap[*b as usize] = c;
                }
            }
        }
        s.vals[self.out as usize]
    }

    /// A shorter tape with the branches that `choices` marked as irrelevant removed.
    /// Returns None when nothing can be removed.
    pub fn specialize(&self, choices: &[u8]) -> Option<Tape> {
        if choices.iter().all(|&c| c == BOTH) {
            return None;
        }
        let n = self.ops.len();
        let mut live_v = vec![false; self.n_values];
        let mut live_p = vec![false; self.n_points];
        let mut keep = vec![false; n];
        let mut alias: Vec<u32> = (0..self.n_values as u32).collect();
        live_v[self.out as usize] = true;

        for i in (0..n).rev() {
            match &self.ops[i] {
                Op::Combine { a, b, out, .. } => {
                    if !live_v[*out as usize] {
                        continue;
                    }
                    match choices[i] {
                        LEFT => {
                            alias[*out as usize] = *a;
                            live_v[*a as usize] = true;
                        }
                        RIGHT => {
                            alias[*out as usize] = *b;
                            live_v[*b as usize] = true;
                        }
                        _ => {
                            keep[i] = true;
                            live_v[*a as usize] = true;
                            live_v[*b as usize] = true;
                        }
                    }
                }
                Op::Prim { p, out, .. } => {
                    if live_v[*out as usize] {
                        keep[i] = true;
                        live_p[*p as usize] = true;
                    }
                }
                Op::Scale { a, out, .. } | Op::Round { a, out, .. } | Op::Shell { a, out, .. } | Op::Recolor { a, out, .. } => {
                    if live_v[*out as usize] {
                        keep[i] = true;
                        live_v[*a as usize] = true;
                    }
                }
                Op::Displace { a, p, out, .. } | Op::Band { a, p, out, .. } | Op::Swell { a, p, out, .. } => {
                    if live_v[*out as usize] {
                        keep[i] = true;
                        live_v[*a as usize] = true;
                        live_p[*p as usize] = true;
                    }
                }
                Op::Far { out } => keep[i] = live_v[*out as usize],
                Op::Transform { src, dst, .. }
                | Op::Mirror { src, dst, .. }
                | Op::Repeat { src, dst, .. }
                | Op::RadialRepeat { src, dst, .. }
                | Op::Twist { src, dst, .. }
                | Op::Bend { src, dst, .. }
            | Op::Lift { src, dst, .. }
            | Op::Warp { src, dst, .. } => {
                    if live_p[*dst as usize] {
                        keep[i] = true;
                        live_p[*src as usize] = true;
                    }
                }
            }
        }

        let resolve = |mut r: u32| {
            while alias[r as usize] != r {
                r = alias[r as usize];
            }
            r
        };
        let ops = self
            .ops
            .iter()
            .zip(&keep)
            .filter(|(_, k)| **k)
            .map(|(op, _)| {
                let mut op = op.clone();
                match &mut op {
                    Op::Combine { a, b, .. } => {
                        *a = resolve(*a);
                        *b = resolve(*b);
                    }
                    Op::Scale { a, .. } | Op::Round { a, .. } | Op::Shell { a, .. } | Op::Displace { a, .. } | Op::Band { a, .. } | Op::Swell { a, .. } | Op::Recolor { a, .. } => {
                        *a = resolve(*a)
                    }
                    _ => {}
                }
                op
            })
            .collect::<Vec<Op>>();
        let shared = shared_values(&ops, self.n_values);
        let out = resolve(self.out);
        let dist = distance_ops(&ops, out, self.n_points, self.n_values);
        Some(Tape { ops, n_points: self.n_points, n_values: self.n_values, out, shared, dist })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The noise over a box stays inside the range given for the box, for boxes
    /// from tiny to a few bumps across.
    #[test]
    fn noise_range_holds_the_noise() {
        let mut seed = 7u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 40) as f32) / (1u64 << 24) as f32
        };
        for k in 0..4000 {
            let size = [1e-4, 1e-3, 0.02, 0.1, 0.5, 2.0][k % 6];
            let freq = [0.7, 1.6, 9.0][k % 3];
            let c = Vec3::new(next() * 40.0 - 20.0, next() * 40.0 - 20.0, next() * 40.0 - 20.0);
            let h = Vec3::new(next(), next(), next()) * size;
            let b = [Interval::new(c.x - h.x, c.x + h.x), Interval::new(c.y - h.y, c.y + h.y), Interval::new(c.z - h.z, c.z + h.z)];
            let r = noise_range(b, freq, k as u32);
            for _ in 0..64 {
                let p = c + Vec3::new(next() * 2.0 - 1.0, next() * 2.0 - 1.0, next() * 2.0 - 1.0) * h;
                let n = noise3(p * freq, k as u32);
                assert!(n >= r.lo && n <= r.hi, "noise {n} at {p} outside {r:?} (box {size}, freq {freq})");
            }
        }
    }
}
