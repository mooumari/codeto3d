//! A band: a thin shell lying on another shape's surface, only over a range of
//! angles around an axis (`band(shape, { axis, from, to, thickness })`). It
//! makes the parts that hug something round and turn about its middle:
//! eyelids over an eyeball, a visor over a helmet, the shell of a beetle,
//! a strap round a ball. On a ball whose middle is the band's center, the
//! band stays flush with the ball however it is turned about that center
//! (a bone with its head there), so a lid closes without bulging.
//!
//! The field: across the shell, `u` = the slab between `gap` and
//! `gap + thickness` off the shape (from the shape's own distance); along the
//! surface, `v` = how far the point is past the band's edge, measured as the
//! distance to the half-plane through the axis at the edge's angle. The two
//! join as a rectangle with rounded corners in (u, v), so the edge is rounded
//! with radius `round` (up to half the thickness: a full half-round edge).
//! An edge's angle may change along the axis (`from` and `to` as
//! [along, degrees] points): a lid whose edge dips in the middle.

use glam::Vec3;

use crate::interval::Interval;

/// An edge's angle (radians) along the axis: a single angle, or points
/// [along the axis (meters from the center), angle] joined straight, held
/// past the ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile(pub Vec<(f32, f32)>);

impl Profile {
    pub fn at(&self, s: f32) -> f32 {
        let p = &self.0;
        if p.len() == 1 || s <= p[0].0 {
            return p[0].1;
        }
        for w in p.windows(2) {
            if s <= w[1].0 {
                let t = (s - w[0].0) / (w[1].0 - w[0].0).max(1e-12);
                return w[0].1 + (w[1].1 - w[0].1) * t;
            }
        }
        p[p.len() - 1].1
    }

    /// The steepest change of angle per meter along the axis.
    pub fn slope(&self) -> f32 {
        self.0.windows(2).map(|w| ((w[1].1 - w[0].1) / (w[1].0 - w[0].0).max(1e-12)).abs()).fold(0.0, f32::max)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    pub center: Vec3,
    /// Unit vectors: the axis, the direction of angle 0 (square to the axis),
    /// and the direction of angle 90 degrees (axis x zero: angles turn the
    /// way a rotation about the axis turns, right hand).
    pub axis: Vec3,
    pub zero: Vec3,
    pub quarter: Vec3,
    pub from: Profile,
    pub to: Profile,
    pub thickness: f32,
    pub gap: f32,
    pub round: f32,
    /// Only between these positions along the axis (meters from the center).
    pub span: Option<(f32, f32)>,
    /// The along-surface distance is divided by this, so it changes no faster
    /// than 1 per meter where the band can be (a steep edge profile far out).
    pub lip: f32,
    /// How far from the axis the band reaches (for `lip`).
    pub reach: f32,
}

impl Band {
    /// The band around `axis` through `center`, angles measured from `zero`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(center: Vec3, axis: Vec3, zero: Vec3, from: Profile, to: Profile, thickness: f32, gap: f32, round: f32, span: Option<(f32, f32)>, reach: f32) -> Band {
        let axis = axis.normalize();
        let zero = (zero - axis * zero.dot(axis)).normalize();
        let quarter = axis.cross(zero);
        let slope = from.slope().max(to.slope());
        let lip = (1.0 + (reach * slope).powi(2)).sqrt();
        Band { center, axis, zero, quarter, from, to, thickness, gap, round: round.min(thickness * 0.5), span, lip, reach }
    }

    /// How far `p` is past the band's edges, along the surface (negative inside).
    fn across_edge(&self, p: Vec3) -> f32 {
        let q = p - self.center;
        let s = q.dot(self.axis);
        let (x, y) = (q.dot(self.zero), q.dot(self.quarter));
        let rho = (x * x + y * y).sqrt();
        let (a0, a1) = (self.from.at(s), self.to.at(s));
        let half = (a1 - a0) * 0.5;
        let mut v = if half >= std::f32::consts::PI - 1e-6 {
            -1e9
        } else {
            let mid = (a0 + a1) * 0.5;
            let mut d = y.atan2(x) - mid;
            // Into -pi..pi.
            d -= std::f32::consts::TAU * ((d + std::f32::consts::PI) / std::f32::consts::TAU).floor();
            let past = (d.abs() - half).clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
            rho * past.sin() / self.lip
        };
        if let Some((s0, s1)) = self.span {
            v = v.max(s0 - s).max(s - s1);
        }
        v
    }

    /// The band's distance at `p`, from the shape's own distance `d` there.
    pub fn dist(&self, p: Vec3, d: f32) -> f32 {
        let half_t = self.thickness * 0.5;
        let u = (d - self.gap - half_t).abs() - half_t;
        join(u, self.across_edge(p), self.round)
    }

