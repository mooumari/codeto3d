//! Compiled SDF tree and its evaluation.

use glam::{Quat, Vec2, Vec3};

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::color::{parse_color, DEFAULT_COLOR};
use crate::ir::{MaterialRef, Node, NodeKind, Object, Scene};
use crate::material::{Materials, DEFAULT_MATERIAL};
use crate::noise::noise3;
use crate::prim::{Polygon, Prim};
use crate::{euler_quat, Error, Result};

/// Distance, surface color and material index at a point.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub d: f32,
    pub c: Vec3,
    pub m: u32,
    /// Where the point sits in the shape's own frame (the primitive that
    /// gives the surface its material), in meters: patterns follow the part.
    pub l: Vec3,
    /// Just outside a paint region with a soft edge (`feather`): the paint's
    /// own look, and how much of it shows here. `c` is then already faded
    /// toward the paint's color (for plain vertex colors); `soft.base` is the
    /// color under it.
    pub soft: Soft,
}

/// The look of a feathered paint region next to a spot (see `Sample::soft`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Soft {
    pub c: Vec3,
    pub m: u32,
    pub l: Vec3,
    /// 0: none of it (no soft edge here), up to 1.
    pub w: f32,
    /// The color under the paint (before fading).
    pub base: Vec3,
}

impl Soft {
    pub const NONE: Soft = Soft { c: Vec3::ZERO, m: 0, l: Vec3::ZERO, w: 0.0, base: Vec3::ZERO };
}

impl Sample {
    pub const FAR: Sample = Sample { d: FAR, c: DEFAULT_COLOR, m: DEFAULT_MATERIAL, l: Vec3::ZERO, soft: Soft::NONE };

    /// A spot of one look (no soft paint edge).
    pub const fn new(d: f32, c: Vec3, m: u32, l: Vec3) -> Sample {
        Sample { d, c, m, l, soft: Soft::NONE }
    }

    /// The color under any feathered paint (the spot's own color).
    pub fn base_color(&self) -> Vec3 {
        if self.soft.w > 0.0 { self.soft.base } else { self.c }
    }
}

const FAR: f32 = 1e9;

/// The name a paint region meant to cover the faces it lies on
/// (`paint(region, { cover: true })`) is kept under, for inspect.
pub const COVER_PAINT: &str = "#cover";

/// The shape tree after validation. Production code compiles it to a
/// [`crate::tape::Tape`]; `Sdf::sample` is the simple reference evaluator
/// that tests compare the tape against.
#[derive(Clone, Debug)]
pub enum Sdf {
    Empty,
    Prim { prim: Prim, c: Vec3, m: u32 },
    /// A named part. Does not change the field; used for reports and (later) rigging.
    Named { name: String, child: Box<Sdf> },
    Union { children: Vec<Sdf>, k: f32 },
    Intersect { children: Vec<Sdf>, k: f32 },
    Subtract { base: Box<Sdf>, cut: Box<Sdf>, k: f32 },
    Transform { t: Vec3, rot: Quat, inv_rot: Quat, s: Vec3, s_min: f32, child: Box<Sdf> },
    Mirror { axes: [bool; 3], child: Box<Sdf> },
    Repeat { spacing: Vec3, count: Vec3, child: Box<Sdf> },
    /// `count` copies around Y. Space is folded into the sector centered on the
    /// angle `phase` (where the child sits), measured as atan2(z, x).
    RadialRepeat { count: f32, phase: f32, child: Box<Sdf> },
    /// Keeps the child where dot(p, n) <= off (`n` is a unit vector).
    Slice { n: Vec3, off: f32, child: Box<Sdf> },
    Twist { k: f32, child: Box<Sdf> },
    Bend { k: f32, child: Box<Sdf> },
    /// The child built on a flat floor, lifted onto a surface: each point is
    /// raised by the surface's height under it (`onSurface`).
    Lift { map: Arc<crate::surface::LiftMap>, child: Box<Sdf> },
    /// Soft push and pull (see `warp.rs`): the child read where each point
    /// came from, its surface swollen where the brushes say.
    Warp { warp: Arc<crate::warp::Warp>, child: Box<Sdf> },
    Round { r: f32, child: Box<Sdf> },
    Shell { t: f32, child: Box<Sdf> },
    Displace { amp: f32, freq: f32, seed: u32, child: Box<Sdf> },
    /// A thin shell on the child's surface over a range of angles around an
    /// axis (see `band`).
    Band { band: Arc<crate::band::Band>, child: Box<Sdf> },
    /// `base`'s shape, with `region`'s color and material where `region` is
    /// inside (faded over `k`). `soft`: the whole look (material, pattern, a
    /// mesh file's look) fades over `k`, not only the color (`feather`).
    Paint { base: Box<Sdf>, region: Box<Sdf>, k: f32, soft: bool },
    /// `base` with pictures laid on its surface (see `picture`). The field is
    /// the base's; the pictures are read where the surface is drawn or baked.
    Picture { base: Box<Sdf>, set: Arc<crate::picture::PictureSet> },
}

/// A paint region's material and color when it sets none: keep what is under it.
pub const KEEP_MATERIAL: u32 = u32::MAX;
pub const KEEP_COLOR: Vec3 = Vec3::splat(-1.0);

/// `a` with `region`'s color and material where the region is inside.
pub fn paint(a: Sample, region: Sample, k: f32) -> Sample {
    let region = Sample {
        d: region.d,
        c: if region.c.x < 0.0 { a.c } else { region.c },
        m: if region.m == KEEP_MATERIAL { a.m } else { region.m },
        // Paint that keeps the material keeps its pattern's place too.
        l: if region.m == KEEP_MATERIAL { a.l } else { region.l },
        soft: Soft::NONE,
    };
    if k <= 0.0 {
        return if region.d <= 0.0 { Sample { d: a.d, ..region } } else { a };
    }
    // Full color inside the region (however thin it is), fading out to
    // nothing `k` beyond it. The material switches at the region's edge.
    let t = (1.0 - region.d / k).clamp(0.0, 1.0);
    let r = region.d <= 0.0;
    Sample { d: a.d, c: a.c.lerp(region.c, t), m: if r { region.m } else { a.m }, l: if r { region.l } else { a.l }, soft: if r { Soft::NONE } else { a.soft } }
}

