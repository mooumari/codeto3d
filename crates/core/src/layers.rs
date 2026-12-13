//! Material layers: fills stacked over a material, each shown where its mask
//! says, like layers in a texture painting program. The masks are worked out
//! from the live shape (its edges, creases, which way it faces, where it
//! sits), so they follow the model when it changes.
//!
//! Previews of the exact shape and baked textures both call [`apply`]; every
//! mask works in world meters, so a layer looks the same in both.

use glam::Vec3;

use crate::pattern::{crevice_value, edge_value, fbm, smoothstep, Dirt, Finish, Pattern, Wear};

/// Where a layer shows, 0 to 1 at each surface point.
#[derive(Clone, Debug)]
pub enum Mask {
    /// Edges, corners and rims (the wear math; only its mask fields count).
    Edges(Wear),
    /// Creases, seams, inside corners and where other objects come close
    /// (the dirt math).
    Crevices(Dirt),
    /// Surfaces facing `dir`: 1 facing it exactly, 0 from `cos_zero` (the
    /// cosine of the angle where it stops) and beyond.
    Facing { dir: Vec3, cos_zero: f32 },
    /// Blotches `scale` meters across, covering about `amount` of the surface.
    Noise(Noise),
    /// 0 at `from` meters along `axis` (world), 1 at `to`, smooth between.
    Height { axis: Vec3, from: f32, to: f32 },
    /// Drips running along a direction (down), on walls and slopes only (a
    /// face looking along it has nothing to run down).
    Streaks(Streaks),
    /// Parts that stick out or are thin at the size `width` (meters).
    Exposed { width: f32, amount: f32 },
    /// Inside a shape (world space), fading out over `fade` meters around it.
    Within { shape: std::sync::Arc<crate::sdf::Sdf>, fade: f32 },
    /// All of them (multiplied).
    And(Vec<Mask>),
    /// Any of them (the strongest).
    Or(Vec<Mask>),
    Not(Box<Mask>),
    /// The whole surface.
    Everywhere,
}

#[derive(Clone, Debug)]
pub struct Noise {
    pub scale: f32,
    pub seed: u32,
    /// Noise value where the mask is half on, and half the width of its fade.
    threshold: f32,
    soft: f32,
    amount: f32,
}