    /// The range of the band's distance over a box of points, from the range
    /// of the shape's distance there.
    pub fn interval(&self, b: [Interval; 3], d: Interval) -> Interval {
        if b.iter().any(|i| !i.is_finite()) {
            return Interval::EVERYTHING;
        }
        let half_t = self.thickness * 0.5;
        let u = d.shift(-self.gap - half_t).abs().shift(-half_t);
        let c = Vec3::new(b[0].mid(), b[1].mid(), b[2].mid());
        let r = Vec3::new(b[0].radius(), b[1].radius(), b[2].radius()).length();
        // Farthest from the axis anywhere in the box: the edge profile's slope
        // counts more there.
        let far = (c - self.center).reject_from_normalized(self.axis).length() + r;
        let slope = self.from.slope().max(self.to.slope());
        let l = ((1.0 + (far * slope).powi(2)).sqrt() / self.lip).max(1.0);
        let v = self.across_edge(c);
        let v = Interval::new(v - r * l, v + r * l);
        // `join` grows with each of its two values.
        Interval::new(join(u.lo, v.lo, self.round), join(u.hi, v.hi, self.round))
    }
}

/// A rectangle's corner rounded by `r`, in the two distances `u` and `v`
/// (each negative inside): the intersection of the two, with its edge rounded.
fn join(u: f32, v: f32, r: f32) -> f32 {
    let (a, b) = (u + r, v + r);
    (a.max(0.0).powi(2) + b.max(0.0).powi(2)).sqrt() + a.max(b).min(0.0) - r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lid() -> Band {
        // A band on a ball of radius 0.05 around +X, from straight up (-90:
        // angles turn from +Z toward -Y) to 20 degrees above forward.
        Band::new(Vec3::ZERO, Vec3::X, Vec3::Z, Profile(vec![(0.0, -90f32.to_radians())]), Profile(vec![(0.0, -20f32.to_radians())]), 0.004, 0.001, 0.0015, None, 0.06)
    }

    fn ball(p: Vec3) -> f32 {
        p.length() - 0.05
    }

    #[test]
    fn it_lies_on_the_ball_inside_its_angles_only() {
        let b = lid();
        // 45 degrees up from forward, in the middle of the shell (gap 1 mm, 4 mm thick).
        let dir = Vec3::new(0.0, 0.5f32.sqrt(), 0.5f32.sqrt());
        let mid = dir * (0.05 + 0.001 + 0.002);
        assert!(b.dist(mid, ball(mid)) < -0.0015);
        // The same height on the ball's surface (in the gap) and outside the shell.
        assert!(b.dist(dir * 0.0505, ball(dir * 0.0505)) > 0.0);
        assert!(b.dist(dir * 0.06, ball(dir * 0.06)) > 0.0);
        // Below its lower edge (10 degrees below forward).
        let low = Vec3::new(0.0, -0.17, 0.98).normalize() * 0.053;
        assert!(b.dist(low, ball(low)) > 0.005);
    }

    #[test]
    fn the_edge_is_rounded_and_turning_keeps_it_on_the_ball() {
        let b = lid();
        // At the edge's angle, across the shell: the corners are cut by the rounding.
        let at = |deg: f32, r: f32| {
            let a = deg.to_radians();
            let p = (Vec3::Z * a.cos() - Vec3::Y * a.sin()) * r;
            b.dist(p, ball(p))
        };
        assert!(at(-20.5, 0.053) < 0.0, "just inside the edge, mid shell");
        assert!(at(-20.5, 0.0511) > 0.0, "the inner corner is rounded off");
        // A turned band (as a bone turns it about the center) is the same band
        // at other angles: every point of it still sits 1 to 5 mm off the ball.
        for deg in [-80.0f32, -60.0, -40.0, -25.0] {
            for r in [0.0512, 0.053, 0.0548] {
                assert!(at(deg, r) <= 0.0, "{deg} {r}");
            }
            assert!(at(deg, 0.0505) > 0.0 && at(deg, 0.0556) > 0.0);
        }
    }

    #[test]
    fn intervals_hold_every_value() {
        let mut b = lid();
        b = Band::new(b.center, b.axis, b.zero, Profile(vec![(-0.05, -1.4), (0.0, -1.7), (0.05, -1.4)]), Profile(vec![(-0.05, -0.2), (0.0, 0.1), (0.05, -0.2)]), 0.004, 0.0, 0.001, Some((-0.04, 0.04)), 0.06);
        let mut seed = 7u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        for _ in 0..300 {
            let c = Vec3::new(rnd() - 0.5, rnd() - 0.5, rnd() - 0.5) * 0.14;
            let h = Vec3::new(rnd(), rnd(), rnd()) * 0.02;
            let bx = [Interval::new(c.x - h.x, c.x + h.x), Interval::new(c.y - h.y, c.y + h.y), Interval::new(c.z - h.z, c.z + h.z)];
            let dmid = ball(c);
            let hr = h.length();
            let range = b.interval(bx, Interval::new(dmid - hr, dmid + hr));
            for _ in 0..20 {
                let p = c + Vec3::new(rnd() * 2.0 - 1.0, rnd() * 2.0 - 1.0, rnd() * 2.0 - 1.0) * h;
                let v = b.dist(p, ball(p));
                assert!(v >= range.lo - 1e-5 && v <= range.hi + 1e-5, "{v} not in {range:?}");
            }
        }
    }
}