/// `a` with `region`'s whole look where the region is inside, fading out
/// softly over `k` beyond it (a feathered edge): material, pattern and a mesh
/// file's look fade too, not only the color.
pub fn paint_soft(a: Sample, region: Sample, k: f32) -> Sample {
    if k <= 0.0 {
        return paint(a, region, 0.0);
    }
    let c = if region.c.x < 0.0 { a.c } else { region.c };
    let (m, l) = if region.m == KEEP_MATERIAL { (a.m, a.l) } else { (region.m, region.l) };
    if region.d <= 0.0 {
        return Sample { d: a.d, c, m, l, soft: Soft::NONE };
    }
    let t = (1.0 - region.d / k).clamp(0.0, 1.0);
    let w = t * t * (3.0 - 2.0 * t);
    if w <= 0.0 {
        return a;
    }
    let base = a.base_color();
    Sample { d: a.d, c: a.c.lerp(c, w), m: a.m, l: a.l, soft: Soft { c, m, l, w, base } }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Smooth minimum with color blending. `k` is the blend radius.
pub fn smin(a: Sample, b: Sample, k: f32) -> Sample {
    if k <= 0.0 {
        return if a.d < b.d { a } else { b };
    }
    let h = (0.5 + 0.5 * (b.d - a.d) / k).clamp(0.0, 1.0);
    // Colors blend smoothly; materials are discrete, so the dominant side wins.
    let w = if h > 0.5 { a } else { b };
    Sample { d: lerp(b.d, a.d, h) - k * h * (1.0 - h), c: b.c.lerp(a.c, h), m: w.m, l: w.l, soft: w.soft }
}

pub fn smax(a: Sample, b: Sample, k: f32) -> Sample {
    if k <= 0.0 {
        return if a.d > b.d { a } else { b };
    }
    let h = (0.5 - 0.5 * (b.d - a.d) / k).clamp(0.0, 1.0);
    let w = if h > 0.5 { a } else { b };
    Sample { d: lerp(b.d, a.d, h) + k * h * (1.0 - h), c: b.c.lerp(a.c, h), m: w.m, l: w.l, soft: w.soft }
}

impl Sdf {
    /// A fingerprint of the distance field alone: what another object's dirt
    /// and crevices read from this one. Paint, pictures, names, colors and
    /// materials leave it alone (a sticker or a new color on a wall does not
    /// change the dirt on the things next to it).
    pub fn shape_digest(&self) -> u128 {
        use std::hash::Hasher;
        struct W(std::collections::hash_map::DefaultHasher, std::collections::hash_map::DefaultHasher);
        impl std::fmt::Write for W {
            fn write_str(&mut self, s: &str) -> std::fmt::Result {
                self.0.write(s.as_bytes());
                self.1.write(s.as_bytes());
                Ok(())
            }
        }
        impl W {
            fn f(&mut self, v: &[f32]) {
                for x in v {
                    self.0.write_u32(x.to_bits());
                    self.1.write_u32(x.to_bits());
                }
            }
            fn tag(&mut self, t: u8) {
                self.0.write_u8(t);
                self.1.write_u8(t);
            }
        }
        fn walk(s: &Sdf, w: &mut W) {
            use std::fmt::Write;
            match s {
                Sdf::Empty => w.tag(0),
                Sdf::Prim { prim, .. } => {
                    w.tag(1);
                    let _ = write!(w, "{prim:?}");
                }
                Sdf::Named { child, .. } => walk(child, w),
                Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => walk(base, w),
                Sdf::Union { children, k } | Sdf::Intersect { children, k } => {
                    w.tag(if matches!(s, Sdf::Union { .. }) { 2 } else { 3 });
                    w.f(&[*k, children.len() as f32]);
                    children.iter().for_each(|c| walk(c, w));
                }
                Sdf::Subtract { base, cut, k } => {
                    w.tag(4);
                    w.f(&[*k]);
                    walk(base, w);
                    walk(cut, w);
                }
                Sdf::Transform { t, rot, s, child, .. } => {
                    w.tag(5);
                    w.f(&t.to_array());
                    w.f(&rot.to_array());
                    w.f(&s.to_array());
                    walk(child, w);
                }
                Sdf::Mirror { axes, child } => {
                    w.tag(6);
                    w.f(&axes.map(|a| a as u8 as f32));
                    walk(child, w);
                }
                Sdf::Repeat { spacing, count, child } => {
                    w.tag(7);
                    w.f(&spacing.to_array());
                    w.f(&count.to_array());
                    walk(child, w);
                }
                Sdf::RadialRepeat { count, phase, child } => {
                    w.tag(8);
                    w.f(&[*count, *phase]);
                    walk(child, w);
                }
                Sdf::Slice { n, off, child } => {
                    w.tag(9);
                    w.f(&n.to_array());
                    w.f(&[*off]);
                    walk(child, w);
                }
                Sdf::Twist { k, child } | Sdf::Bend { k, child } => {
                    w.tag(if matches!(s, Sdf::Twist { .. }) { 10 } else { 11 });
                    w.f(&[*k]);
                    walk(child, w);
                }
                Sdf::Lift { map, child } => {
                    w.tag(12);
                    map.digest_into(&mut w.0);
                    map.digest_into(&mut w.1);
                    walk(child, w);
                }
                Sdf::Warp { warp, child } => {
                    w.tag(17);
                    warp.digest_into(&mut w.0);
                    warp.digest_into(&mut w.1);
                    walk(child, w);
                }
                Sdf::Round { r, child } | Sdf::Shell { t: r, child } => {
                    w.tag(if matches!(s, Sdf::Round { .. }) { 13 } else { 14 });
                    w.f(&[*r]);
                    walk(child, w);
                }
                Sdf::Displace { amp, freq, seed, child } => {
                    w.tag(15);
                    w.f(&[*amp, *freq, f32::from_bits(*seed)]);
                    walk(child, w);
                }
                Sdf::Band { band, child } => {
                    use std::fmt::Write;
                    w.tag(16);
                    let _ = write!(w, "{band:?}");
                    walk(child, w);
                }
            }
        }
        let mut w = W(Default::default(), Default::default());
        w.1.write_u8(0x5a);
        walk(self, &mut w);
        ((w.0.finish() as u128) << 64) | w.1.finish() as u128
    }

    /// The same tree with every primitive whose material is not kept removed
    /// (`keep[m]`; materials past the end are kept). Previews use it to see
    /// behind glass.
    pub fn only_materials(&self, keep: &[bool]) -> Sdf {
        self.only_where(&|m| keep.get(m as usize).copied().unwrap_or(true))
    }

    /// [`Sdf::only_materials`] by a test on each material.
    fn only_where(&self, keep: &dyn Fn(u32) -> bool) -> Sdf {
        let k = |c: &Sdf| Box::new(c.only_where(keep));
        match self {
            Sdf::Empty => Sdf::Empty,
            Sdf::Prim { m, .. } => {
                if keep(*m) {
                    self.clone()
                } else {
                    Sdf::Empty
                }
            }
            Sdf::Named { name, child } => Sdf::Named { name: name.clone(), child: k(child) },
            Sdf::Union { children, k: r } => Sdf::Union { children: children.iter().map(|c| c.only_where(keep)).collect(), k: *r },
            Sdf::Intersect { children, k: r } => {
                Sdf::Intersect { children: children.iter().map(|c| c.only_where(keep)).collect(), k: *r }
            }
            // A cut stays a cut, whatever it is made of.
            Sdf::Subtract { base, cut, k: r } => Sdf::Subtract { base: k(base), cut: cut.clone(), k: *r },
            Sdf::Transform { t, rot, inv_rot, s, s_min, child } => {
                Sdf::Transform { t: *t, rot: *rot, inv_rot: *inv_rot, s: *s, s_min: *s_min, child: k(child) }
            }
            Sdf::Mirror { axes, child } => Sdf::Mirror { axes: *axes, child: k(child) },
            Sdf::Repeat { spacing, count, child } => Sdf::Repeat { spacing: *spacing, count: *count, child: k(child) },
            Sdf::RadialRepeat { count, phase, child } => Sdf::RadialRepeat { count: *count, phase: *phase, child: k(child) },
            Sdf::Slice { n, off, child } => Sdf::Slice { n: *n, off: *off, child: k(child) },
            Sdf::Twist { k: r, child } => Sdf::Twist { k: *r, child: k(child) },
            Sdf::Bend { k: r, child } => Sdf::Bend { k: *r, child: k(child) },
            Sdf::Lift { map, child } => Sdf::Lift { map: map.clone(), child: k(child) },
            Sdf::Warp { warp, child } => Sdf::Warp { warp: warp.clone(), child: k(child) },
            Sdf::Round { r, child } => Sdf::Round { r: *r, child: k(child) },
            Sdf::Shell { t, child } => Sdf::Shell { t: *t, child: k(child) },
            Sdf::Displace { amp, freq, seed, child } => Sdf::Displace { amp: *amp, freq: *freq, seed: *seed, child: k(child) },
            Sdf::Band { band, child } => Sdf::Band { band: band.clone(), child: k(child) },
            // Paint of a left-out material (a see-through hole painted on a
            // sail) leaves that part out too: the field preview showed the
            // holes as solid patches.
            Sdf::Paint { base, region, k: r, soft } => {
                let painted = Sdf::Paint { base: k(base), region: region.clone(), k: *r, soft: *soft };
                let gone = region.only_where(&|m| m != KEEP_MATERIAL && !keep(m));
                if crate::bounds::bounds(&gone).is_empty() {
                    painted
                } else {
                    Sdf::Subtract { base: Box::new(painted), cut: Box::new(gone), k: 0.0 }
                }
            }
            Sdf::Picture { base, set } => Sdf::Picture { base: k(base), set: set.clone() },
        }
    }

    /// The shape alone, without paint and pictures (they never change it): quicker
    /// to measure.
    pub fn shape_only(&self) -> Sdf {
        match self {
            Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => base.shape_only(),
            // One color and material for all.
            Sdf::Prim { prim, .. } => Sdf::Prim { prim: prim.clone(), c: Vec3::ZERO, m: 0 },
            Sdf::Union { children, k } => Sdf::Union { children: children.iter().map(|c| c.shape_only()).collect(), k: *k },
            Sdf::Intersect { children, k } => Sdf::Intersect { children: children.iter().map(|c| c.shape_only()).collect(), k: *k },
            Sdf::Subtract { base, cut, k } => Sdf::Subtract { base: Box::new(base.shape_only()), cut: Box::new(cut.shape_only()), k: *k },
            other => match crate::bounds::single_child(other) {
                Some(c) => other.with_child(c.shape_only()),
                None => other.clone(),
            },
        }
    }

    /// This node with another child (for a node with one child; others are
    /// returned unchanged).
    pub fn with_child(&self, c: Sdf) -> Sdf {
        let k = Box::new(c);
        match self {
            Sdf::Named { name, .. } => Sdf::Named { name: name.clone(), child: k },
            Sdf::Transform { t, rot, inv_rot, s, s_min, .. } => {
                Sdf::Transform { t: *t, rot: *rot, inv_rot: *inv_rot, s: *s, s_min: *s_min, child: k }
            }
            Sdf::Mirror { axes, .. } => Sdf::Mirror { axes: *axes, child: k },
            Sdf::Repeat { spacing, count, .. } => Sdf::Repeat { spacing: *spacing, count: *count, child: k },
            Sdf::RadialRepeat { count, phase, .. } => Sdf::RadialRepeat { count: *count, phase: *phase, child: k },
            Sdf::Slice { n, off, .. } => Sdf::Slice { n: *n, off: *off, child: k },
            Sdf::Twist { k: r, .. } => Sdf::Twist { k: *r, child: k },
            Sdf::Bend { k: r, .. } => Sdf::Bend { k: *r, child: k },
            Sdf::Lift { map, .. } => Sdf::Lift { map: map.clone(), child: k },
            Sdf::Warp { warp, .. } => Sdf::Warp { warp: warp.clone(), child: k },
            Sdf::Round { r, .. } => Sdf::Round { r: *r, child: k },
            Sdf::Shell { t, .. } => Sdf::Shell { t: *t, child: k },
            Sdf::Displace { amp, freq, seed, .. } => Sdf::Displace { amp: *amp, freq: *freq, seed: *seed, child: k },
            Sdf::Band { band, .. } => Sdf::Band { band: band.clone(), child: k },
            other => other.clone(),
        }
    }

    pub fn transform(translate: Vec3, rotate_deg: [f32; 3], scale: Vec3, child: Sdf) -> Sdf {
        let rot = euler_quat(rotate_deg);
        let s_min = scale.abs().min_element();
        Sdf::Transform { t: translate, rot, inv_rot: rot.inverse(), s: scale, s_min, child: Box::new(child) }
    }

    #[inline]
    pub fn dist(&self, p: Vec3) -> f32 {
        self.sample(p).d
    }

    pub fn sample(&self, p: Vec3) -> Sample {
        match self {
            Sdf::Empty => Sample::FAR,
            Sdf::Prim { prim, c, m } => Sample::new(prim.dist(p), *c, *m, p),
            Sdf::Named { child, .. } => child.sample(p),
            Sdf::Picture { base, .. } => base.sample(p),
            Sdf::Union { children, k } => {
                let mut acc = Sample::FAR;
                for ch in children {
                    acc = smin(acc, ch.sample(p), *k);
                }
                acc
            }
            Sdf::Intersect { children, k } => {
                let mut it = children.iter();
                let mut acc = match it.next() {
                    Some(first) => first.sample(p),
                    None => return Sample::FAR,
                };
                for ch in it {
                    acc = smax(acc, ch.sample(p), *k);
                }
                acc
            }
            Sdf::Paint { base, region, k, soft: false } => paint(base.sample(p), region.sample(p), *k),
            Sdf::Paint { base, region, k, soft: true } => paint_soft(base.sample(p), region.sample(p), *k),
            Sdf::Subtract { base, cut, k } => {
                let a = base.sample(p);
                let mut b = cut.sample(p);
                b.d = -b.d;
                let r = smax(a, b, *k);
                Sample { d: r.d, ..a }
            }
            Sdf::Transform { t, inv_rot, s: scale, s_min, child, .. } => {
                let q = (*inv_rot * (p - *t)) / *scale;
                let mut r = child.sample(q);
                r.d *= s_min;
                r.l *= *s_min;
                r.soft.l *= *s_min;
                r
            }
            Sdf::Mirror { axes, child } => {
                let mut q = p;
                if axes[0] { q.x = q.x.abs(); }
                if axes[1] { q.y = q.y.abs(); }
                if axes[2] { q.z = q.z.abs(); }
                child.sample(q)
            }
            Sdf::Repeat { spacing, count, child } => child.sample(crate::tape::repeat_point(p, *spacing, *count)),
            Sdf::RadialRepeat { count, phase, child } => child.sample(crate::tape::radial_point(p, *count, *phase)),
            Sdf::Slice { n, off, child } => {
                let mut x = child.sample(p);
                x.d = x.d.max(p.dot(*n) - off);
                x
            }
            Sdf::Twist { k, child } => {
                let (sn, cs) = (k * p.y).sin_cos();
                child.sample(Vec3::new(cs * p.x - sn * p.z, p.y, sn * p.x + cs * p.z))
            }
            Sdf::Bend { k, child } => {
                let (sn, cs) = (k * p.x).sin_cos();
                child.sample(Vec3::new(cs * p.x - sn * p.y, sn * p.x + cs * p.y, p.z))
            }
            Sdf::Lift { map, child } => child.sample(map.unlift(p)),
            Sdf::Warp { warp, child } => {
                let (q, swell) = warp.back_and_swell(p);
                let mut x = child.sample(q);
                x.d -= swell;
                x
            }
            Sdf::Round { r, child } => {
                let mut x = child.sample(p);
                x.d -= r;
                x
            }
            Sdf::Shell { t, child } => {
                let mut x = child.sample(p);
                x.d = x.d.max(-(x.d + t));
                x
            }
            Sdf::Band { band, child } => {
                let mut x = child.sample(p);
                x.d = band.dist(p, x.d);
                x
            }
            Sdf::Displace { amp, freq, seed, child } => {
                let mut x = child.sample(p);
                x.d += amp * noise3(p * *freq, *seed);
                x
            }
        }
    }
}

// ---------------------------------------------------------------------------
// IR -> Sdf compilation
// ---------------------------------------------------------------------------

/// Upper bound on compiled nodes, so deeply nested reuse cannot hang the engine.
const MAX_NODES: usize = 2_000_000;

/// Largest size or position accepted, in meters. Past this, f32 precision is too
/// coarse for meshing (and squares overflow).
pub const MAX_COORD: f32 = 1e6;

fn positive(path: &str, name: &str, v: f32) -> Result<f32> {
    if v.is_finite() && v > 0.0 && v <= MAX_COORD {
        Ok(v)
    } else {
        Err(Error(format!("{path}: {name} must be a positive number up to {MAX_COORD}, got {v}")))
    }
}

fn non_negative(path: &str, name: &str, v: f32) -> Result<f32> {
    if v.is_finite() && (0.0..=MAX_COORD).contains(&v) {
        Ok(v)
    } else {
        Err(Error(format!("{path}: {name} must be between 0 and {MAX_COORD}, got {v}")))
    }
}

pub(crate) fn finite3(path: &str, name: &str, v: [f32; 3]) -> Result<Vec3> {
    if v.iter().all(|x| x.is_finite() && x.abs() <= MAX_COORD) {
        Ok(v.into())
    } else {
        Err(Error(format!("{path}: {name} must contain finite numbers up to {MAX_COORD}, got {v:?}")))
    }
}

/// A warp's brushes, checked; warnings for brushes that fold space over.
fn warp_brushes(path: &str, brushes: &[crate::ir::WarpBrush], ctx: &mut Ctx) -> Result<crate::warp::Warp> {
    use crate::ir::{BrushKind, OneOrThree};
    use crate::warp::{Brush, Kind};
    let mut out = Vec::with_capacity(brushes.len());
    for (i, b) in brushes.iter().enumerate() {
        let at = format!("{path}: warp brush {i} ({})", match b.kind { BrushKind::Move => "move", BrushKind::Scale => "scale", BrushKind::Swell => "swell" });
        let center = finite3(&at, "at", b.at)?;
        let radius = match b.radius {
            OneOrThree::One(r) => Vec3::splat(positive(&at, "radius", r)?),
            OneOrThree::Three(r) => Vec3::new(positive(&at, "radius x", r[0])?, positive(&at, "radius y", r[1])?, positive(&at, "radius z", r[2])?),
        };
        let turn = match b.turn {
            Some(t) => finite3(&at, "turn", t)?,
            None => Vec3::ZERO,
        };
        let rot = glam::Mat3::from_quat(euler_quat(turn.to_array()).inverse());
        let kind = match (b.kind, b.by) {
            (BrushKind::Move, OneOrThree::Three(v)) => Kind::Move(finite3(&at, "by", v)?),
            (BrushKind::Move, OneOrThree::One(_)) => return Err(Error(format!("{at}: by must be a move [x, y, z] in meters"))),
            (BrushKind::Scale, by) => {
                let s = match by {
                    OneOrThree::One(s) => Vec3::splat(s),
                    OneOrThree::Three(s) => Vec3::from(s),
                };
                if !s.is_finite() || s.min_element() <= 0.0 || s.max_element() > 100.0 {
                    return Err(Error(format!("{at}: by must be a scale factor above 0 (1 changes nothing), or one per axis, got {by:?}")));
                }
                Kind::Scale(s)
            }
            (BrushKind::Swell, OneOrThree::One(a)) if a.is_finite() && a.abs() <= MAX_COORD => Kind::Swell(a),
            (BrushKind::Swell, _) => return Err(Error(format!("{at}: by must be one number: meters out along the surface (negative: in)"))),
        };
        let brush = Brush::new(kind, center, radius, rot);
        if brush.fold >= 1.0 {
            let what = match brush.kind {
                Kind::Move(v) => format!(
                    "moves {} within a radius of {} (along the move): space folds over and the surface creases or splits. Keep the move under about half the radius along it (here at most {}), or make the radius bigger",
                    crate::spatial::fmt_len(v.length()),
                    crate::spatial::fmt_len(v.length() / ((brush.rot * v) / brush.radius).length().max(1e-12)),
                    crate::spatial::fmt_len(v.length() / brush.fold * 0.95)
                ),
                Kind::Scale(s) => format!(
                    "grows by {:.2} at most: past about 1.96 times its middle overtakes its edge, space folds over and the surface creases. Grow less, or in two brushes",
                    s.max_element()
                ),
                Kind::Swell(a) => format!(
                    "swells by {} within a smallest radius of {}: steeper than the field can follow, so the surface folds into ridges or loose bubbles. Keep the amount under about half the smallest radius (here at most {})",
                    crate::spatial::fmt_len(a),
                    crate::spatial::fmt_len(brush.radius.min_element()),
                    crate::spatial::fmt_len(a.abs() / brush.fold * 0.95)
                ),
            };
            ctx.warnings.push(format!("{at}: folds space over: it {what}"));
        }
        out.push(brush);
    }
    Ok(crate::warp::Warp::new(out))
}

/// Degrees per unit for twist and bend: finite, and at most a full turn per 1 mm.
fn turn_rate(path: &str, v: f32) -> Result<f32> {
    const MAX: f32 = 360_000.0;
    if v.is_finite() && v.abs() <= MAX {
        Ok(v.to_radians())
    } else {
        Err(Error(format!("{path}: degreesPerUnit must be a number between -{MAX} and {MAX}, got {v}")))
    }
}

fn polygon(path: &str, points: &[[f32; 2]], profile: bool) -> Result<Arc<Polygon>> {
    // An outline of many corners made once per run (its grid takes a while:
    // fourteen pines of three shapes, twelve smooth outlines each, took 2.4 s
    // to compile for one zoomed picture), however many objects use it.
    type Made = std::collections::HashMap<(bool, Vec<[u32; 2]>), Arc<Polygon>>;
    static MADE: std::sync::OnceLock<std::sync::Mutex<Made>> = std::sync::OnceLock::new();
    let key = (points.len() >= 32).then(|| (profile, points.iter().map(|p| p.map(f32::to_bits)).collect::<Vec<_>>()));
    if let Some(k) = &key {
        if let Some(p) = MADE.get_or_init(Default::default).lock().ok().and_then(|m| m.get(k).cloned()) {
            return Ok(p);
        }
    }
    let pts: Vec<Vec2> = points.iter().map(|&p| Vec2::from(p)).collect();
    let poly = if profile { Polygon::profile(&pts) } else { Polygon::new(&pts) };
    let poly = poly.map(Arc::new).map_err(|e| Error(format!("{path}: {e}")))?;
    if let (Some(k), Ok(mut m)) = (key, MADE.get_or_init(Default::default).lock()) {
        if m.len() >= 4096 {
            m.clear();
        }
        m.insert(k, poly.clone());
    }
    Ok(poly)
}

/// The frame for a way down `dir` (default straight down).
fn frame_of(dir: Option<[f32; 3]>, path: &str) -> Result<crate::surface::Frame> {
    let down = match dir {
        Some(d) => finite3(path, "dir", d)?,
        None => Vec3::NEG_Y,
    };
    crate::surface::Frame::new(down).ok_or_else(|| Error(format!("{path}: dir must not be [0, 0, 0]")))
}

/// How a place along `dir` (the way the shape moves to the target) is seen,
/// for warnings: "from above" for the default straight down.
fn seen_along(dir: Option<[f32; 3]>) -> String {
    match dir {
        None => "seen from above".into(),
        Some(d) if Vec3::from(d).normalize_or_zero().dot(Vec3::NEG_Y) > 0.999 => "seen from above".into(),
        Some(d) => format!("seen along dir [{}, {}, {}]", d[0], d[1], d[2]),
    }
}

/// Says that an intersect makes nothing (see `empty_intersect`).
pub const EMPTY_INTERSECT: &str = "intersect makes nothing";

/// Why an intersect is empty, when it surely is: the boxes around its parts
/// share no space, or the field is clearly outside everywhere in the space
/// they share (measured on a coarse grid, with room for fields that are not
/// exact distances). Parts that come near each other are not judged.
fn empty_intersect(s: &Sdf) -> Option<String> {
    let Sdf::Intersect { children, .. } = s else { return None };
    let boxes: Vec<crate::bounds::Aabb> = children.iter().map(crate::bounds::bounds).collect();
    let fmt = |b: &crate::bounds::Aabb| {
        let (z, c) = (b.size(), b.center());
        format!(
            "{} x {} x {} at [{:.3}, {:.3}, {:.3}]",
            crate::spatial::fmt_len(z.x),
            crate::spatial::fmt_len(z.y),
            crate::spatial::fmt_len(z.z),
            c.x,
            c.y,
            c.z
        )
    };
    let shared = boxes.iter().skip(1).fold(boxes[0], |a, b| a.intersect(b));
    if boxes.iter().any(|b| b.is_empty()) {
        return Some("one of its parts is empty".into());
    }
    if shared.is_empty() {
        let list: Vec<String> = boxes.iter().map(fmt).collect();
        return Some(format!("its {} parts do not overlap anywhere (the parts are: {})", children.len(), list.join("; ")));
    }
    const N: usize = 8;
    let cell = shared.size() / N as f32;
    let reach = cell.length() * 0.5 * 2.0;
    for i in 0..N * N * N {
        let c = Vec3::new((i % N) as f32, ((i / N) % N) as f32, (i / (N * N)) as f32) + 0.5;
        let p = shared.min + c * cell;
        if !(s.dist(p) > reach) {
            return None;
        }
    }
    let list: Vec<String> = boxes.iter().map(fmt).collect();
    Some(format!("its {} parts do not overlap anywhere (the parts are: {})", children.len(), list.join("; ")))
}

/// A target shape, compiled only to be measured: without paint, and without
/// repeating its warnings (they belong to where it is drawn).
fn measured(target: &Node, ctx: &mut Ctx, inh: Inherit, path: &str) -> Result<Arc<Sdf>> {
    let k = crate::surface::key(&["target", &serde_json::to_string(target).unwrap_or_default(), &ctx.defs_key()]);
    if let Some(crate::surface::Measured::Shape(s)) = crate::surface::recall(k) {
        return Ok(s);
    }
    let n = ctx.warnings.len();
    let shape = compile(target, ctx, inh, &format!("{path}.target"));
    ctx.warnings.truncate(n);
    let s = Arc::new(shape?.shape_only());
    crate::surface::remember(k, crate::surface::Measured::Shape(s.clone()));
    Ok(s)
}

/// A paint region that is a sticker (maybe under `color` and `material`): the
/// sticker node and the color and material it gets.
fn sticker_in<'n>(region: &'n Node, ctx: &Ctx, mut inh: Inherit, path: &str) -> Result<Option<(&'n NodeKind, Inherit)>> {
    let mut n = region;
    loop {
        match &n.kind {
            NodeKind::Color { child, color } => {
                inh.c = parse_color(color).map_err(|e| Error(format!("{path}: {e}")))?;
                n = child;
            }
            NodeKind::Material { child, material } => {
                let m = ctx.mats.id(material).map_err(|e| Error(format!("{path}: {e}")))?;
                // A material with no color of its own keeps the color under it.
                inh = Inherit { c: ctx.mats.list[m as usize].color.unwrap_or(if inh.c == KEEP_COLOR { KEEP_COLOR } else { inh.c }), m };
                n = child;
            }
            k @ NodeKind::Sticker { .. } => return Ok(Some((k, inh))),
            _ => return Ok(None),
        }
    }
}