impl Noise {
    /// `amount`: share of the surface covered (0 to 1). `softness`: 0 a hard
    /// border, 1 a wide fade.
    pub fn new(scale: f32, amount: f32, softness: f32, seed: u32) -> Noise {
        // The noise's spread, measured once: so `amount` is the share covered.
        let mut v: Vec<f32> = (0..4096)
            .map(|i| {
                let f = i as f32;
                fbm(Vec3::new(f * 0.7371, (f * 1.913).sin() * 40.0, f * 0.1931), 4, seed ^ 0x9e3)
            })
            .collect();
        v.sort_by(|a, b| a.total_cmp(b));
        let q = |t: f32| v[((t * (v.len() - 1) as f32).round() as usize).min(v.len() - 1)];
        let amount = amount.clamp(0.0, 1.0);
        let soft = (softness.clamp(0.0, 1.0) * (q(0.9) - q(0.1))).max(1e-4);
        // The threshold where the faded mask's average is `amount` (a wide fade
        // reaches far into the common middle values, so it is not simply the
        // quantile).
        let cover = |t: f32| v.iter().map(|&x| smoothstep(t - soft, t + soft, x)).sum::<f32>() / v.len() as f32;
        let (mut lo, mut hi) = (q(0.0) - soft, q(1.0) + soft);
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            if cover(mid) > amount {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Noise { scale, seed, threshold: 0.5 * (lo + hi), soft, amount }
    }

    fn value(&self, p: Vec3) -> f32 {
        if self.amount <= 0.0 {
            return 0.0;
        }
        if self.amount >= 1.0 {
            return 1.0;
        }
        let v = fbm(p / self.scale, 4, self.seed ^ 0x9e3);
        smoothstep(self.threshold - self.soft, self.threshold + self.soft, v)
    }
}

/// How much the spot sticks out at the size `width`: step `width` along the
/// surface in eight directions and see how far the surface has fallen away
/// there. On a flat face (however thin the part, whatever it is joined to)
/// the steps stay on the surface; past an edge, a rim, a knob or a ridge they
/// land in the open; in a hollow they land inside. A groove (a narrow waist,
/// where a leg meets the body) also has the surface close in front: looking
/// `width` out, it gets none.
fn exposed(s: &mut Spot, width: f32, amount: f32) -> f32 {
    let (t1, t2) = s.n.any_orthonormal_pair();
    let mut sum = 0.0;
    for k in 0..8 {
        let (sn, cs) = (k as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
        sum += ((s.dist)((t1 * cs + t2 * sn) * width, false) / width).clamp(-1.0, 1.0);
    }
    // At a square edge three of the eight steps land past it: 1 + 2 * 0.71.
    let e = (sum / 2.414).clamp(0.0, 1.0);
    let lo = 0.75 * (1.0 - amount);
    let v = smoothstep(lo, lo + 0.3, e);
    if v <= 0.0 {
        return 0.0;
    }
    let d_out = (s.dist)(s.n * width, false);
    v * (1.0 - smoothstep(0.05, 0.25, 1.0 - d_out / width))
}

/// Drips: each starts somewhere at random, runs `length` (give or take half)
/// along `dir`, and grows thinner and fainter toward its end, wobbling a
/// little. Seen across the direction, space is cut into cells 3 widths wide;
/// along it, into slots; each cell and slot holds one drip with chance
/// `amount`.
#[derive(Clone, Debug)]
pub struct Streaks {
    pub dir: Vec3,
    u: Vec3,
    v: Vec3,
    width: f32,
    length: f32,
    amount: f32,
    softness: f32,
    seed: u32,
    /// Where they start: each runs down from the top of where this mask
    /// shows (looking back up the drip), instead of from a random spot.
    pub from: Option<Box<Mask>>,
}

impl Streaks {
    pub fn new(dir: Vec3, width: f32, length: f32, amount: f32, softness: f32, seed: u32) -> Streaks {
        let dir = dir.normalize();
        let (u, v) = dir.any_orthonormal_pair();
        Streaks { dir, u, v, width, length, amount, softness, seed, from: None }
    }

    pub fn from(mut self, m: Mask) -> Streaks {
        self.from = Some(Box::new(m));
        self
    }

    /// Streaks running from where `from` shows: thin runs in columns across
    /// the direction (each with chance `amount`), each as strong as the source
    /// up the run, fading over its own length.
    fn value_from(&self, from: &Mask, s: &mut Spot) -> f32 {
        use crate::noise::hash;
        let rnd = |x: i32, y: i32, salt: u32| (hash(x, y, 7, self.seed.wrapping_mul(0x2c1b_3c6d) ^ salt) >> 8) as f32 / (1u32 << 24) as f32;
        let p = s.p;
        let along = p.dot(self.dir);
        let a = glam::Vec2::new(p.dot(self.u), p.dot(self.v));
        let cs = self.width * 1.6;
        let c0 = (a / cs).floor();
        let n2 = glam::Vec2::new(s.n.dot(self.u), s.n.dot(self.v)).normalize_or_zero();
        let soft = 0.15 + 0.7 * self.softness;
        // The columns this point lies in: (length, how far across from its middle / its radius at the source).
        let mut cols: Vec<(f32, f32, f32)> = Vec::new();
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (cx, cy) = (c0.x as i32 + dx, c0.y as i32 + dy);
                if rnd(cx, cy, 0x22) >= self.amount {
                    continue;
                }
                let len = self.length * (0.5 + rnd(cx, cy, 0x33));
                let wobble = self.width * 0.25 * (along / (self.length * 0.35) + rnd(cx, cy, 0x44) * 6.3).sin();
                let sway = glam::Vec2::from_angle(rnd(cx, cy, 0x99) * std::f32::consts::TAU) * wobble;
                let center = glam::Vec2::new(cx as f32 + 0.2 + 0.6 * rnd(cx, cy, 0x55), cy as f32 + 0.2 + 0.6 * rnd(cx, cy, 0x66)) * cs + sway;
                let rad = self.width * 0.5 * (0.7 + 0.6 * rnd(cx, cy, 0x77));
                let off = a - center;
                let r = (off - n2 * off.dot(n2)).length();
                if r < rad {
                    cols.push((len, r, rad));
                }
            }
        }
        if cols.is_empty() {
            return 0.0;
        }
        // The source up the run, in steps no longer than a streak is wide.
        let reach = cols.iter().map(|c| c.0).fold(0.0, f32::max);
        let steps = ((reach / self.width.max(reach / 48.0)).ceil() as usize).clamp(4, 48);
        let mut best: f32 = 0.0;
        let dist = &mut *s.dist;
        let mut src_at = |t: f32| {
            let o = -self.dir * t;
            from.value(&mut Spot { p: p + o, n: s.n, foot: s.foot, dist: &mut |q, others| dist(o + q, others) })
        };
        // A run starts at the top of the source: looking up from here, the
        // first place where the source stops (a band "everything below this
        // line" starts its runs at the line, not all over). Found between two
        // steps by where the source crosses one half, so runs stay smooth.
        let dt = reach / steps as f32;
        let (mut prev, mut peak) = (src_at(0.0), 0.0f32);
        let mut top = None;
        for i in 1..=steps + 1 {
            if prev >= 0.5 {
                peak = peak.max(prev);
            } else {
                peak = 0.0;
            }
            let t = dt * i as f32;
            let cur = src_at(t);
            if prev >= 0.5 && cur < 0.5 {
                top = Some((t - dt + dt * (prev - 0.5) / (prev - cur), peak));
                break;
            }
            prev = cur;
        }
        let Some((t, strength)) = top else { return 0.0 };
        for &(len, r, rad) in &cols {
            if t > len {
                continue;
            }
            let taper = 1.0 - t / len;
            let rr = rad * (0.35 + 0.65 * taper);
            let edge = 1.0 - smoothstep(rr * (1.0 - soft), rr, r);
            best = best.max(strength * edge * taper.powf(0.6));
        }
        best
    }