/// A drawing's fills: its own, then each placed shared one (a font's letter)
/// moved into place. A mirrored placement runs its outlines the other way round,
/// as a mirrored fill does.
pub(crate) fn drawing_fills(fills: &[Vec<Vec<[f32; 2]>>], glyphs: &[Vec<Vec<[f32; 2]>>], placed: &[(u32, [f32; 6])]) -> std::result::Result<Vec<Vec<Vec<glam::Vec2>>>, String> {
    let mut out: Vec<Vec<Vec<glam::Vec2>>> = fills.iter().map(|f| f.iter().map(|c| c.iter().map(|p| glam::Vec2::from(*p)).collect()).collect()).collect();
    out.reserve(placed.len());
    for (i, (g, m)) in placed.iter().enumerate() {
        let glyph = glyphs.get(*g as usize).ok_or_else(|| format!("placed[{i}] names glyph {g}, but there are {}", glyphs.len()))?;
        if !m.iter().all(|v| v.is_finite()) {
            return Err(format!("placed[{i}] has a number that is not finite"));
        }
        let [a, b, c, d, e, f] = *m;
        let flip = a * d - b * c < 0.0;
        out.push(
            glyph
                .iter()
                .map(|ring| {
                    let mut r: Vec<glam::Vec2> = ring.iter().map(|&[x, y]| glam::Vec2::new(a * x + c * y + e, b * x + d * y + f)).collect();
                    if flip {
                        r.reverse();
                    }
                    r
                })
                .collect(),
        );
    }
    Ok(out)
}

/// A sticker's region: the drawing thrown onto `base` from the projector.
fn sticker(k: u128, node: &NodeKind, base: &Sdf, inh: Inherit, path: &str) -> Result<Sdf> {
    let NodeKind::Sticker { lines, fills, glyphs, placed, from, toward, up, fade } = node else { unreachable!("not a sticker") };
    let err = |m: String| Error(format!("{path}: sticker: {m}"));
    let (from, toward) = (finite3(path, "from", *from)?, finite3(path, "toward", *toward)?);
    let fwd = (toward - from).normalize_or_zero();
    if fwd == Vec3::ZERO {
        return Err(err("from and toward must be different points".into()));
    }
    let up0 = match up {
        Some(u) => finite3(path, "up", *u)?,
        None if fwd.y.abs() > 0.999 => Vec3::new(0.0, 0.0, -fwd.y.signum()),
        None => Vec3::Y,
    };
    let right = fwd.cross(up0).normalize_or_zero();
    if right == Vec3::ZERO {
        return Err(err("up points the same way as the projector looks".into()));
    }
    let up = right.cross(fwd).normalize();
    let fade = fade.unwrap_or(80.0);
    if !(fade > 0.0 && fade <= 90.0) {
        return Err(err(format!("fade must be more than 0 and at most 90 degrees, got {fade}")));
    }
    let fills = drawing_fills(fills, glyphs, placed).map_err(err)?;
    let art = crate::prim::Drawing::new(lines, &fills).map_err(|e| err(e))?;
    let map = crate::sticker::StickerMap::kept(k, base, Arc::new(art), toward, right, up, fwd, fade);
    if !map.sees_anything() {
        return Err(err(format!(
            "seen from {from:?} toward {toward:?}, the drawing meets no surface of the painted shape that faces the projector (move from or toward, or widen fade)"
        )));
    }
    // The sticker's frame: x right, y up, z toward the projector.
    let rot = Quat::from_mat3(&glam::Mat3::from_cols(right, up, -fwd));
    Ok(Sdf::Transform {
        t: toward,
        rot,
        inv_rot: rot.inverse(),
        s: Vec3::ONE,
        s_min: 1.0,
        child: Box::new(Sdf::Prim { prim: Prim::Sticker { map: Arc::new(map) }, c: inh.c, m: inh.m }),
    })
}

/// Why every surface under `node` (a scene IR node as JSON) takes its color
/// from inside it, so a color put around it shows nowhere: a material with a
/// color of its own, or an inner color, on every part. None when some part
/// would take the outer color.
fn colored_within(node: &serde_json::Value, mats: &crate::material::Materials) -> Option<String> {
    match node["op"].as_str()? {
        "color" => return Some("an inner .color() covers it".into()),
        "material" => {
            let name = node["material"].as_str()?;
            let m = mats.id(name).ok()?;
            if mats.list[m as usize].color.is_some() {
                return Some(format!("its material {:?} has a color of its own", mats.list[m as usize].name));
            }
        }
        _ => {}
    }
    // Every part below: a wrapper's child, a combination's children (a paint's
    // region is paint, not a part).
    let mut parts: Vec<&serde_json::Value> = Vec::new();
    for key in ["child", "base"] {
        if let Some(c) = node.get(key).filter(|c| c.is_object()) {
            parts.push(c);
        }
    }
    for key in ["children", "cuts"] {
        if let Some(list) = node.get(key).and_then(|l| l.as_array()) {
            parts.extend(list.iter());
        }
    }
    if parts.is_empty() {
        return None;
    }
    let mut first = None;
    for p in parts {
        let why = colored_within(p, mats)?;
        first.get_or_insert(why);
    }
    first
}

/// What a node inherits from above: color and material. Inner settings win.
#[derive(Clone, Copy, Debug)]
pub struct Inherit {
    pub c: Vec3,
    pub m: u32,
}

impl Default for Inherit {
    fn default() -> Self {
        Inherit { c: DEFAULT_COLOR, m: DEFAULT_MATERIAL }
    }
}

/// Scene-wide compilation context.
/// Whether the shape is solid (deeper than `depth`) at any of the points.
fn crosses(shape: &Sdf, points: impl Iterator<Item = Vec3>, depth: f32) -> bool {
    points.into_iter().any(|p| shape.sample(p).d < -depth)
}

/// Is any of the shape solid inside this box? (A 17 x 17 x 17 grid of samples.)
fn solid_in(shape: &Sdf, lo: Vec3, hi: Vec3, depth: f32) -> bool {
    let at = |a: f32, b: f32, t: usize| a + (b - a) * t as f32 / 16.0;
    let grid = (0..=16).flat_map(|i| (0..=16).flat_map(move |j| (0..=16).map(move |l| (i, j, l))));
    crosses(shape, grid.map(|(i, j, l)| Vec3::new(at(lo.x, hi.x, i), at(lo.y, hi.y, j), at(lo.z, hi.z, l))), depth)
}

/// Why a bend would make extra pieces, if it would. A bend turns each point around
/// the Z axis by `k * x`. Two things go wrong:
/// - Parts farther than `1 / k` from the X axis, on the side the ends curl toward
///   the axis from (above it for positive `k`), fold inside out. The fold shows as
///   extra "wings" beside the shape.
/// - Parts so far along X that they turn more than half a turn wrap round and land
///   on the other side.
fn bend_warning(child: &Sdf, k: f32, deg: f32) -> Option<String> {
    let b = crate::bounds::bounds(child);
    if k == 0.0 || b.is_empty() || !b.min.is_finite() || !b.max.is_finite() {
        return None;
    }
    let size = b.max - b.min;
    let depth = size.max_element() * 0.002;
    let r = 1.0 / k.abs();
    let s = |v: f32| crate::inspect::sig(v);
    // The fold line: y = 1/k (above the axis for k > 0, below for k < 0).
    let (lo, hi) = if k > 0.0 { (r, b.max.y) } else { (b.min.y, -r) };
    if hi > lo && solid_in(child, Vec3::new(b.min.x, lo.max(b.min.y), b.min.z), Vec3::new(b.max.x, hi.min(b.max.y), b.max.z), depth) {
        let (side, reach) = if k > 0.0 { ("above", b.max.y) } else { ("below", -b.min.y) };
        return Some(format!(
            "bend({deg}) folds the shape over: parts more than {} {side} y = 0 turn inside out and make extra pieces (\"wings\") beside it. The shape reaches {}. Build it around y = 0, bend it, then move it into place, or bend less (at most about {} degrees per unit)",
            s(r),
            s(reach),
            s(57.2958 / reach * 0.9)
        ));
    }
    // Half a turn: |k x| > pi.
    let half = std::f32::consts::PI / k.abs();
    let far = |lo: f32, hi: f32| hi > lo && solid_in(child, Vec3::new(lo, b.min.y, b.min.z), Vec3::new(hi, b.max.y, b.max.z), depth);
    if far(half, b.max.x) || far(b.min.x, -half) {
        return Some(format!(
            "bend({deg}) turns parts more than half a turn: everything farther than {} from x = 0 wraps round and lands on the other side. Make the shape shorter along X or bend less",
            s(half)
        ));
    }
    None
}

/// Whether a bend's fold (see `bend_warning`) shows within `clip`, the box
/// that what it is intersected with keeps. The fold turns the far side of the
/// shape over along X: a shape that is the same all along X there (a profile
/// extruded along X) folds onto itself and shows nothing, unless its ends are
/// within reach. So: which stretch of the unbent shape along X the kept box
/// reads, then whether the shape is the same (inside or outside) at every point
/// along X over that stretch, and its ends beyond it.
fn bend_fold_shows(child: &Sdf, k: f32, clip: &crate::bounds::Aabb) -> bool {
    let b = crate::bounds::bounds(child);
    if clip.is_empty() || !clip.min.is_finite() || !clip.max.is_finite() || b.is_empty() || !b.min.is_finite() || !b.max.is_finite() {
        return true;
    }
    let at = |a: f32, b: f32, t: usize| a + (b - a) * t as f32 / 16.0;
    // Where the kept box's points are read from along X: x cos(kx) - y sin(kx).
    let (mut u0, mut u1) = (f32::INFINITY, f32::NEG_INFINITY);
    for i in 0..=16 {
        for j in 0..=16 {
            let (x, y) = (at(clip.min.x, clip.max.x, i), at(clip.min.y, clip.max.y, j));
            let (s, c) = (k * x).sin_cos();
            let u = x * c - y * s;
            (u0, u1) = (u0.min(u), u1.max(u));
        }
    }
    let m = (u1 - u0) * 0.05 + b.size().max_element() * 0.01;
    let (u0, u1) = (u0 - m, u1 + m);
    if u0 <= b.min.x || u1 >= b.max.x {
        return true;
    }
    let r = 1.0 / k.abs();
    let (ylo, yhi) = if k > 0.0 { (r, b.max.y) } else { (b.min.y, -r) };
    for j in 0..=16 {
        for l in 0..=16 {
            let (y, z) = (at(ylo, yhi, j), at(b.min.z, b.max.z, l));
            let first = child.sample(Vec3::new(u0, y, z)).d < 0.0;
            if (1..=16).any(|i| (child.sample(Vec3::new(at(u0, u1, i), y, z)).d < 0.0) != first) {
                return true;
            }
        }
    }
    false
}

pub struct Ctx<'a> {
    pub defs: &'a BTreeMap<String, Node>,
    pub mats: &'a Materials,
    stack: Vec<String>,
    nodes: usize,
    /// Things that compile but likely look wrong (inspect warnings).
    pub warnings: Vec<String>,
    /// Materials already warned about for a spun pattern turned the wrong way.
    spun_said: std::collections::HashSet<u32>,
    /// At the top of a paint region (only moves, turns, materials and colors
    /// above), and whether a material or color was among those.
    region_top: bool,
    region_saw: bool,
    /// Under a paint region's own material or color: the region's inner
    /// materials and colors give way to it (see `Paint`).
    region_over: bool,
}

impl<'a> Ctx<'a> {
    /// The defs, as text (a target may refer to them).
    fn defs_key(&self) -> String {
        serde_json::to_string(self.defs).unwrap_or_default()
    }

    pub fn new(defs: &'a BTreeMap<String, Node>, mats: &'a Materials) -> Self {
        Ctx { defs, mats, stack: Vec::new(), nodes: 0, warnings: Vec::new(), spun_said: Default::default(), region_top: false, region_saw: false, region_over: false }
    }
}

/// Compiles one node with no defs and only the default material (tests, tools).
pub fn compile_standalone(node: &Node, color: Vec3) -> Result<Sdf> {
    let defs = BTreeMap::new();
    let mats = Materials::default();
    compile(node, &mut Ctx::new(&defs, &mats), Inherit { c: color, m: DEFAULT_MATERIAL }, "shape")
}

/// Compiles a shape node.
pub fn compile(node: &Node, ctx: &mut Ctx, inh: Inherit, parent: &str) -> Result<Sdf> {
    ctx.nodes += 1;
    if ctx.nodes > MAX_NODES {
        return Err(Error(format!(
            "{parent}: scene expands to more than {MAX_NODES} nodes (check for runaway reuse of defs)"
        )));
    }
    let op = node.kind.op_name();
    let path = match &node.name {
        Some(n) => format!("{parent}/{n}:{op}"),
        None => format!("{parent}/{op}"),
    };
    // Only moves, turns, materials and colors keep a paint region's top.
    let top = std::mem::replace(&mut ctx.region_top, false);
    let over = ctx.region_over;
    if top {
        if matches!(node.kind, NodeKind::Transform { .. } | NodeKind::Material { .. } | NodeKind::Color { .. }) {
            ctx.region_top = true;
        } else if ctx.region_saw {
            ctx.region_over = true;
        }
    }
    let sdf = compile_kind(&node.kind, ctx, inh, &path);
    (ctx.region_top, ctx.region_over) = (false, over);
    let sdf = sdf?;
    Ok(match &node.name {
        Some(n) => Sdf::Named { name: n.clone(), child: Box::new(sdf) },
        None => sdf,
    })
}