    /// At the point `p` of a surface facing `n`.
    fn value(&self, p: Vec3, n: Vec3) -> f32 {
        use crate::noise::hash;
        let rnd = |x: i32, y: i32, z: i32, salt: u32| (hash(x, y, z, self.seed.wrapping_mul(0x2c1b_3c6d) ^ salt) >> 8) as f32 / (1u32 << 24) as f32;
        let along = p.dot(self.dir);
        let a = glam::Vec2::new(p.dot(self.u), p.dot(self.v));
        let cs = self.width * 3.0;
        let period = self.length * 2.2;
        let c0 = (a / cs).floor();
        // A drip is a thin sheet standing across the surface: how far a point
        // is from it counts only along the surface (a drip whose middle is
        // off the surface still crosses it).
        let n2 = glam::Vec2::new(n.dot(self.u), n.dot(self.v)).normalize_or_zero();
        let soft = 0.15 + 0.7 * self.softness;
        let mut best: f32 = 0.0;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (cx, cy) = (c0.x as i32 + dx, c0.y as i32 + dy);
                let phase = rnd(cx, cy, 0, 0x11) * period;
                let k = ((along - phase) / period).floor();
                let t = along - phase - k * period;
                let k = k as i32;
                if rnd(cx, cy, k, 0x22) >= self.amount {
                    continue;
                }
                let len = self.length * (0.5 + rnd(cx, cy, k, 0x33));
                if t > len {
                    continue;
                }
                let wobble = self.width * 0.25 * (along / (self.length * 0.35) + rnd(cx, cy, k, 0x44) * 6.3).sin();
                let sway = glam::Vec2::from_angle(rnd(cx, cy, k, 0x99) * std::f32::consts::TAU) * wobble;
                let center = glam::Vec2::new(cx as f32 + 0.2 + 0.6 * rnd(cx, cy, k, 0x55), cy as f32 + 0.2 + 0.6 * rnd(cx, cy, k, 0x66)) * cs + sway;
                let taper = 1.0 - t / len;
                let rad = self.width * 0.5 * (0.7 + 0.6 * rnd(cx, cy, k, 0x77)) * (0.35 + 0.65 * taper);
                let off = a - center;
                let r = (off - n2 * off.dot(n2)).length();
                let edge = 1.0 - smoothstep(rad * (1.0 - soft), rad, r);
                let start = smoothstep(0.0, 0.06 * len, t);
                best = best.max(edge * start * taper.powf(0.6) * (0.75 + 0.25 * rnd(cx, cy, k, 0x88)));
            }
        }
        best
    }
}

/// One layer: a fill (what it changes) and a mask (where).
#[derive(Clone, Debug)]
pub struct Layer {
    pub name: String,
    /// Linear RGB; None keeps the color under it.
    pub color: Option<Vec3>,
    pub metallic: Option<f32>,
    pub roughness: Option<f32>,
    /// A pattern inside the layer (worked out in world space).
    pub pattern: Option<Pattern>,
    /// Multiplies the mask: 0.5 lets half of what is under show through.
    pub opacity: f32,
    /// How high the layer stands, in meters: its borders tilt the surface
    /// like thick paint (negative: sunk in, like an etched line).
    pub bump: f32,
    /// None: everywhere.
    pub mask: Option<Mask>,
    /// Multiply the color under it by the layer's color, instead of covering it.
    pub multiply: bool,
    /// How solid the surface is where it shows (see-through materials only).
    pub alpha: Option<f32>,
    /// One of the scene's layers or lights (`settings.layers`, `lights`),
    /// stacked on every material after its own.
    pub scene: bool,
    /// A lamp: adds its light instead of a fill (see [`Light`]).
    pub light: Option<Light>,
}