/// A `spun` pattern makes circles around its axis, given in the shape's own
/// frame. A round shape (revolve, cylinder, cone, torus) turns around its own
/// y, whatever it is turned to later: any other axis gives wood-like streaks
/// instead of rings. Said once per material.
fn spun_axis_check(ctx: &mut Ctx, kind: &NodeKind, m: u32, path: &str) {
    let what = match kind {
        NodeKind::Revolve { .. } => "revolve",
        NodeKind::Cylinder { .. } => "cylinder",
        NodeKind::Cone { .. } => "cone",
        NodeKind::Torus { .. } => "torus",
        _ => return,
    };
    let Some(mat) = ctx.mats.list.get(m as usize) else { return };
    let Some(p) = mat.pattern.as_ref().filter(|p| p.kind == crate::pattern::Kind::Spun && !p.world) else { return };
    if p.axis.normalize_or_zero().dot(Vec3::Y).abs() > 0.9 || !ctx.spun_said.insert(m) {
        return;
    }
    let name = |v: f32, n: &str| if v.abs() > 0.9 { n.to_string() } else { String::new() };
    let axis = [name(p.axis.x, "x"), name(p.axis.z, "z")].concat();
    let axis = if axis.is_empty() { format!("{:?}", p.axis.to_array()) } else { format!("\"{axis}\"") };
    ctx.warnings.push(format!(
        "{path}: material {:?} has a spun pattern with axis {axis}, but this {what} turns around its own y axis: the rings go around the axis in the shape's own frame, before it is rotated, so they come out as streaks. Use axis: \"y\" (also when the shape is turned later, as revolve(...).rotate(90, 0, 0))",
        mat.name
    ));
}

fn compile_kind(kind: &NodeKind, ctx: &mut Ctx, inh: Inherit, path: &str) -> Result<Sdf> {
    spun_axis_check(ctx, kind, inh.m, path);
    let prim = |p: Prim| Sdf::Prim { prim: p, c: inh.c, m: inh.m };
    let kids = |ctx: &mut Ctx, children: &[Node]| -> Result<Vec<Sdf>> {
        children
            .iter()
            .enumerate()
            .map(|(i, ch)| compile(ch, ctx, inh, &format!("{path}[{i}]")))
            .collect()
    };

    Ok(match kind {
        NodeKind::Sphere { radius } => prim(Prim::Sphere { r: positive(path, "radius", *radius)? }),
        NodeKind::Box { size, round } => {
            for (v, n) in size.iter().zip(["width", "height", "depth"]) {
                positive(path, n, *v)?;
            }
            let half = Vec3::from(*size) * 0.5;
            let round = non_negative(path, "round", *round)?.min(half.min_element());
            prim(Prim::Box { half, round })
        }
        NodeKind::Cylinder { radius, height, round } => {
            let r = positive(path, "radius", *radius)?;
            let half_h = positive(path, "height", *height)? * 0.5;
            let round = non_negative(path, "round", *round)?.min(r.min(half_h));
            prim(Prim::Cylinder { r, half_h, round })
        }
        NodeKind::Capsule { from, to, radius, radius_end } => {
            let a = finite3(path, "from", *from)?;
            let b = finite3(path, "to", *to)?;
            let r = positive(path, "radius", *radius)?;
            match radius_end {
                None => prim(Prim::Capsule { a, b, r }),
                Some(r2) => prim(Prim::round_cone(a, b, r, non_negative(path, "radiusEnd", *r2)?)),
            }
        }
        NodeKind::Cone { bottom_radius, top_radius, height } => {
            let r1 = non_negative(path, "bottomRadius", *bottom_radius)?;
            let r2 = non_negative(path, "topRadius", *top_radius)?;
            if r1 == 0.0 && r2 == 0.0 {
                return Err(Error(format!("{path}: at least one cone radius must be > 0")));
            }
            prim(Prim::Cone { r1, r2, half_h: positive(path, "height", *height)? * 0.5 })
        }
        NodeKind::Torus { major_radius, minor_radius, arc_degrees } => {
            let major = positive(path, "majorRadius", *major_radius)?;
            let minor = positive(path, "minorRadius", *minor_radius)?;
            let arc = arc_degrees.unwrap_or(360.0);
            if !(arc.is_finite() && arc > 0.0 && arc <= 360.0) {
                return Err(Error(format!("{path}: arcDegrees must be > 0 and <= 360, got {arc}")));
            }
            prim(Prim::capped_torus(major, minor, arc))
        }
        NodeKind::Extrude { points, depth, round } => {
            let poly = polygon(path, points, false)?;
            let half_d = positive(path, "depth", *depth)? * 0.5;
            let round = non_negative(path, "round", *round)?.min(half_d);
            prim(Prim::Extrude { poly, half_d, round })
        }
        NodeKind::Sheet { points, triangles, thickness, flat, paint } => {
            let r = positive(path, "thickness", *thickness)? * 0.5;
            let pts: Vec<glam::Vec3> = points.iter().map(|p| glam::Vec3::from(*p)).collect();
            let sheet = crate::prim::Sheet::new(&pts, triangles, r).map_err(|e| Error(format!("{path}: {e}")))?;
            let mut out = prim(Prim::Sheet { sheet: Arc::new(sheet) });
            if !paint.is_empty() {
                // Paint read in the sheet's own flat frame: it follows the folds.
                let [cols, rows, width, depth] = flat.ok_or_else(|| Error(format!("{path}: paint on a sheet needs its flat grid (flat: [columns, rows, width, depth])")))?;
                let map = crate::surface::SheetFlat::new(&pts, triangles, cols as usize, rows as usize, width, depth).map_err(|e| Error(format!("{path}: {e}")))?;
                let map = Arc::new(crate::surface::LiftMap::Sheet(map));
                for (i, pd) in paint.iter().enumerate() {
                    let keep = Inherit { c: KEEP_COLOR, m: KEEP_MATERIAL };
                    let region = compile(&pd.region, ctx, keep, &format!("{path}.paint[{i}]"))?;
                    out = Sdf::Paint {
                        base: Box::new(out),
                        region: Box::new(Sdf::Lift { map: map.clone(), child: Box::new(region) }),
                        k: non_negative(path, "blend", pd.blend)?,
                        soft: false,
                    };
                }
            }
            out
        }
        NodeKind::MeshShape { file, node, look, look_blend, look_off, look_off_fade } => {
            let f = ctx.mats.meshes.get(file).ok_or_else(|| Error(format!("{path}: no mesh file {file:?} in the scene's meshes")))?;
            let src = crate::source::load(file, &f.name, &f.bytes, node.as_deref()).map_err(|e| Error(format!("{path}: {}: {e}", f.name)))?;
            if !src.closed() {
                let mut holes = Vec::new();
                if src.open_edges > 0 {
                    holes.push(format!("{} edges with one triangle (holes)", src.open_edges));
                }
                if src.odd_edges > 0 {
                    holes.push(format!("{} edges shared by more than two triangles", src.odd_edges));
                }
                ctx.warnings.push(format!(
                    "{path}: the mesh file {} is not closed ({}): inside and outside come from the winding number, which closes holes along a smooth patch; check the shape near them (render --source field)",
                    f.name,
                    holes.join(", ")
                ));
            }
            let shape = prim(Prim::Mesh { src: src.clone() });
            let blend = non_negative(path, "lookBlend", look_blend.unwrap_or(0.002))?;
            let off_fade = non_negative(path, "lookOffFade", look_off_fade.unwrap_or(0.005))?;
            let off = match look_off {
                Some(r) => Some(compile(r, ctx, inh, &format!("{path}.lookOff"))?),
                None => None,
            };
            if look != &Some(false) && src.has_look() {
                let set = crate::picture::PictureSet {
                    blend,
                    off: off.map(|o| (o, off_fade)),
                    views: Vec::new(),
                    region: None,
                    material: None,
                    fade: 80.0,
                    opacity: 1.0,
                    roughness: None,
                    metallic: None,
                    world: false,
                    source: Some(src),
                    own: (inh.c, inh.m),
                };
                Sdf::Picture { base: Box::new(shape), set: Arc::new(set) }
            } else {
                shape
            }
        }
        NodeKind::Drawing { lines, fills, glyphs, placed, depth } => {
            let fills = drawing_fills(fills, glyphs, placed).map_err(|e| Error(format!("{path}: {e}")))?;
            let art = crate::prim::Drawing::new(lines, &fills).map_err(|e| Error(format!("{path}: {e}")))?;
            prim(Prim::Drawing { art: Arc::new(art), half_d: positive(path, "depth", *depth)? * 0.5 })
        }
        NodeKind::Revolve { points } => {
            if let Some(i) = points.iter().position(|p| p[0] < 0.0) {
                return Err(Error(format!(
                    "{path}: point {i} has radius {} < 0 (revolve profiles are [radius, height] with radius >= 0)",
                    points[i][0]
                )));
            }
            prim(Prim::Revolve { poly: polygon(path, points, true)? })
        }
        NodeKind::Ellipsoid { radii } => {
            for (v, n) in radii.iter().zip(["radius x", "radius y", "radius z"]) {
                positive(path, n, *v)?;
            }
            prim(Prim::Ellipsoid { radii: (*radii).into() })
        }
        NodeKind::Union { children, smooth } => {
            let children = kids(ctx, children)?;
            if children.is_empty() {
                Sdf::Empty
            } else {
                Sdf::Union { children, k: non_negative(path, "smooth", *smooth)? }
            }
        }
        NodeKind::Intersect { children, smooth } => {
            // Each child's warnings, to look at again once all are known.
            let mut spans = Vec::with_capacity(children.len());
            let mut compiled = Vec::with_capacity(children.len());
            for (i, ch) in children.iter().enumerate() {
                let before = ctx.warnings.len();
                compiled.push(compile(ch, ctx, inh, &format!("{path}[{i}]"))?);
                spans.push(before..ctx.warnings.len());
            }
            let children = compiled;
            // A bend that folds over, cut down by the others to where its fold
            // does not show: its warning goes.
            let mut drop = Vec::new();
            for (i, c) in children.iter().enumerate() {
                let mut c = c;
                while let Sdf::Named { child, .. } = c {
                    c = child;
                }
                let Sdf::Bend { k, child } = c else { continue };
                let folds: Vec<usize> = spans[i].clone().filter(|&w| ctx.warnings[w].contains("folds the shape over")).collect();
                if folds.is_empty() {
                    continue;
                }
                let clip = children
                    .iter()
                    .enumerate()
                    .filter(|&(j, _)| j != i)
                    .map(|(_, o)| crate::bounds::bounds(o))
                    .fold(None, |acc: Option<crate::bounds::Aabb>, b| Some(acc.map_or(b, |a| a.intersect(&b))))
                    // And where the bent shape is at all.
                    .map(|clip| clip.intersect(&crate::bounds::bounds(c)));
                if clip.is_some_and(|clip| !bend_fold_shows(child, *k, &clip)) {
                    drop.extend(folds);
                }
            }
            drop.sort_unstable();
            for w in drop.into_iter().rev() {
                ctx.warnings.remove(w);
            }
            if children.is_empty() {
                Sdf::Empty
            } else {
                let k = non_negative(path, "smooth", *smooth)?;
                let sdf = Sdf::Intersect { children, k };
                if let Some(why) = empty_intersect(&sdf) {
                    ctx.warnings.push(format!(
                        "{path}: {EMPTY_INTERSECT}: {why}. Nothing is made there (and paint or a sticker on it finds no surface). Move the parts so they overlap, or check that each one is where you think (a part lifted or moved in only one of them)"
                    ));
                }
                sdf
            }
        }
        NodeKind::Subtract { base, cuts, smooth } => {
            let base = compile(base, ctx, inh, path)?;
            let cuts = kids(ctx, cuts)?;
            if cuts.is_empty() {
                base
            } else {
                Sdf::Subtract {
                    base: Box::new(base),
                    cut: Box::new(Sdf::Union { children: cuts, k: 0.0 }),
                    k: non_negative(path, "smooth", *smooth)?,
                }
            }
        }
        NodeKind::Paint { child, region, blend, feather, cover } => {
            let base = compile(child, ctx, inh, path)?;
            // The region keeps the base's material (and color) unless it sets its own.
            let keep = Inherit { c: KEEP_COLOR, m: KEEP_MATERIAL };
            let rpath = format!("{path}.region");
            let region = match sticker_in(region, ctx, keep, &rpath)? {
                Some((node, inh)) => {
                    let k = crate::surface::key(&["sticker", &serde_json::to_string(child).unwrap_or_default(), &serde_json::to_string(region).unwrap_or_default(), &ctx.defs_key()]);
                    let made = sticker(k, node, &base, inh, &rpath);
                    if let Ok(Sdf::Transform { child, .. }) = &made {
                        if let Sdf::Prim { prim: Prim::Sticker { map }, .. } = child.as_ref() {
                            if map.cut > 0.02 {
                                ctx.warnings.push(format!(
                                    "{rpath}: sticker: {:.0}% of the drawing lay beyond a sharp crease, on a face turned much further from the projector (it would come out stretched there), and is left out. To paint across the crease anyway, use one sticker per face, each thrown straight at its face",
                                    map.cut * 100.0
                                ));
                            }
                        }
                    }
                    made.map_err(|e| {
                        // The painted shape is empty: that is the news, not the sticker.
                        let empty: Vec<&String> = ctx.warnings.iter().filter(|w| w.starts_with(path) && w.contains(EMPTY_INTERSECT)).collect();
                        if let Some(w) = empty.first() {
                            Error(format!("{} (the painted shape is empty or partly empty: {w})", e.0))
                        } else if crate::bounds::bounds(&base).is_empty() {
                            Error(format!("{} (the painted shape is empty)", e.0))
                        } else {
                            e
                        }
                    })?
                }
                None => {
                    // The region's own material or color (put around the
                    // whole region) colors all of it: a tool's shape with its
                    // own steel and wood, painted on a board as a dark shadow,
                    // kept its steel and wood.
                    let (top, saw, over) = (ctx.region_top, ctx.region_saw, ctx.region_over);
                    (ctx.region_top, ctx.region_saw) = (true, false);
                    let r = compile(region, ctx, keep, &rpath);
                    (ctx.region_top, ctx.region_saw, ctx.region_over) = (top, saw, over);
                    r?
                }
            };
            // Marked under a name no part can have, for inspect.
            let region = if *cover { Sdf::Named { name: COVER_PAINT.to_string(), child: Box::new(region) } } else { region };
            match feather {
                Some(f) => {
                    if *blend > 0.0 {
                        return Err(Error(format!("{path}: paint takes blend (the color fades) or feather (the whole look fades), not both")));
                    }
                    Sdf::Paint { base: Box::new(base), region: Box::new(region), k: non_negative(path, "feather", *f)?, soft: true }
                }
                None => Sdf::Paint { base: Box::new(base), region: Box::new(region), k: non_negative(path, "blend", *blend)?, soft: false },
            }
        }
        NodeKind::OnSurface { child, target, dir } => {
            let frame = frame_of(*dir, path)?;
            let child = compile(child, ctx, inh, path)?;
            let b = crate::bounds::bounds(&child);
            if b.is_empty() || !b.min.is_finite() || !b.max.is_finite() {
                return Err(Error(format!("{path}: onSurface: the shape is empty")));
            }
            let area = crate::surface::footprint(&b, frame);
            let k = crate::surface::key(&[
                "onSurface",
                &serde_json::to_string(target).unwrap_or_default(),
                &format!("{frame:?} {area:?}"),
                &ctx.defs_key(),
            ]);
            let map = match crate::surface::recall(k) {
                Some(crate::surface::Measured::Map(m)) => m,
                _ => {
                    let target = measured(target, ctx, inh, path)?;
                    let m = Arc::new(
                        crate::surface::HeightMap::new(&target, frame, Some(area))
                            .ok_or_else(|| Error(format!("{path}: onSurface: nothing of the target is under the shape ({})", seen_along(*dir))))?,
                    );
                    crate::surface::remember(k, crate::surface::Measured::Map(m.clone()));
                    m
                }
            };
            // Parts of the shape over nothing of the target stay at the nearest edge's height.
            let (lo, hi) = crate::surface::footprint(&b, frame);
            let n = 12;
            let missed = (0..=n)
                .flat_map(|i| (0..=n).map(move |j| lo + (hi - lo) * Vec2::new(i as f32, j as f32) / n as f32))
                .filter(|uv| !map.sees(*uv))
                .count();
            if missed * 4 > (n + 1) * (n + 1) {
                ctx.warnings.push(format!(
                    "{path}: onSurface: over a quarter of the shape is over nothing of the target, {}; there it stays where the nearest edge of the target is",
                    seen_along(*dir)
                ));
            }
            Sdf::Lift { map: Arc::new(crate::surface::LiftMap::Height(map)), child: Box::new(child) }
        }
        NodeKind::DropOnto { child, target, dir, gap, align } => {
            let frame = frame_of(*dir, path)?;
            let child_ir = serde_json::to_string(child).unwrap_or_default();
            let mut child = compile(child, ctx, inh, path)?;
            if !gap.is_finite() {
                return Err(Error(format!("{path}: gap must be a finite number")));
            }
            let b = crate::bounds::bounds(&child);
            if b.is_empty() || !b.min.is_finite() || !b.max.is_finite() {
                return Err(Error(format!("{path}: dropOnto: the shape is empty")));
            }
            let k = crate::surface::key(&[
                "dropOnto",
                &serde_json::to_string(target).unwrap_or_default(),
                &child_ir,
                &format!("{frame:?} {align}"),
                &ctx.defs_key(),
            ]);
            let (turn, lift) = match crate::surface::recall(k) {
                Some(crate::surface::Measured::Drop(turn, mv)) => (turn, mv.dot(frame.up)),
                _ => {
                    let mut child = child.clone();
                    let target = measured(target, ctx, inh, path)?;
                    let tb = crate::bounds::bounds(&target);
                    if tb.is_empty() || !tb.min.is_finite() || !tb.max.is_finite() {
                        return Err(Error(format!("{path}: dropOnto: the target is empty")));
                    }
                    let (t_top, t_bottom) = crate::surface::span(&tb, frame);
                    let eps = tb.size().max_element() * 1e-4;
                    // Where both are, so the one placed off the target can be found.
                    let at = |v: Vec3| format!("[{}]", v.to_array().map(|x| format!("{}", (x * 1000.0).round() / 1000.0)).join(", "));
                    let nobody = || {
                        Error(format!(
                            "{path}: dropOnto: nothing of the target is under the shape ({}). The shape is around {} (from {} to {}); the target is from {} to {}. Move the shape over the target",
                            seen_along(*dir),
                            at(b.center()),
                            at(b.min),
                            at(b.max),
                            at(tb.min),
                            at(tb.max)
                        ))
                    };
                    let mut turn = None;
                    if *align {
                        // Turn around the middle so the shape's up stands along the surface there.
                        let mid = b.center();
                        let uv = frame.uv(mid);
                        let h = crate::surface::first_hits(&target, frame, &[uv], t_top + eps, t_bottom - eps, eps)[0].ok_or_else(nobody)?;
                        let tape = crate::tape::Tape::compile(&target);
                        let mut ev = crate::tape::Evaluator::new(&tape);
                        let at = frame.e1 * uv.x + frame.e2 * uv.y + frame.up * h;
                        let n = ev.normal(at, b.size().max_element() * 0.1);
                        let rot = Quat::from_rotation_arc(frame.up, n);
                        turn = Some((mid, rot));
                        child = Sdf::Transform { t: mid, rot, inv_rot: rot.inverse(), s: Vec3::ONE, s_min: 1.0, child: Box::new(
                            Sdf::Transform { t: -mid, rot: Quat::IDENTITY, inv_rot: Quat::IDENTITY, s: Vec3::ONE, s_min: 1.0, child: Box::new(child) },
                        ) };
                    }
                    let lift = crate::surface::lift_onto(&target, &child, frame, 40).ok_or_else(nobody)?;
                    crate::surface::remember(k, crate::surface::Measured::Drop(turn, frame.up * lift));
                    (turn, lift)
                }
            };
            if let Some((mid, rot)) = turn {
                child = Sdf::Transform { t: mid, rot, inv_rot: rot.inverse(), s: Vec3::ONE, s_min: 1.0, child: Box::new(
                    Sdf::Transform { t: -mid, rot: Quat::IDENTITY, inv_rot: Quat::IDENTITY, s: Vec3::ONE, s_min: 1.0, child: Box::new(child) },
                ) };
            }
            let t = frame.up * (lift + gap);
            Sdf::Transform { t, rot: Quat::IDENTITY, inv_rot: Quat::IDENTITY, s: Vec3::ONE, s_min: 1.0, child: Box::new(child) }
        }
        NodeKind::Sticker { .. } => {
            return Err(Error(format!("{path}: a sticker only works as what a shape is painted with: shape.paint(sticker(...))")));
        }
        NodeKind::Picture { child, views, region, material, fade, opacity, roughness, metallic, space } => {
            let base = compile(child, ctx, inh, path)?;
            if views.is_empty() {
                return Err(Error(format!("{path}: a picture needs at least one view")));
            }
            let views = views
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let at = format!("{path}.views[{i}]");
                    let img = ctx.mats.images.get(&v.image).ok_or_else(|| Error(format!("{at}: unknown image {:?}", v.image)))?;
                    let from = finite3(&at, "from", v.from)?;
                    let toward = finite3(&at, "toward", v.toward)?;
                    let up = v.up.map(|u| finite3(&at, "up", u)).transpose()?;
                    crate::picture::Projector::new(img.clone(), from, toward, up, v.width, v.height, v.perspective).map_err(|e| Error(format!("{at}: {e}")))
                })
                .collect::<Result<Vec<_>>>()?;
            let region = match region {
                Some(r) => Some(compile(r, ctx, Inherit::default(), &format!("{path}.region"))?),
                None => None,
            };
            let material = match material {
                Some(m) => Some(ctx.mats.id(m).map_err(|e| Error(format!("{path}: {e}")))?),
                None => None,
            };
            let fade = fade.unwrap_or(80.0);
            if !(fade > 0.0 && fade <= 90.0) {
                return Err(Error(format!("{path}: fade must be an angle above 0 and at most 90 degrees, got {fade}")));
            }
            let opacity = opacity.unwrap_or(1.0);
            if !(0.0..=1.0).contains(&opacity) {
                return Err(Error(format!("{path}: opacity must be between 0 and 1, got {opacity}")));
            }
            for (v, n) in [(roughness, "roughness"), (metallic, "metallic")] {
                if v.is_some_and(|v| !(0.0..=1.0).contains(&v)) {
                    return Err(Error(format!("{path}: {n} must be between 0 and 1, got {}", v.unwrap())));
                }
            }
            let world = match space.as_deref() {
                None | Some("shape") => false,
                Some("world") => true,
                Some(other) => return Err(Error(format!("{path}: space must be \"world\" or \"shape\", got {other:?}"))),
            };
            let set = crate::picture::PictureSet { views, region, material, fade, opacity, roughness: *roughness, metallic: *metallic, world, source: None, own: (Vec3::ZERO, 0), blend: 0.0, off: None };
            Sdf::Picture { base: Box::new(base), set: Arc::new(set) }
        }
        NodeKind::Transform { child, translate, rotate, scale } => {
            let t = finite3(path, "translate", translate.unwrap_or([0.0; 3]))?;
            let r = finite3(path, "rotate", rotate.unwrap_or([0.0; 3]))?;
            let s = finite3(path, "scale", scale.unwrap_or([1.0; 3]))?;
            if s.abs().min_element() < 1e-6 {
                return Err(Error(format!("{path}: scale components must not be 0")));
            }
            Sdf::transform(t, r.into(), s, compile(child, ctx, inh, path)?)
        }
        NodeKind::Mirror { child, axes } => {
            let a = axes.to_ascii_lowercase();
            if a.is_empty() || !a.chars().all(|c| matches!(c, 'x' | 'y' | 'z')) {
                return Err(Error(format!("{path}: axes must be a combination of x, y, z, got {axes:?}")));
            }
            let child = Box::new(compile(child, ctx, inh, path)?);
            let axes = [a.contains('x'), a.contains('y'), a.contains('z')];
            // Only the + side is kept (and copied onto the - side): a shape built
            // all on the - side vanishes.
            let b = crate::bounds::bounds(&child);
            for (i, name) in ["x", "y", "z"].iter().enumerate() {
                if axes[i] && !b.is_empty() && b.max[i] <= 0.0 {
                    ctx.warnings.push(format!(
                        "{path}: mirror {name} keeps the +{name} side and copies it onto -{name}, but the shape is all on the -{name} side, so nothing is left. Build it on the +{name} side (or flip it first)"
                    ));
                }
            }
            Sdf::Mirror { axes, child }
        }
        NodeKind::Repeat { child, spacing, count } => {
            let spacing = finite3(path, "spacing", *spacing)?;
            if count.iter().any(|&n| n == 0) {
                return Err(Error(format!("{path}: count must be >= 1 on every axis")));
            }
            for (i, axis) in ["x", "y", "z"].iter().enumerate() {
                if count[i] > 1 && spacing[i] == 0.0 {
                    return Err(Error(format!(
                        "{path}: spacing along {axis} is 0 with {} copies, so they would all sit in one spot. Give a spacing, or use count 1 on that axis",
                        count[i]
                    )));
                }
            }
            let count = Vec3::new(count[0] as f32, count[1] as f32, count[2] as f32);
            let spacing = spacing.abs();
            let child = compile(child, ctx, inh, path)?;
            // Each copy owns a cell `spacing` wide around its center; whatever
            // reaches past it is cut off.
            let b = crate::bounds::bounds(&child);
            if !b.is_empty() && b.min.is_finite() && b.max.is_finite() {
                let reach = b.min.abs().max(b.max.abs());
                for (i, axis) in ["x", "y", "z"].iter().enumerate() {
                    // Solid on either cell wall?
                    let (j, k) = ((i + 1) % 3, (i + 2) % 3);
                    let walls = [-0.5f32, 0.5].into_iter().flat_map(|side| {
                        (0..=16).flat_map(move |u| {
                            (0..=16).map(move |v| {
                                let mut p = Vec3::ZERO;
                                p[i] = side * spacing[i];
                                p[j] = b.min[j] + (b.max[j] - b.min[j]) * u as f32 / 16.0;
                                p[k] = b.min[k] + (b.max[k] - b.min[k]) * v as f32 / 16.0;
                                p
                            })
                        })
                    });
                    // Moved before it was repeated: the shape sits outside
                    // its own cell, so the cells cut most copies away (only
                    // what reaches into a cell at the end of the row is left).
                    let mid = b.center()[i];
                    if count[i] > 1.0 && mid.abs() > spacing[i] * 0.5 {
                        ctx.warnings.push(format!(
                            "{path}: repeat copies are cut away along {axis}: the shape sits {} from the origin, outside its own cell (±{}, spacing {}), so most copies are cut off and few or none are left. repeat copies around the origin: build the shape centered there and move it after, as .repeat(...).move(...), not .move(...).repeat(...)",
                            crate::inspect::sig(mid),
                            crate::inspect::sig(spacing[i] * 0.5),
                            crate::inspect::sig(spacing[i])
                        ));
                        continue;
                    }
                    if count[i] > 1.0 && reach[i] > spacing[i] * 0.505 && crosses(&child, walls, spacing[i] * 0.01) {
                        // The quick box is loose for some shapes (a prism's is half
                        // again too wide): say how far it really reaches.
                        let tight = crate::bounds::tight_bounds(&child, 6);
                        let real = if tight.is_empty() { reach[i] } else { tight.min[i].abs().max(tight.max[i].abs()) };
                        ctx.warnings.push(format!(
                            "{path}: repeat copies are cut off along {axis}: each copy reaches {} from its center, but its cell is only ±{} (spacing {}). Center the shape on the origin and keep it within half the spacing, or space copies further apart",
                            crate::inspect::sig(real),
                            crate::inspect::sig(spacing[i] * 0.5),
                            crate::inspect::sig(spacing[i])
                        ));
                    }
                }
            }
            Sdf::Repeat { spacing, count, child: Box::new(child) }
        }
        NodeKind::RadialRepeat { child, count } => {
            if *count == 0 {
                return Err(Error(format!("{path}: count must be >= 1")));
            }
            let child = compile(child, ctx, inh, path)?;
            if *count == 1 {
                child
            } else {
                // Fold toward wherever the child sits, so copy 0 stays in place.
                let b = crate::bounds::bounds(&child);
                let c = if b.is_empty() || !b.min.is_finite() || !b.max.is_finite() { Vec3::ZERO } else { b.center() };
                let phase = if c.x == 0.0 && c.z == 0.0 { 0.0 } else { c.z.atan2(c.x) };
                // Each copy owns a wedge 360°/count wide around it; whatever
                // reaches past it is cut off. (A shape around the axis itself,
                // a hub, is the same in every wedge.)
                let around_axis = b.min.x <= 0.0 && b.max.x >= 0.0 && b.min.z <= 0.0 && b.max.z >= 0.0;
                if !b.is_empty() && b.min.is_finite() && b.max.is_finite() && !around_axis {
                    let half = std::f32::consts::PI / *count as f32;
                    let spread = [(b.min.x, b.min.z), (b.min.x, b.max.z), (b.max.x, b.min.z), (b.max.x, b.max.z)]
                        .iter()
                        .map(|&(x, z)| crate::tape::wrap_angle(z.atan2(x) - phase).abs())
                        .fold(0.0f32, f32::max);
                    // Solid on either wedge wall? (The box around the shape can
                    // reach further than the shape itself.)
                    let r_max = [b.min.x.abs(), b.max.x.abs()].iter().fold(0.0f32, |m, &x| m.max(x)).hypot(b.min.z.abs().max(b.max.z.abs()));
                    let walls = [phase - half, phase + half].into_iter().flat_map(|a| {
                        (0..=48).flat_map(move |u| {
                            (0..=8).map(move |v| {
                                let r = r_max * u as f32 / 48.0;
                                Vec3::new(r * a.cos(), b.min.y + (b.max.y - b.min.y) * v as f32 / 8.0, r * a.sin())
                            })
                        })
                    });
                    if spread > half * 1.01 && crosses(&child, walls, r_max * 0.002) {
                        ctx.warnings.push(format!(
                            "{path}: radialRepeat copies may be cut off: the shape spans about {:.0}° around the Y axis, but each of the {count} copies gets {:.0}°. Make it narrower or use fewer copies",
                            spread.to_degrees() * 2.0,
                            half.to_degrees() * 2.0
                        ));
                    }
                }
                // On the axis and not the same turned (a spoke moved along Y
                // instead of out along X): every copy lies on the others.
                if !b.is_empty() && b.min.is_finite() && b.max.is_finite() && around_axis {
                    let size = b.size().max_element().max(1e-6);
                    let turn = Quat::from_rotation_y(std::f32::consts::TAU / *count as f32);
                    let n = 8;
                    let uneven = (0..=n).flat_map(|i| (0..=n).flat_map(move |j| (0..=n).map(move |k| (i, j, k)))).any(|(i, j, k)| {
                        let p = b.min + b.size() * Vec3::new(i as f32, j as f32, k as f32) / n as f32;
                        let d = child.dist(p);
                        d < size * 0.05 && (d - child.dist(turn * p)).abs() > size * 0.05
                    });
                    if uneven {
                        let c = b.center();
                        ctx.warnings.push(format!(
                            "{path}: radialRepeat turns copies around the Y axis, but the shape sits on that axis (its middle at [{:.3}, {:.3}, {:.3}]), so the {count} copies lie on top of each other there (each is the slice of the shape in its own wedge). For spokes or petals, move the shape out from the axis first, along X: box(...).move(r, 0, 0).radialRepeat(n)",
                            c.x, c.y, c.z
                        ));
                    }
                }
                Sdf::RadialRepeat { count: *count as f32, phase, child: Box::new(child) }
            }
        }
        NodeKind::Slice { child, normal, offset } => {
            let n = finite3(path, "normal", *normal)?;
            if n.length() < 1e-6 {
                return Err(Error(format!("{path}: normal must not be [0, 0, 0]")));
            }
            if !offset.is_finite() {
                return Err(Error(format!("{path}: offset must be a finite number")));
            }
            let (n, child) = (n.normalize(), compile(child, ctx, inh, path)?);
            // Wholly on the removed side: the part is gone without a word.
            let b = crate::bounds::bounds(&child);
            if !b.is_empty() && b.corners().iter().all(|c| c.dot(n) > *offset) {
                let near = b.corners().iter().map(|c| c.dot(n)).fold(f32::INFINITY, f32::min);
                let mut names: Vec<String> = crate::bounds::named_parts(&child).into_iter().map(|(n, _)| n).collect();
                names.dedup();
                let what = match names.len() {
                    0 => String::new(),
                    1 => format!(" (the part {})", names[0]),
                    _ => format!(" (the parts {})", names.join(", ")),
                };
                ctx.warnings.push(format!(
                    "{path}: slice leaves nothing{what}: all of the shape is on the side the normal points to (it starts {} past the plane), so the cut removes it all. The cut is in the shape's own frame, before it is moved: check the normal's sign and the offset",
                    crate::spatial::fmt_len(near - *offset)
                ));
            }
            Sdf::Slice { n, off: *offset, child: Box::new(child) }
        }
        NodeKind::Twist { child, degrees_per_unit } => {
            Sdf::Twist { k: turn_rate(path, *degrees_per_unit)?, child: Box::new(compile(child, ctx, inh, path)?) }
        }
        NodeKind::Bend { child, degrees_per_unit } => {
            let k = turn_rate(path, *degrees_per_unit)?;
            let child = compile(child, ctx, inh, path)?;
            if let Some(w) = bend_warning(&child, k, *degrees_per_unit) {
                ctx.warnings.push(format!("{path}: {w}"));
            }
            Sdf::Bend { k, child: Box::new(child) }
        }
        NodeKind::Warp { child, brushes } => {
            let warp = warp_brushes(path, brushes, ctx)?;
            let child = compile(child, ctx, inh, path)?;
            if warp.brushes.is_empty() {
                child
            } else {
                Sdf::Warp { warp: Arc::new(warp), child: Box::new(child) }
            }
        }
        NodeKind::Round { child, radius } => {
            let r = non_negative(path, "radius", *radius)?;
            Sdf::Round { r, child: Box::new(compile(child, ctx, inh, path)?) }
        }
        NodeKind::Shell { child, thickness } => {
            let t = positive(path, "thickness", *thickness)?;
            Sdf::Shell { t, child: Box::new(compile(child, ctx, inh, path)?) }
        }
        NodeKind::Band { child, center, axis, zero, from, to, thickness, gap, round, span } => {
            let v = |name: &str, a: [f32; 3]| -> Result<Vec3> {
                if a.iter().all(|x| x.is_finite() && x.abs() <= MAX_COORD) { Ok(Vec3::from(a)) } else { Err(Error(format!("{path}: band: {name} must be finite numbers"))) }
            };
            let center = v("center", center.unwrap_or([0.0; 3]))?;
            let axis = v("axis", *axis)?;
            if axis.length() < 1e-6 {
                return Err(Error(format!("{path}: band: axis must not be [0, 0, 0]")));
            }
            let axis = axis.normalize();
            // Angle 0 by default: forward (+Z), or up (+Y) for an axis along Z.
            let zero = match zero {
                Some(z) => v("zero", *z)?,
                None if axis.z.abs() > 0.99 => Vec3::Y,
                None => Vec3::Z,
            };
            if (zero - axis * zero.dot(axis)).length() < 1e-4 * zero.length().max(1e-9) || zero.length() < 1e-9 {
                return Err(Error(format!("{path}: band: zero must point away from the axis (not along it)")));
            }
            let profile = |name: &str, a: &crate::ir::BandAngle| -> Result<crate::band::Profile> {
                let pts: Vec<(f32, f32)> = match a {
                    crate::ir::BandAngle::One(d) => vec![(0.0, *d)],
                    crate::ir::BandAngle::Along(list) => list.iter().map(|p| (p[0], p[1])).collect(),
                };
                if pts.is_empty() || pts.iter().any(|(s, d)| !s.is_finite() || !d.is_finite() || d.abs() > 720.0) {
                    return Err(Error(format!("{path}: band: {name} must be degrees, or [along, degrees] points (at least one)")));
                }
                if pts.windows(2).any(|w| w[1].0 <= w[0].0) {
                    return Err(Error(format!("{path}: band: the points of {name} must go along the axis in order (each [along, degrees] further along than the one before)")));
                }
                Ok(crate::band::Profile(pts.into_iter().map(|(s, d)| (s, d.to_radians())).collect()))
            };
            let (f, t) = (profile("from", from)?, profile("to", to)?);
            // The edges may not cross: `to` at least `from` everywhere they are given.
            let stops: Vec<f32> = f.0.iter().chain(t.0.iter()).map(|p| p.0).collect();
            if stops.iter().any(|&s| t.at(s) < f.at(s)) {
                return Err(Error(format!("{path}: band: to must be at least from (the band runs from its from angle to its to angle, turning the way a rotation about the axis turns)")));
            }
            if stops.iter().any(|&s| t.at(s) - f.at(s) > std::f32::consts::TAU + 1e-4) {
                return Err(Error(format!("{path}: band: from and to are more than 360 degrees apart")));
            }
            let thickness = positive(path, "thickness", *thickness)?;
            if !gap.is_finite() || gap.abs() > MAX_COORD {
                return Err(Error(format!("{path}: band: gap must be a finite number")));
            }
            let round = non_negative(path, "round", *round)?;
            let span = match span {
                Some([a, b]) if a.is_finite() && b.is_finite() && a < b => Some((*a, *b)),
                Some(_) => return Err(Error(format!("{path}: band: span is [from, to] along the axis, from < to"))),
                None => None,
            };
            let child = compile(child, ctx, inh, path)?;
            let cb = crate::bounds::bounds(&child);
            // How far from the axis the band can reach (for steep edge profiles).
            let reach = if cb.is_empty() || !cb.min.is_finite() || !cb.max.is_finite() {
                1.0
            } else {
                cb.corners().iter().map(|c| (*c - center).reject_from_normalized(axis).length()).fold(0.0, f32::max) + gap.abs() + thickness
            };
            let band = crate::band::Band::new(center, axis, zero, f, t, thickness, *gap, round, span, reach);
            Sdf::Band { band: Arc::new(band), child: Box::new(child) }
        }
        NodeKind::Displace { child, amplitude, frequency, seed } => {
            if !(amplitude.is_finite() && amplitude.abs() <= MAX_COORD) {
                return Err(Error(format!("{path}: amplitude must be a finite number")));
            }
            let freq = positive(path, "frequency", *frequency)?;
            // Noise has detail every 1/frequency; finer than ~1 micrometer is meaningless.
            if freq > 1e6 {
                return Err(Error(format!("{path}: frequency must be at most 1e6, got {freq}")));
            }
            Sdf::Displace { amp: *amplitude, freq, seed: *seed, child: Box::new(compile(child, ctx, inh, path)?) }
        }
        NodeKind::Color { child, color } => {
            let c = parse_color(color).map_err(|e| Error(format!("{path}: {e}")))?;
            if ctx.region_over {
                return compile(child, ctx, inh, path);
            }
            ctx.region_saw |= ctx.region_top;
            let said = (!ctx.region_top).then(|| serde_json::to_value(&**child).ok().and_then(|v| colored_within(&v, ctx.mats))).flatten();
            if let Some(why) = said {
                ctx.warnings.push(format!(
                    "{path}: .color(\"{color}\") changes nothing: {why}, and inner colors win. To color it, put the color inside the material: shape.color(\"{color}\").material(m) keeps the material's finish (roughness, pattern) with this color"
                ));
            }
            compile(child, ctx, Inherit { c, ..inh }, path)?
        }
        NodeKind::Material { child, material } => {
            let m = ctx.mats.id(material).map_err(|e| Error(format!("{path}: {e}")))?;
            if ctx.region_over {
                return compile(child, ctx, inh, path);
            }
            ctx.region_saw |= ctx.region_top;
            let c = ctx.mats.list[m as usize].color.unwrap_or(inh.c);
            compile(child, ctx, Inherit { c, m }, path)?
        }
        NodeKind::Ref { def } => {
            let Some(node) = ctx.defs.get(def) else {
                let known: Vec<&str> = ctx.defs.keys().map(|k| k.as_str()).collect();
                return Err(Error(format!("{path}: unknown def {def:?} (defined: {known:?})")));
            };
            if let Some(start) = ctx.stack.iter().position(|d| d == def) {
                let cycle: Vec<&str> = ctx.stack[start..].iter().map(|s| s.as_str()).chain([def.as_str()]).collect();
                return Err(Error(format!("{path}: defs reference each other in a loop: {}", cycle.join(" -> "))));
            }
            ctx.stack.push(def.clone());
            let out = compile(node, ctx, inh, &format!("{path}({def})"));
            ctx.stack.pop();
            out?
        }
    })
}