/// A lamp of `settings.lights`, painted onto the surface: it adds the
/// surface's own color (as it was before the scene's layers: its paint, not
/// a night tint over it) times the light's color, most where the surface
/// faces it, fading smoothly to nothing at `range`. No shadows.
#[derive(Clone, Debug)]
pub struct Light {
    pub at: Vec3,
    /// Linear RGB times the strength.
    pub color: Vec3,
    pub range: f32,
}

impl Light {
    /// How much of its color it adds at the spot (0 far away, 1 right by it
    /// and facing it).
    pub fn reach(&self, p: Vec3, n: Vec3) -> f32 {
        let to = self.at - p;
        let d = to.length();
        if d >= self.range {
            return 0.0;
        }
        let fall = (1.0 - (d / self.range).powi(2)).powi(2);
        // Lambert with a little wrap round the side; none on faces turned
        // away (a roof's top under a lamp hanging inside).
        let facing = if d > 1e-6 { ((n.dot(to / d) + 0.25) / 1.25).max(0.0) } else { 1.0 };
        fall * facing
    }

    /// The most it can add anywhere in the box `b` (world), as a share of
    /// the surface's own color: its strongest channel where the box comes
    /// nearest. 0 when the box is out of its range.
    pub fn most_in(&self, b: &crate::bounds::Aabb) -> f32 {
        if b.is_empty() {
            return 0.0;
        }
        let d = (self.at.clamp(b.min, b.max) - self.at).length();
        if d >= self.range {
            return 0.0;
        }
        (1.0 - (d / self.range).powi(2)).powi(2) * self.color.max_element()
    }
}

/// Below this a light adds less than half a level of 255 to any color (the
/// added light is the surface's own color times this: in sRGB about 106
/// levels times it at most), so where it adds no more it is left out.
pub const LIGHT_UNSEEN: f32 = 0.004;

/// A surface point, everything in world meters.
pub struct Spot<'a> {
    pub p: Vec3,
    /// Unit outward normal.
    pub n: Vec3,
    /// How wide one pixel or texel is on the surface.
    pub foot: f32,
    /// The distance at the point moved by `o`; with `others`, the nearest of
    /// the object and the objects around it.
    pub dist: &'a mut dyn FnMut(Vec3, bool) -> f32,
}

impl Mask {
    /// Whether it is surely 0 everywhere in the box `b` (world): a band by
    /// height the box lies wholly outside (on the side where it is 0), or
    /// all of them with one such. Others may show anywhere: false.
    pub fn zero_in(&self, b: &crate::bounds::Aabb) -> bool {
        if b.is_empty() {
            return true;
        }
        match self {
            Mask::Height { axis, from, to } => {
                let along = b.corners().map(|c| c.dot(*axis));
                let (lo, hi) = (along.iter().copied().fold(f32::INFINITY, f32::min), along.iter().copied().fold(f32::NEG_INFINITY, f32::max));
                if to > from {
                    hi <= *from
                } else if to < from {
                    lo >= *from
                } else {
                    false
                }
            }
            Mask::And(ms) => ms.iter().any(|m| m.zero_in(b)),
            Mask::Or(ms) => !ms.is_empty() && ms.iter().all(|m| m.zero_in(b)),
            _ => false,
        }
    }

    pub fn value(&self, s: &mut Spot) -> f32 {
        match self {
            Mask::Edges(w) => edge_value(w, s.p, &mut |o| (s.dist)(o, false)),
            Mask::Crevices(d) => crevice_value(d, s.p, s.dist),
            Mask::Facing { dir, cos_zero } => smoothstep(*cos_zero, 1.0, s.n.dot(*dir)),
            Mask::Noise(nz) => nz.value(s.p),
            Mask::Height { axis, from, to } => {
                let t = (s.p.dot(*axis) - from) / (to - from);
                smoothstep(0.0, 1.0, t)
            }
            Mask::Streaks(st) => {
                let side = smoothstep(0.05, 0.3, 1.0 - s.n.dot(st.dir).abs());
                if side <= 0.0 {
                    0.0
                } else if crate::noise::quiet() {
                    // Random runs: about as much as they cover on average.
                    side * st.amount * 0.5 * st.from.as_deref().map_or(1.0, |m| m.value(s))
                } else if let Some(from) = &st.from {
                    side * st.value_from(from, s)
                } else {
                    side * st.value(s.p, s.n)
                }
            }
            Mask::Exposed { width, amount } => exposed(s, *width, *amount),
            Mask::Within { shape, fade } => {
                let d = shape.sample(s.p).d;
                if *fade > 0.0 { 1.0 - smoothstep(0.0, *fade, d) } else if d <= 0.0 { 1.0 } else { 0.0 }
            }
            Mask::And(ms) => {
                let mut v = 1.0;
                for m in ms {
                    v *= m.value(s);
                    if v <= 0.0 {
                        break;
                    }
                }
                v
            }
            Mask::Or(ms) => {
                let mut v: f32 = 0.0;
                for m in ms {
                    v = v.max(m.value(s));
                    if v >= 1.0 {
                        break;
                    }
                }
                v
            }
            Mask::Not(m) => 1.0 - m.value(s),
            Mask::Everywhere => 1.0,
        }
    }
}

impl Layer {
    /// How strongly the layer shows at the spot: its mask times its opacity.
    pub fn strength(&self, s: &mut Spot) -> f32 {
        if let Some(l) = &self.light {
            return (l.reach(s.p, s.n) * l.color.max_element()).min(1.0);
        }
        match &self.mask {
            Some(m) => m.value(s) * self.opacity,
            None => self.opacity,
        }
    }
}

/// The layers stacked over a surface point's finish and normal (world space),
/// first to last.
pub fn apply(layers: &[Layer], s: &mut Spot, f: Finish, n: Vec3) -> (Finish, Vec3) {
    let (f, n, _) = apply_alpha(layers, s, f, n, 1.0);
    (f, n)
}

/// [`apply`], also stacking the layers' `alpha` over the surface's `alpha`
/// (how solid it is: a see-through material's opacity).
pub fn apply_alpha(layers: &[Layer], s: &mut Spot, f: Finish, n: Vec3, alpha: f32) -> (Finish, Vec3, f32) {
    if alpha < 1.0 {
        // See-through: what is behind the glass is not a crevice in it.
        let dist = &mut *s.dist;
        let mut own = Spot { p: s.p, n: s.n, foot: s.foot, dist: &mut |q, _| dist(q, false) };
        return stack(layers, &mut own, f, n, alpha);
    }
    stack(layers, s, f, n, alpha)
}

fn stack(layers: &[Layer], s: &mut Spot, f: Finish, n: Vec3, alpha: f32) -> (Finish, Vec3, f32) {
    let (mut f, mut n, mut alpha) = (f, n, alpha);
    // The color before the scene's layers: what lights shine on.
    let mut lit: Option<Vec3> = None;
    for l in layers {
        if l.scene && lit.is_none() {
            lit = Some(f.color);
        }
        if let Some(light) = &l.light {
            let v = light.reach(s.p, s.n);
            if v > 0.0 {
                f.color += lit.unwrap_or(f.color) * light.color * v;
            }
            continue;
        }
        let v = l.strength(s);
        if l.bump != 0.0 {
            n = bumped(l, s, v, n);
        }
        if v <= 0.0 {
            continue;
        }
        let mut color = l.color.unwrap_or(f.color);
        let mut roughness = l.roughness.unwrap_or(f.roughness);
        let mut ln = n;
        if let Some(pat) = &l.pattern {
            let look = pat.look(s.p, n, color, roughness, s.foot);
            (color, roughness, ln) = (look.color, look.roughness, look.normal);
        }
        if l.multiply && (l.color.is_some() || l.pattern.is_some()) {
            color *= f.color;
        }
        f.color = f.color.lerp(color, v);
        f.roughness += (roughness - f.roughness) * v;
        f.metallic += (l.metallic.unwrap_or(f.metallic) - f.metallic) * v;
        n = n.lerp(ln, v).normalize_or(n);
        if let Some(a) = l.alpha {
            alpha += (a - alpha) * v;
        }
    }
    (f, n, alpha)
}