/// The object's own material (the default when it sets none).
pub fn object_material(obj: &Object, mats: &Materials, path: &str) -> Result<u32> {
    Ok(object_inherit(obj, mats, path)?.m)
}

/// What an object's shapes inherit from the object's own material.
fn object_inherit(obj: &Object, mats: &Materials, path: &str) -> Result<Inherit> {
    let m = match &obj.material {
        None => return Ok(Inherit::default()),
        Some(MaterialRef::Id(id)) => mats.id(id).map_err(|e| Error(format!("{path}: {e}")))?,
        Some(MaterialRef::Inline(_)) => mats.inline_id(path).expect("inline materials are registered up front"),
    };
    Ok(Inherit { c: mats.list[m as usize].color.unwrap_or(DEFAULT_COLOR), m })
}

/// The object's own shape in its local space (children and transform excluded).
pub fn compile_object_shape(obj: &Object, ctx: &mut Ctx, path: &str) -> Result<Sdf> {
    let inh = object_inherit(obj, ctx.mats, path)?;
    let shape = match &obj.shape {
        Some(node) => compile(node, ctx, inh, path)?,
        None => return Ok(Sdf::Empty),
    };
    // A scene seen in its pose: the shape moved by its skeleton (see `pose`).
    Ok(match &obj.posing {
        Some(p) => crate::pose::pose_sdf(shape, p),
        None => shape,
    })
}

/// `focus`: only objects matching it (by name or path) and their children are
/// drawn; `shown` is whether an ancestor already matched.
fn compile_object_world(obj: &Object, ctx: &mut Ctx, parent: &str, focus: Option<&str>, shown: bool) -> Result<Sdf> {
    let path = crate::object_path(parent, &obj.name);
    let shown = shown || focus.is_none_or(|f| crate::focus_matches(f, &obj.name, &path));
    let mut parts = vec![if shown { compile_object_shape(obj, ctx, &path)? } else { Sdf::Empty }];
    for ch in &obj.children {
        parts.push(compile_object_world(ch, ctx, &path, focus, shown)?);
    }
    let t = &obj.transform;
    Ok(Sdf::transform(t.translate.into(), t.rotate, t.scale.into(), Sdf::Union { children: parts, k: 0.0 }))
}

/// Every object's own shape (without its children) placed in the world, with
/// its path, parents first.
pub fn compile_objects_world(scene: &Scene, mats: &Materials) -> Result<Vec<(String, Sdf)>> {
    fn walk(obj: &Object, ctx: &mut Ctx, parent: &str, above: &[(Vec3, [f32; 3], Vec3)], out: &mut Vec<(String, Sdf)>) -> Result<()> {
        let path = crate::object_path(parent, &obj.name);
        let t = &obj.transform;
        let mut chain = above.to_vec();
        chain.push((t.translate.into(), t.rotate, t.scale.into()));
        let own = compile_object_shape(obj, ctx, &path)?;
        let placed = chain.iter().rev().fold(own, |acc, &(t, r, s)| Sdf::transform(t, r, s, acc));
        out.push((path.clone(), placed));
        obj.children.iter().try_for_each(|c| walk(c, ctx, &path, &chain, out))
    }
    let mut ctx = Ctx::new(&scene.defs, mats);
    let mut out = Vec::new();
    for o in &scene.objects {
        walk(o, &mut ctx, "", &[], &mut out)?;
    }
    Ok(out)
}

/// All objects placed in world space, as one field (used for previews).
/// One top-level object of the scene, placed in the world (as `compile_world`
/// makes each).
pub fn compile_top(scene: &Scene, mats: &Materials, i: usize) -> Result<Sdf> {
    let mut ctx = Ctx::new(&scene.defs, mats);
    compile_object_world(&scene.objects[i], &mut ctx, "", None, false)
}

pub fn compile_world(scene: &Scene, mats: &Materials, focus: Option<&str>) -> Result<Sdf> {
    let mut ctx = Ctx::new(&scene.defs, mats);
    let parts = scene
        .objects
        .iter()
        .map(|o| compile_object_world(o, &mut ctx, "", focus, false))
        .collect::<Result<Vec<_>>>()?;
    Ok(Sdf::Union { children: parts, k: 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blended_paint_keeps_its_full_color_and_fades_outside() {
        let base = Sample { d: 0.0, c: Vec3::ZERO, m: 0, l: Vec3::NAN, soft: Soft::NONE };
        let at = |d: f32| paint(base, Sample { d, c: Vec3::ONE, m: 1, l: Vec3::NAN, soft: Soft::NONE }, 0.01);
        // Inside a thin region (just 1 mm deep): full color and its material.
        let inside = at(-0.001);
        assert_eq!((inside.c, inside.m), (Vec3::ONE, 1));
        // Outside: fading, base material.
        let half = at(0.005);
        assert!((half.c.x - 0.5).abs() < 1e-5 && half.m == 0, "{half:?}");
        assert_eq!(at(0.02).c, Vec3::ZERO);
    }
}