/// The normal tilted where the layer's strength changes along the surface, as
/// if it stood `bump` meters high.
fn bumped(l: &Layer, s: &mut Spot, v0: f32, n: Vec3) -> Vec3 {
    let e = s.foot.max(1e-5);
    let (t1, t2) = s.n.any_orthonormal_pair();
    let mut at = |t: Vec3| {
        let o = t * e;
        // Back onto the surface (it curves away from a flat step).
        let o = o - s.n * (s.dist)(o, false);
        let dist = &mut *s.dist;
        let mut moved = Spot { p: s.p + o, n: s.n, foot: s.foot, dist: &mut |q, others| dist(o + q, others) };
        l.strength(&mut moved)
    };
    let g = t1 * (at(t1) - v0) / e + t2 * (at(t2) - v0) / e;
    let tilt = g * l.bump;
    // At most about 35 degrees (more reads as noise, not as a raised edge).
    let tilt = tilt * (0.7 / tilt.length().max(0.7));
    (n - tilt).normalize_or(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_top(p: Vec3) -> impl FnMut(Vec3, bool) -> f32 {
        move |o, _| (p + o).y
    }

    #[test]
    fn noise_covers_about_its_amount() {
        for amount in [0.1f32, 0.3, 0.5, 0.8] {
            let nz = Noise::new(0.05, amount, 0.0, 7);
            let n = 4000;
            let on = (0..n).filter(|&i| nz.value(Vec3::new(i as f32 * 0.0173, 0.0, (i % 97) as f32 * 0.031)) > 0.5).count() as f32 / n as f32;
            assert!((on - amount).abs() < 0.08, "amount {amount}: covers {on}");
        }
        // With soft borders too: the faded mask averages to the amount.
        for amount in [0.03f32, 0.1, 0.3, 0.5] {
            let nz = Noise::new(0.05, amount, 1.0, 7);
            let n = 6000;
            let mean = (0..n).map(|i| nz.value(Vec3::new(i as f32 * 0.0173, (i % 13) as f32 * 0.05, (i % 97) as f32 * 0.031))).sum::<f32>() / n as f32;
            assert!((mean - amount).abs() < 0.03 + 0.15 * amount, "soft, amount {amount}: averages {mean}");
        }
        assert_eq!(Noise::new(0.05, 0.0, 0.3, 1).value(Vec3::ONE), 0.0);
        assert_eq!(Noise::new(0.05, 1.0, 0.3, 1).value(Vec3::ONE), 1.0);
    }

    #[test]
    fn facing_height_and_combinations() {
        let up = Mask::Facing { dir: Vec3::Y, cos_zero: 0.5 };
        let p = Vec3::ZERO;
        let mut d = flat_top(p);
        let mut s = Spot { p, n: Vec3::Y, foot: 0.001, dist: &mut d };
        assert_eq!(up.value(&mut s), 1.0);
        s.n = Vec3::X;
        assert_eq!(up.value(&mut s), 0.0);
        s.n = Vec3::new(1.0, 1.0, 0.0).normalize(); // 45 degrees: some
        let v = up.value(&mut s);
        assert!(v > 0.1 && v < 0.9, "{v}");
        let mud = Mask::Height { axis: Vec3::Y, from: 0.3, to: 0.0 };
        for (y, want) in [(0.5, 0.0), (0.0, 1.0), (-1.0, 1.0)] {
            s.p = Vec3::new(0.0, y, 0.0);
            assert_eq!(mud.value(&mut s), want, "height at {y}");
        }
        s.p = Vec3::new(0.0, 0.15, 0.0);
        assert!((mud.value(&mut s) - 0.5).abs() < 1e-5);
        let and = Mask::And(vec![mud.clone(), Mask::Not(Box::new(mud.clone()))]);
        let or = Mask::Or(vec![mud.clone(), Mask::Not(Box::new(mud.clone()))]);
        assert!((and.value(&mut s) - 0.25).abs() < 1e-5);
        assert!((or.value(&mut s) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn streaks_run_down_walls_only() {
        let st = Mask::Streaks(Streaks::new(-Vec3::Y, 0.01, 0.2, 0.6, 0.5, 3));
        let mut d = flat_top(Vec3::ZERO);
        let mut at = |p: Vec3, n: Vec3| st.value(&mut Spot { p, n, foot: 0.001, dist: &mut d });
        // A wall facing +z, sampled on a grid: some of it streaked, and a
        // streaked spot is mostly still streaked 2 cm further down, but not
        // 2 cm to the side.
        let (mut on, mut down, mut side, mut total) = (0, 0, 0, 0);
        for i in 0..200 {
            for j in 0..100 {
                let p = Vec3::new(i as f32 * 0.003, j as f32 * 0.01, 0.0);
                total += 1;
                if at(p, Vec3::Z) > 0.3 {
                    on += 1;
                    down += (at(p - Vec3::Y * 0.02, Vec3::Z) > 0.1) as i32;
                    side += (at(p + Vec3::X * 0.02, Vec3::Z) > 0.1) as i32;
                }
            }
        }
        let share = on as f32 / total as f32;
        assert!(share > 0.03 && share < 0.4, "covers {share}");
        assert!(down as f32 > on as f32 * 0.7 && (side as f32) < on as f32 * 0.4, "on {on}, still on below {down}, beside {side}");
        // Nothing on a top.
        assert!((0..500).all(|i| at(Vec3::new(i as f32 * 0.003, 0.5, i as f32 * 0.0017), Vec3::Y) == 0.0));
    }

    #[test]
    fn exposed_finds_knobs_not_floors_or_grooves() {
        let m = Mask::Exposed { width: 0.03, amount: 0.5 };
        let value = |p: Vec3, n: Vec3, f: &dyn Fn(Vec3) -> f32| {
            let mut d = |o: Vec3, _: bool| f(p + o);
            m.value(&mut Spot { p, n, foot: 0.001, dist: &mut d })
        };
        // A flat floor: none.
        assert_eq!(value(Vec3::ZERO, Vec3::Y, &|q| q.y), 0.0);
        // The top of a 2 cm knob: full.
        let knob = |q: Vec3| q.length() - 0.02;
        assert!(value(Vec3::Y * 0.02, Vec3::Y, &knob) > 0.9);
        // The waist where two balls meet: close to the far side, like a knob,
        // but a groove: none.
        let pair = |q: Vec3| ((q - Vec3::X * 0.045).length() - 0.05).min((q + Vec3::X * 0.045).length() - 0.05);
        let waist = Vec3::Y * (0.05f32 * 0.05 - 0.045 * 0.045).sqrt();
        assert_eq!(value(waist, Vec3::Y, &pair), 0.0);
        // A thin sheet (4 mm, as thin as the width): its face gets none, its rim does.
        let m4 = Mask::Exposed { width: 0.004, amount: 0.5 };
        let sheet = |q: Vec3| {
            let d = q.abs() - Vec3::new(0.2, 0.2, 0.002);
            d.max(Vec3::ZERO).length() + d.max_element().min(0.0)
        };
        let v4 = |p: Vec3, n: Vec3| {
            let mut d = |o: Vec3, _: bool| sheet(p + o);
            m4.value(&mut Spot { p, n, foot: 0.001, dist: &mut d })
        };
        assert_eq!(v4(Vec3::new(0.0, 0.0, 0.002), Vec3::Z), 0.0);
        assert_eq!(v4(Vec3::new(0.15, -0.1, 0.002), Vec3::Z), 0.0);
        assert!(v4(Vec3::new(0.1999, 0.0, 0.002), Vec3::Z) > 0.9);
        // A lid joined onto a box: the field inside is shallow along the seam,
        // but the lid's top is flat: none.
        let boxd = |q: Vec3, c: Vec3, h: Vec3| {
            let d = (q - c).abs() - h;
            d.max(Vec3::ZERO).length() + d.max_element().min(0.0)
        };
        let crate_ = |q: Vec3| boxd(q, Vec3::ZERO, Vec3::new(0.4, 0.28, 0.3)).min(boxd(q, Vec3::Y * 0.291, Vec3::new(0.41, 0.011, 0.31)));
        assert_eq!(value(Vec3::new(0.1, 0.302, 0.05), Vec3::Y, &crate_), 0.0);
        assert!(value(Vec3::new(0.4099, 0.302, 0.05), Vec3::Y, &crate_) > 0.9);
        // Raised letters (an 8 mm stroke, 2 mm proud): the middle of the stroke
        // none, its rim yes.
        let m3 = Mask::Exposed { width: 0.003, amount: 0.5 };
        let letter = |q: Vec3| q.y.min(boxd(q, Vec3::Y * 0.001, Vec3::new(0.004, 0.001, 0.05)));
        let v3 = |p: Vec3| {
            let mut d = |o: Vec3, _: bool| letter(p + o);
            m3.value(&mut Spot { p, n: Vec3::Y, foot: 0.001, dist: &mut d })
        };
        assert_eq!(v3(Vec3::new(0.0, 0.002, 0.0)), 0.0);
        assert!(v3(Vec3::new(0.0039, 0.002, 0.0)) > 0.9);
    }

    #[test]
    fn streaks_run_from_their_source() {
        // A wall facing +Z with a bolt at (0, 1, 0): runs only below it.
        let node: crate::ir::Node = serde_json::from_str(r#"{"op":"transform","translate":[0,1,0],"child":{"op":"sphere","radius":0.012}}"#).unwrap();
        let bolt = Mask::Within { shape: std::sync::Arc::new(crate::sdf::compile_standalone(&node, Vec3::ONE).unwrap()), fade: 0.004 };
        let st = Mask::Streaks(Streaks::new(-Vec3::Y, 0.006, 0.25, 1.0, 0.5, 1).from(bolt));
        let mut d = |o: Vec3, _: bool| o.z;
        let mut at = |x: f32, y: f32| st.value(&mut Spot { p: Vec3::new(x, y, 0.0), n: Vec3::Z, foot: 0.001, dist: &mut d });
        let below = (0..40).map(|i| (-0.012 + i as f32 * 0.0006, 0.95)).map(|(x, y)| at(x, y)).fold(0.0, f32::max);
        assert!(below > 0.5, "a run under the bolt: {below}");
        assert!((0..40).all(|i| at(-0.012 + i as f32 * 0.0006, 1.05) == 0.0), "nothing above the bolt");
        assert!((0..40).all(|i| at(0.05 + i as f32 * 0.0006, 0.95) == 0.0), "nothing beside it");
        assert!((0..40).all(|i| at(-0.012 + i as f32 * 0.0006, 0.6) == 0.0), "runs end");
    }

    #[test]
    fn a_multiply_layer_darkens_what_is_under_it() {
        let red = Finish { color: Vec3::new(0.8, 0.1, 0.1), roughness: 0.5, metallic: 0.0 };
        let grime = Layer { name: "g".into(), color: Some(Vec3::splat(0.5)), metallic: None, roughness: None, pattern: None, opacity: 1.0, bump: 0.0, mask: None, multiply: true, alpha: None, scene: false, light: None };
        let p = Vec3::ZERO;
        let mut d = flat_top(p);
        let mut s = Spot { p, n: Vec3::Y, foot: 0.001, dist: &mut d };
        let (f, _) = apply(std::slice::from_ref(&grime), &mut s, red, Vec3::Y);
        assert!((f.color - Vec3::new(0.4, 0.05, 0.05)).length() < 1e-6, "{}", f.color);
        // Without a color of its own it changes nothing.
        let plain = Layer { color: None, ..grime };
        assert_eq!(apply(std::slice::from_ref(&plain), &mut s, red, Vec3::Y).0.color, red.color);
    }

    #[test]
    fn layers_stack_in_order_and_opacity_lets_some_through() {
        let red = Finish { color: Vec3::X, roughness: 0.5, metallic: 0.0 };
        let fill = |c: Vec3, opacity: f32| Layer { name: "l".into(), color: Some(c), metallic: Some(1.0), roughness: None, pattern: None, opacity, bump: 0.0, mask: None, multiply: false, alpha: None, scene: false, light: None };
        let p = Vec3::ZERO;
        let mut d = flat_top(p);
        let mut s = Spot { p, n: Vec3::Y, foot: 0.001, dist: &mut d };
        let (f, n) = apply(&[fill(Vec3::Y, 1.0), fill(Vec3::Z, 0.5)], &mut s, red, Vec3::Y);
        assert_eq!(f.color, Vec3::new(0.0, 0.5, 0.5));
        assert_eq!((f.metallic, f.roughness), (1.0, 0.5));
        assert_eq!(n, Vec3::Y);
    }

    #[test]
    fn a_raised_layer_tilts_the_surface_at_its_border() {
        // Paint on the half x < 0 of a flat floor, standing 1 mm high.
        let paint = Layer {
            name: "paint".into(),
            color: Some(Vec3::ONE),
            metallic: None,
            roughness: None,
            pattern: None,
            opacity: 1.0,
            bump: 0.001,
            mask: Some(Mask::Height { axis: Vec3::X, from: 0.002, to: -0.002 }),
            multiply: false,
            alpha: None,
            scene: false,
            light: None,
        };
        let base = Finish { color: Vec3::ZERO, roughness: 0.5, metallic: 0.0 };
        let at = |x: f32| {
            let p = Vec3::new(x, 0.0, 0.0);
            let mut d = flat_top(p);
            let mut s = Spot { p, n: Vec3::Y, foot: 0.0005, dist: &mut d };
            apply(std::slice::from_ref(&paint), &mut s, base, Vec3::Y).1
        };
        // On the border the surface leans away from the raised side (+x);
        // far from it, flat.
        let border = at(0.0);
        assert!(border.x > 0.1 && border.y > 0.5, "{border}");
        assert!(at(-0.01).dot(Vec3::Y) > 0.9999 && at(0.01).dot(Vec3::Y) > 0.9999);
    }
}
