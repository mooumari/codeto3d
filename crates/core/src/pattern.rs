//! Surface patterns: wood grain, brushed metal, woven fabric, stone, rust and
//! fine grain, worked out at every point of a surface from its position.
//!
//! A pattern mixes the material's color toward a second color (and its
//! roughness toward a second roughness), and adds small bumps that tilt the
//! surface's normal. Previews of the exact shape show it, and baked textures
//! carry it into the .glb (the mesh itself does not change).

use glam::{Mat3, Vec3};

use crate::noise::noise3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Wood,
    Brushed,
    Spun,
    Fabric,
    Stone,
    Rust,
    Grain,
    Hair,
    Scales,
    Bricks,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Kind> {
        Some(match s {
            "wood" => Kind::Wood,
            "brushed" => Kind::Brushed,
            "spun" => Kind::Spun,
            "fabric" => Kind::Fabric,
            "stone" => Kind::Stone,
            "rust" => Kind::Rust,
            "grain" => Kind::Grain,
            "hair" => Kind::Hair,
            "scales" => Kind::Scales,
            "bricks" => Kind::Bricks,
            _ => return None,
        })
    }

    pub const NAMES: &'static str = "wood, brushed, spun, fabric, stone, rust, grain, hair, scales, bricks";

    /// Feature size in meters when none is given: ring spacing, line spacing,
    /// thread spacing, speckle or blotch size.
    pub fn default_scale(self) -> f32 {
        match self {
            Kind::Wood => 0.008,
            Kind::Brushed => 0.002,
            Kind::Spun => 0.002,
            Kind::Fabric => 0.003,
            Kind::Stone => 0.02,
            Kind::Rust => 0.03,
            Kind::Grain => 0.01,
            Kind::Hair => 0.004,
            Kind::Scales => 0.015,
            Kind::Bricks => 0.065,
        }
    }

    /// The pattern's finest detail, as a part of `scale`.
    /// (Wood: the sharp edge where a ring's late wood ends, 0.08 of a ring,
    /// and the fine streaks along the grain.)
    fn finest(self) -> f32 {
        match self {
            Kind::Wood => 0.08,
            Kind::Brushed | Kind::Spun => 0.33,
            Kind::Fabric => 1.0,
            Kind::Stone => 0.2,
            Kind::Rust => 0.15,
            Kind::Grain => 0.25,
            Kind::Hair => 0.2,
            Kind::Scales => 0.25,
            Kind::Bricks => 0.15,
        }
    }

    /// How much the bumps tilt the surface (slope per unit of pattern height).
    fn bump_slope(self) -> f32 {
        match self {
            Kind::Wood => 0.06,
            Kind::Brushed => 0.04,
            Kind::Spun => 0.04,
            Kind::Fabric => 0.45,
            Kind::Stone => 0.15,
            Kind::Rust => 0.15,
            Kind::Grain => 0.10,
            Kind::Hair => 0.35,
            Kind::Scales => 0.3,
            Kind::Bricks => 0.12,
        }
    }
}

/// Bricks or cut stone blocks laid in rows (courses), with mortar between.
/// Lengths are in rows (the pattern's `scale` is one row's height).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bricks {
    /// A block's width, in rows.
    pub width: f32,
    /// The mortar's width, in rows.
    pub mortar: f32,
    /// How far each other row is shifted, as a share of a block (0.5: half a block).
    pub offset: f32,
    /// How uneven the joints are: 0 even, 1 very uneven (ashlar, rubble walls).
    pub jitter: f32,
    /// How much each block's color differs from the next: 0 none, 1 a lot.
    pub vary: f32,
}

/// A whole number for (a, b): the same every time.
fn hash01(a: i32, b: i32, seed: u32) -> f32 {
    (crate::noise::hash(a, b, 17, seed) & 0xffff) as f32 / 65535.0
}

/// How much of a pixel `s` wide, at distance `d` from the middle line of a
/// strip `m` wide, the strip covers.
fn strip(d: f32, m: f32, s: f32) -> f32 {
    ((((d + s * 0.5).min(m * 0.5)) - (d - s * 0.5).max(-m * 0.5)) / s).clamp(0.0, 1.0)
}

impl Bricks {
    /// At (u, v) in rows on a flat wall (v up the wall, u along it), seen
    /// through pixels `r` rows wide: how much is mortar (0..1), the height (0
    /// on a block's face, -1 down in the mortar) and the block's shade
    /// (-1..1, 0 in the mortar), and a second shade of the block (for its
    /// hue). `period`: blocks around a round wall (their
    /// unevenness repeats with it, so the seam does not show).
    fn at(&self, u: f32, v: f32, w: f32, period: Option<i32>, r: f32, seed: u32) -> [f32; 4] {
        let j = v.floor() as i32;
        let fv = v - j as f32;
        let wrap = |k: i32| period.map_or(k, |n| k.rem_euclid(n));
        let o = if j.rem_euclid(2) == 1 { self.offset * w } else { 0.0 } + self.jitter * w * 0.5 * (hash01(j, 7, seed) - 0.5);
        let x = u - o;
        let joint = |k: i32| k as f32 * w + self.jitter * w * 0.36 * (hash01(j, wrap(k), seed ^ 0x3b) - 0.5);
        let mut k = (x / w).floor() as i32;
        if x < joint(k) {
            k -= 1;
        } else if x >= joint(k + 1) {
            k += 1;
        }
        let (left, right) = (joint(k), joint(k + 1));
        let du = (x - left).min(right - x).max(0.0);
        let dv = fv.min(1.0 - fv);
        let m = self.mortar;
        // Edges a little soft even up close (a hard step aliases), blurred by the pixel.
        let s = r.max(m * 0.2).max(1e-4);
        let (tu, tv) = (strip(du, m * 2.0, s * 2.0), strip(dv, m * 2.0, s * 2.0));
        let t = 1.0 - (1.0 - tu) * (1.0 - tv);
        // A rounded edge on each block, and a little roughness on its face.
        let e = du.min(dv) - m * 0.5;
        let bevel = smoothstep(-0.02, 0.14, e);
        let face = 0.12 * noise3(Vec3::new(u * 3.0, v * 3.0, 0.0), seed ^ 0x51) * keep(r, 3.0);
        let h = bevel - 1.0 + face * bevel;
        let shade = hash01(j, wrap(k), seed ^ 0x9e) * 2.0 - 1.0;
        let hue = hash01(j, wrap(k), seed ^ 0x4c7) * 2.0 - 1.0;
        // Blocks smaller than a pixel: only the average is left.
        let far = smoothstep(0.35, 1.0, r / w.min(1.0));
        let mean = 1.0 - (1.0 - m / w) * (1.0 - m);
        let on = (1.0 - t) * (1.0 - far);
        [t * (1.0 - far) + mean * far, h * (1.0 - far), shade * on, hue * on]
    }
}

/// A material's pattern, ready to use.
#[derive(Clone, Debug)]
pub struct Pattern {
    pub kind: Kind,
    /// The second color (linear RGB); None: a darker shade of the surface color.
    pub color2: Option<Vec3>,
    /// Roughness where the second color shows; None: the material's.
    pub roughness2: Option<f32>,
    /// Feature size in meters.
    pub scale: f32,
    /// Grain or brushing direction (unit length).
    pub axis: Vec3,
    /// Bump strength: 0 flat, 1 normal, more for deeper.
    pub bump: f32,
    pub seed: u32,
    /// How much of the second color shows: 0 none, 0.5 as designed, 1 nearly all.
    amount: f32,
    /// One pattern through the whole scene instead of one per part.
    pub world: bool,
    /// The average color mix over a large patch (what is left far away).
    mean: f32,
    /// For `Kind::Bricks`: the blocks' layout.
    pub bricks: Option<Bricks>,
}

/// How a pattern changes one surface point.
pub struct Look {
    pub color: Vec3,
    pub roughness: f32,
    pub normal: Vec3,
}

pub(crate) fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(crate) fn fbm(q: Vec3, octaves: u32, seed: u32) -> f32 {
    fbm_seen(q, octaves, seed, 0.0)
}

/// How much of a detail `k` times finer than the pattern's unit is left when a
/// pixel is `r` units wide: all of it while it spans 4 pixels or more, none once
/// it spans 2 or fewer (it would only alias into speckle and moire there; what
/// is left is its average, which for noise is 0).
fn keep(r: f32, k: f32) -> f32 {
    1.0 - smoothstep(0.25, 0.5, r * k)
}

/// `fbm` seen through pixels `r` units wide: octaves finer than the pixel can
/// show fade to their average, so the result keeps the same mean.
fn fbm_seen(q: Vec3, octaves: u32, seed: u32, r: f32) -> f32 {
    let (mut sum, mut amp, mut norm, mut f) = (0.0, 1.0, 0.0, 1.0);
    for i in 0..octaves {
        let k = keep(r, f);
        if k > 0.0 {
            sum += noise3(q * f, seed.wrapping_add(i)) * amp * k;
        }
        norm += amp;
        amp *= 0.5;
        f *= 2.03;
    }
    sum / norm
}

/// One layer of scales on a flat plane, at (u, v) in scale units: how dark (0
/// on a scale's middle, 1 in the gap along its edge) and how high (1 at a
/// scale's top, falling toward its free edge). A scale is one unit across,
/// rows are half a unit apart, every other one shifted half a scale, and each
/// row lies over the top half of the row below, so only the rounded lower
/// edges show.
fn scale2(u: f32, v: f32, seed: u32, r: f32) -> (f32, f32) {
    const R: f32 = 0.75;
    const ROW: f32 = 0.5;
    let top = (v / ROW).ceil() as i32;
    // Highest row first: the first scale that holds the point is the one seen.
    for j in (top - 2..=top + 2).rev() {
        let o = if j.rem_euclid(2) == 1 { 0.5 } else { 0.0 };
        let cu = (u - o).round() + o;
        let (du, dv) = (u - cu, v - j as f32 * ROW);
        let d = (du * du + dv * dv).sqrt();
        if d < R && dv <= 0.0 {
            let e = d / R;
            // The dark rim along the free edge, blurred to its average when a
            // pixel is wider than it.
            let k = keep(r, 6.0);
            let rim = smoothstep(0.75, 1.0, e) * k + 0.1 * (1.0 - k);
            let tint = 0.5 + 0.5 * noise3(Vec3::new(cu * 1.7, j as f32 * 1.3, 0.5), seed ^ 0x5c);
            return ((0.3 * tint + 0.7 * rim).clamp(0.0, 1.0), 1.0 - e * e);
        }
    }
    (1.0, 0.0)
}

impl Pattern {
    pub fn new(kind: Kind, color2: Option<Vec3>, roughness2: Option<f32>, scale: f32, axis: Vec3, bump: f32, seed: u32) -> Pattern {
        let mut p = Pattern { kind, color2, roughness2, scale, axis, bump, seed, amount: 0.5, world: false, mean: 0.0, bricks: None };
        p.measure();
        p
    }

    pub fn set_amount(&mut self, amount: f32) {
        self.amount = amount.clamp(0.0, 1.0);
        self.measure();
    }

    /// Makes it a bricks pattern laid out so.
    pub fn set_bricks(&mut self, b: Bricks) {
        self.bricks = Some(b);
        self.measure();
    }

    /// Bricks at pattern point `q` on a surface facing `n`: (mortar, height,
    /// shade), see `Bricks::at`. Rows run across the axis. On a wall the
    /// blocks run along the surface's own way round the axis, so a round
    /// tower (centered on the axis) gets whole blocks all the way round and a
    /// flat wall straight rows; a face looking along the axis (a wall's top,
    /// a floor) gets blocks laid flat.
    fn wall(&self, q: Vec3, n: Vec3, r: f32) -> [f32; 4] {
        let b = self.bricks.unwrap_or(Bricks { width: 3.0, mortar: 0.15, offset: 0.5, jitter: 0.0, vary: 0.3 });
        let a = self.axis;
        let e1 = a.any_orthonormal_vector();
        let e2 = a.cross(e1);
        let up = n.dot(a);
        let top = smoothstep(0.6, 0.8, up.abs());
        let mut out = [0.0; 4];
        if top < 1.0 {
            let nh = (n - a * up).normalize_or(e1);
            let phi = nh.dot(e2).atan2(nh.dot(e1));
            // How far the surface here is from the axis, and how far along it
            // from the line straight out.
            let dd = q.dot(nh);
            let lat = q.dot(a.cross(nh));
            let (w, period) = if dd > b.width {
                let count = (std::f32::consts::TAU * dd / b.width).round().max(3.0);
                (std::f32::consts::TAU * dd / count, Some(count as i32))
            } else {
                (b.width, None)
            };
            let s = b.at(dd * phi + lat, q.dot(a), w, period, r, self.seed);
            out = s.map(|x| x * (1.0 - top));
        }
        if top > 0.0 {
            let s = b.at(q.dot(e1), q.dot(e2), b.width, None, r, self.seed);
            for i in 0..4 {
                out[i] += s[i] * top;
            }
        }
        out
    }

    fn measure(&mut self) {
        let p = self;
        if p.kind == Kind::Bricks {
            let b = p.bricks.unwrap_or(Bricks { width: 3.0, mortar: 0.15, offset: 0.5, jitter: 0.0, vary: 0.3 });
            p.mean = 1.0 - (1.0 - b.mortar / b.width) * (1.0 - b.mortar);
            return;
        }
        let mut sum = 0.0;
        for i in 0..256 {
            let f = i as f32;
            let q = Vec3::new((f * 0.618_034).fract() * 37.0, (f * 0.414_214).fract() * 41.0, (f * 0.732_051).fract() * 43.0);
            sum += p.mix(q, Vec3::Z, 0.0);
        }
        p.mean = sum / 256.0;
    }

    /// How far toward the second color at `q`, with `amount` applied: a bias
    /// curve that keeps 0 and 1, so more (or less) of the surface turns.
    fn mix(&self, q: Vec3, n: Vec3, r: f32) -> f32 {
        self.bias(self.mark(q, n, r).0)
    }

    /// `amount` applied to a mark's mix (see `mix`).
    fn bias(&self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let a = self.amount;
        if a <= 0.0 {
            return 0.0;
        }
        if a >= 1.0 {
            return 1.0;
        }
        // Rust applies `amount` itself (in `mark`).
        if (a - 0.5).abs() < 1e-6 || self.kind == Kind::Rust {
            return t;
        }
        t / ((1.0 / a - 2.0) * (1.0 - t) + 1.0)
    }

    /// At pattern point `q` (meters / scale): how far toward the second color
    /// (0..1), and the height of the bumps (about -1..1), seen through pixels
    /// `r` units wide: details too fine for the pixel fade to their average.
    fn mark(&self, q: Vec3, n: Vec3, r: f32) -> (f32, f32) {
        let s = self.seed;
        let a = self.axis;
        let keep = |k: f32| keep(r, k);
        match self.kind {
            Kind::Bricks => {
                let [t, h, ..] = self.wall(q, n, r);
                (t, h)
            }
            Kind::Wood => {
                // Rings around the axis, wobbling, with fine streaks along it.
                let along = q.dot(a);
                let perp = q - a * along;
                let wob = perp * 0.35 + a * (along * 0.04);
                let ring = perp.length() + 0.9 * fbm_seen(wob, 3, s, r * 0.35);
                let f = ring.fract();
                // The late wood's sharp edges blur into its average (0.26 of a ring).
                let k = keep(1.5);
                let late = (smoothstep(0.55, 0.85, f) * (1.0 - smoothstep(0.92, 1.0, f))) * k + 0.26 * (1.0 - k);
                let streak = 0.5 + 0.5 * noise3(perp * 6.0 + a * (along * 0.15), s ^ 0x55) * keep(6.0);
                (0.1 + 0.6 * late + 0.3 * streak * streak, -late - 0.3 * streak)
            }
            Kind::Brushed => {
                // Fine lines along the axis.
                let along = q.dot(a);
                let perp = q - a * along;
                let n = noise3(perp * 1.0 + a * (along * 0.01), s) + 0.5 * noise3(perp * 3.1 + a * (along * 0.03), s ^ 0x77) * keep(3.1);
                (0.5 + 0.45 * n, n)
            }
            Kind::Spun => {
                // Fine circles around the axis, as on turned or spun metal:
                // the same all the way around, changing with the distance
                // from the axis and along it.
                let along = q.dot(a);
                let r = (q - a * along).length();
                let c = Vec3::new(r + along, (r - along) * 0.02, 0.0);
                let n = noise3(c, s) + 0.5 * noise3(c * 3.1, s ^ 0x77) * keep(3.1);
                (0.5 + 0.45 * n, n)
            }
            Kind::Fabric => {
                // Threads on a grid, a little fuzz. Only threads running along
                // the surface show: the grid's third direction would cut
                // rings into a curved surface.
                let w = |v: f32| (v * std::f32::consts::PI).sin().powi(2);
                let k = Vec3::ONE - n * n;
                let k = k * k * k;
                let h = 2.0 * (k.x * w(q.x) + k.y * w(q.y) + k.z * w(q.z)) / k.element_sum().max(1e-6) - 1.0 + 0.25 * noise3(q * 4.0, s) * keep(4.0);
                (0.5 - 0.5 * h, h)
            }
            Kind::Stone => {
                let n = fbm_seen(q, 4, s, r);
                let speck = noise3(q * 5.0, s ^ 0x99) * keep(5.0);
                ((0.5 + 0.9 * n).clamp(0.0, 1.0) * 0.6 + smoothstep(0.3, 0.45, speck) * 0.4, n + 0.3 * speck)
            }
            Kind::Rust => {
                let n = fbm_seen(q, 4, s, r) + 0.15 * noise3(q * 5.0, s ^ 0x33) * keep(5.0);
                // Rust is there or not: `amount` moves where it starts, so
                // less rust means fewer, smaller patches (not fainter ones).
                let c = 0.05 + (0.5 - self.amount) * 0.9;
                let t = smoothstep(c - 0.1, c + 0.1, n);
                (t, t * 0.8 + 0.3 * t * noise3(q * 9.0, s ^ 0x11) * keep(9.0))
            }
            Kind::Grain => {
                let n = fbm_seen(q, 3, s, r);
                (0.5 + 0.6 * n, n)
            }
            Kind::Scales => {
                // Overlapping scales in rows, each row covering the top of the
                // one below, like a fish's or a lizard's (or roof shingles).
                // Rows run across the axis and hang toward -axis. Laid on the
                // three planes and blended by how much the surface faces each.
                let rot = glam::Quat::from_rotation_arc(a, Vec3::Y);
                let (p, m) = (rot * q, rot * n);
                let w = m.abs().powf(4.0);
                let w = w / w.element_sum().max(1e-6);
                let mut t = 0.0;
                let mut h = 0.0;
                for (wi, u, v) in [(w.x, p.z, p.y), (w.y, p.x, p.z), (w.z, p.x, p.y)] {
                    if wi > 1e-3 {
                        let (ti, hi) = scale2(u, v, s, r);
                        t += wi * ti;
                        h += wi * hi;
                    }
                }
                (t, h)
            }
            Kind::Hair => {
                // Strands running from the crown (the axis, out from the
                // part's middle) down over the surface, like lines of
                // longitude on a globe, gathered in clumps (one unit across)
                // with dark gaps between them, a little wavy, with finer
                // strands inside each clump. They meet in a whorl at the crown.
                let rho = q.length();
                let up = q.dot(a);
                let perp = q - a * up;
                let dir = perp.normalize_or(a.any_orthonormal_vector());
                // Down from the crown, along the surface.
                let lat = (up / rho.max(1e-6)).clamp(-1.0, 1.0).acos() * rho;
                let across = a.cross(dir);
                let wave = across * (0.35 * noise3(dir * (rho * 0.1) + a * (lat * 0.12), s ^ 0x21));
                let c = dir * rho + wave;
                // Where the strands run into the surface instead of along it
                // (a forelock facing forward), they would show end-on as
                // blobs: the clumps fade out there.
                let qn = q / rho.max(1e-6);
                let t = (qn * qn.dot(a) - a).normalize_or_zero();
                let w = 1.0 - smoothstep(0.35, 0.7, t.dot(n).abs());
                let clump = noise3(c + a * (lat * 0.02), s) * w;
                let gap = smoothstep(-0.05, -0.45, clump) * keep(1.0);
                let fine = noise3(c * 4.0 + a * (lat * 0.05), s ^ 0x77) * keep(4.0) * (0.3 + 0.7 * w);
                ((0.35 + 0.65 * gap - 0.2 * fine).clamp(0.0, 1.0), 0.7 * clump + 0.3 * fine)
            }
        }
    }

    /// The pattern's effect at point `p` (meters, the shape's own space) on a
    /// surface with color `color` (linear), roughness `roughness` and unit
    /// normal `n`, seen through a pixel `footprint` meters wide.
    ///
    /// Features smaller than a pixel are averaged, not picked at random: fine
    /// threads or rings seen from afar would otherwise make stripes that are
    /// not there (moire) and speckle.
    pub fn look(&self, p: Vec3, n: Vec3, color: Vec3, roughness: f32, footprint: f32) -> Look {
        if self.kind == Kind::Bricks {
            return self.look_bricks(p, n, color, roughness, footprint);
        }
        let q = p / self.scale;
        // Pixel width in features.
        let r = (footprint / self.scale).max(0.0);
        // Pixel width in the pattern's finest detail.
        let rf = r / self.kind.finest();
        // Bumps smaller than a pixel fade out (they would only flicker).
        let fade = 1.0 - smoothstep(0.25, 0.5, r);
        let bumps = self.bump > 0.0 && fade > 0.0;
        // The color mix and the slope of the bump height along the surface.
        let (t, g) = if rf < 0.3 {
            // Every detail spans a few pixels: one spot is enough.
            let t = self.mix(q, n, r);
            let g = if bumps {
                let e = 0.02;
                let h = |d: Vec3| self.mark(q + d, n, r).1;
                Vec3::new(h(Vec3::X * e) - h(Vec3::X * -e), h(Vec3::Y * e) - h(Vec3::Y * -e), h(Vec3::Z * e) - h(Vec3::Z * -e)) / (2.0 * e)
            } else {
                Vec3::ZERO
            };
            (t, g)
        } else {
            // The finest details are about as wide as a pixel: average a
            // square two pixels wide around the spot (wider than the pixel,
            // so the blend between neighboring pixels stays smooth too),
            // colors and bump slopes alike. One spot per pixel would catch a
            // thin line in one pixel and miss it in the next: a dotted chain
            // instead of a line.
            let (u, v) = n.any_orthonormal_pair();
            let k = 4;
            let w = r * 2.0;
            let (mut sum, mut hu, mut hv) = (0.0, 0.0, 0.0);
            for i in 0..=k {
                for j in 0..=k {
                    let (a, b) = (i as f32 / k as f32 - 0.5, j as f32 / k as f32 - 0.5);
                    let (tm, h) = self.mark(q + (u * a + v * b) * w, n, r);
                    sum += self.bias(tm);
                    // The slope of the averaged height: its far edge minus its near edge.
                    if i == k {
                        hu += h;
                    } else if i == 0 {
                        hu -= h;
                    }
                    if j == k {
                        hv += h;
                    } else if j == 0 {
                        hv -= h;
                    }
                }
            }
            let side = (k + 1) as f32;
            let g = (u * hu + v * hv) / (side * w);
            // Features (one unit across) spanning 2 pixels or fewer: only the
            // overall shade is left (more would alias into moire).
            let far = smoothstep(0.25, 0.5, r);
            ((sum / (side * side)) * (1.0 - far) + self.mean * far, g)
        };
        let c2 = self.color2.unwrap_or(color * match self.kind {
            Kind::Wood => 0.45,
            Kind::Brushed => 0.8,
            Kind::Spun => 0.8,
            Kind::Fabric => 0.6,
            Kind::Stone => 0.5,
            Kind::Rust => 0.35,
            Kind::Grain => 0.75,
            Kind::Hair => 0.5,
            Kind::Scales => 0.45,
            Kind::Bricks => 1.4,
        });
        let r2 = self.roughness2.unwrap_or(match self.kind {
            Kind::Rust => 0.95,
            _ => roughness,
        });
        // Bumps: tilt the normal against the slope of the height along the surface.
        let mut normal = n;
        if bumps {
            // Tilt at most about 30° (more reads as noise, not as bumps).
            let tilt = (g - n * n.dot(g)) * (self.kind.bump_slope() * self.bump);
            let tilt = tilt * (0.6 / tilt.length().max(0.6)) * fade;
            normal = (n - tilt).normalize_or_zero();
            if normal == Vec3::ZERO {
                normal = n;
            }
        }
        Look { color: color.lerp(c2, t), roughness: roughness + (r2 - roughness) * t, normal }
    }
}

impl Pattern {
    /// `look` for bricks: each block its own shade, mortar between them sunk
    /// in (the bumps), all of it worked out exactly for the pixel's width (no
    /// averaging of spots needed).
    fn look_bricks(&self, p: Vec3, n: Vec3, color: Vec3, roughness: f32, footprint: f32) -> Look {
        let q = p / self.scale;
        let r = (footprint / self.scale).max(0.0);
        let b = self.bricks.unwrap_or(Bricks { width: 3.0, mortar: 0.15, offset: 0.5, jitter: 0.0, vary: 0.3 });
        let vary = b.vary;
        let [t, _, shade, hue] = self.wall(q, n, r);
        // Each block a little lighter or darker, a little warmer or cooler, with
        // fine grit on its face.
        let grit = 0.08 * noise3(q * 9.0, self.seed ^ 0x2d) * keep(r, 9.0);
        let block = color * (1.0 + vary * 0.6 * shade + grit) * Vec3::new(1.0 + 0.1 * vary * hue, 1.0, 1.0 - 0.1 * vary * hue);
        let mortar = self.color2.unwrap_or(Vec3::new(0.42, 0.40, 0.36));
        let r2 = self.roughness2.unwrap_or((roughness + 0.15).min(1.0));
        // The mortar's edges narrower than a pixel or so: no bumps left to see.
        let fade = 1.0 - smoothstep(0.6, 1.5, r / b.mortar);
        let mut normal = n;
        if self.bump > 0.0 && fade > 0.0 {
            let e = 0.02;
            let h = |d: Vec3| self.wall(q + d, n, r)[1];
            let g = Vec3::new(h(Vec3::X * e) - h(Vec3::X * -e), h(Vec3::Y * e) - h(Vec3::Y * -e), h(Vec3::Z * e) - h(Vec3::Z * -e)) / (2.0 * e);
            let tilt = (g - n * n.dot(g)) * (self.kind.bump_slope() * self.bump);
            let tilt = tilt * (0.6 / tilt.length().max(0.6)) * fade;
            normal = (n - tilt).normalize_or(n);
        }
        Look { color: block.max(Vec3::ZERO).lerp(mortar, t), roughness: roughness + (r2 - roughness) * t, normal }
    }
}

/// How directions at a surface point turn into the frame of the part under it
/// (whose point there is `l0`): `at(o)` gives the part's point at the surface
/// point moved by `o`. Across a seam between parts, or where the part is
/// squashed out of shape, gives no turn at all.
pub fn part_frame(l0: Vec3, at: &mut dyn FnMut(Vec3) -> Vec3, e: f32) -> Mat3 {
    let cols = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| (at(a * e) - l0) / e);
    let j = Mat3::from_cols(cols[0], cols[1], cols[2]);
    if cols.iter().all(|c| (0.2..5.0).contains(&c.length())) && j.determinant().abs() > 0.05 {
        j
    } else {
        Mat3::IDENTITY
    }
}

impl Pattern {
    /// `look` at a surface point whose part sits in frame `j` (from
    /// `part_frame`; directions in, normal out in the caller's space).
    pub fn look_in_part(&self, l: Vec3, j: Mat3, n: Vec3, color: Vec3, roughness: f32, footprint: f32) -> Look {
        // A normal is not carried like a direction: it goes into the part by
        // the inverse transpose and comes back by the transpose, so a squashed
        // part (not only a turned one) keeps its faces' directions, and a
        // pattern without bumps gives back exactly the normal it was given.
        let inv_t = j.inverse().transpose();
        let nl = (inv_t * n).normalize_or(n);
        let mut lk = self.look(l, nl, color, roughness, footprint);
        lk.normal = if lk.normal == nl { n } else { (j.transpose() * lk.normal).normalize_or(n) };
        lk
    }
}

/// Worn edges: where the surface turns sharply outward (an edge, a corner,
/// a rim), the paint is rubbed off in chips.
#[derive(Clone, Debug)]
pub struct Wear {
    /// Linear RGB where worn; None: a lighter shade of the surface.
    pub color: Option<Vec3>,
    pub metallic: Option<f32>,
    pub roughness: Option<f32>,
    /// How far from an edge the wear reaches (meters).
    pub width: f32,
    pub amount: f32,
    /// 1: sharp-edged chips; 0: a soft rubbed fade.
    pub chips: f32,
    /// Chip size (meters).
    pub chip_size: f32,
    pub seed: u32,
}

/// Dirt gathered in creases, seams and inside corners.
#[derive(Clone, Debug)]
pub struct Dirt {
    /// Linear RGB.
    pub color: Vec3,
    pub roughness: f32,
    /// How far from a crease the dirt reaches (meters).
    pub width: f32,
    pub amount: f32,
    pub seed: u32,
}

/// A surface's color, roughness and metalness.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finish {
    pub color: Vec3,
    pub roughness: f32,
    pub metallic: f32,
}

/// How sharply the surface bends at the point, outward positive: the
/// Laplacian of the distance (1/R on a cylinder of radius R), measured over
/// `h` meters, times `h`. About 1 on an edge rounded by `h` or less, near 0 on
/// broad curves. `n`: the outward direction.
///
/// Going inward, a spot less deep than under a flat face counts only when it
/// is still inside, and the surface it is near is real (not where two
/// overlapping parts meet inside) and doesn't face back (the back of a thin
/// wall). A gap, a wall's back or another part behind a wall doesn't make
/// the wall's face an edge.
fn bend(dist: &mut dyn FnMut(Vec3) -> f32, h: f32, n: Vec3) -> f32 {
    let d0 = dist(Vec3::ZERO);
    let mut sum = -6.0 * d0;
    for a in [Vec3::X, Vec3::Y, Vec3::Z] {
        for o in [a * h, a * -h] {
            let mut d = dist(o);
            let flat = d0 + o.dot(n);
            if o.dot(n) < 0.0 && d > flat {
                let fake = if d >= 0.0 {
                    1.0
                } else {
                    let g = outward(&mut |e| dist(o + e), h * 0.05);
                    let off = dist(o - g * d).abs() / -d;
                    smoothstep(-0.2, -0.5, g.dot(n)).max(smoothstep(0.05, 0.15, off))
                };
                d += (flat - d) * fake;
            }
            sum += d;
        }
    }
    sum / h
}

/// The surface's outward direction, from distances `e` meters around the point.
fn outward(dist: &mut dyn FnMut(Vec3) -> f32, e: f32) -> Vec3 {
    let k = [Vec3::new(1.0, -1.0, -1.0), Vec3::new(-1.0, -1.0, 1.0), Vec3::new(-1.0, 1.0, -1.0), Vec3::ONE];
    k.iter().fold(Vec3::ZERO, |acc, &v| acc + v * dist(v * e)).normalize_or_zero()
}

/// How shut in the point is, 0 to 1: looking straight out from the surface,
/// how soon (within `h` meters) something is in the way. 0 on an open face,
/// near 1 deep in a crease or a narrow gap; a shallow groove counts only as
/// much as it is deep. The way dust and grime gather.
/// (`dist(o, others)` as in `weather`: the way out is the object's own.)
fn hidden(dist: &mut dyn FnMut(Vec3, bool) -> f32, h: f32) -> f32 {
    let n = outward(&mut |o| dist(o, false), h * 0.02);
    if n == Vec3::ZERO {
        return 0.0;
    }
    let d0 = dist(Vec3::ZERO, false);
    const STEPS: usize = 5;
    let mut sum = 0.0;
    for i in 1..=STEPS {
        let t = h * i as f32 / STEPS as f32;
        sum += ((t - (dist(n * t, true) - d0)) / t).clamp(0.0, 1.0);
    }
    sum / STEPS as f32
}

/// How much body lies behind the surface point, 0 to 1: 1 on a face or edge
/// of a thick part, or the rim of a sheet; 0 on a part thinner than about 5
/// `h` all round (a rod, a handle). A thin round part bends as sharply as an
/// edge all the way round; without this it would wear all over.
fn body(dist: &mut dyn FnMut(Vec3) -> f32, h: f32) -> f32 {
    let n = outward(dist, h * 0.05);
    if n == Vec3::ZERO {
        return 1.0;
    }
    // The rim of a sheet is thin too, but straight in from it the sheet goes
    // on and on; a rod ends within its width.
    let mut travel = 0.0;
    let mut s = 0.5 * h;
    while s <= 7.5 * h {
        let d = dist(-n * s);
        if d > 0.0 {
            break;
        }
        travel = s;
        s += (-d).max(0.5 * h);
    }
    let rim = smoothstep(5.0 * h, 7.0 * h, travel);
    if rim >= 1.0 {
        return 1.0;
    }
    // The deepest spot found walking inward (straight or slanted) without
    // leaving the part: a rod of radius R is at most R deep, a plate half its
    // thickness; a thick part keeps getting deeper, even from right next to
    // its edge. Walking, not jumping, so a thin handle doesn't count the
    // thick body just past its far side.
    let mut dirs: Vec<Vec3> = (0..27)
        .map(|i| Vec3::new((i % 3) as f32 - 1.0, ((i / 3) % 3) as f32 - 1.0, (i / 9) as f32 - 1.0).normalize_or_zero())
        .filter(|v| v.dot(n) < -0.3)
        .collect();
    dirs.sort_by(|a, b| a.dot(n).total_cmp(&b.dot(n)));
    let (mut depth, mut core) = (0.0f32, Vec3::ZERO);
    for v in dirs {
        let mut s = 0.5 * h;
        while s <= 10.0 * h {
            let d = dist(v * s);
            if d > 0.0 {
                break;
            }
            if -d > depth {
                (depth, core) = (-d, v * s);
            }
            if depth > 3.5 * h {
                return 1.0;
            }
            // Inside, a step of -d can't pass the far side unseen.
            s += (-d).max(0.5 * h);
        }
    }
    smoothstep(2.0 * h, 3.5 * h, depth).max(rim).max(sheet(dist, core, depth))
}

/// 1 when the thin part around `core` (a spot `depth` deep inside it) is a
/// sheet or wall, 0 when it is a rod or a handle. From the middle of a wall
/// the surface is near only in front and behind; from the middle of a rod,
/// all the way round. So going `depth` away in all directions, a wall's
/// distance changes about half as fast as the step on average, a rod's
/// about 0.8 times. (A wall's edges and steps wear; a rod would wear all
/// over.)
fn sheet(dist: &mut dyn FnMut(Vec3) -> f32, core: Vec3, depth: f32) -> f32 {
    if depth <= 0.0 {
        return 0.0;
    }
    // First move closer to the middle: away from the nearest surface.
    let g = outward(&mut |o| dist(core + o), depth * 0.05);
    let (mut q, mut dq) = (core, -depth);
    for t in [0.1, 0.2, 0.35] {
        let p = core - g * (t * depth);
        let d = dist(p);
        if d < dq {
            (q, dq) = (p, d);
        }
    }
    let s = -dq;
    // One of each opposite pair of the 26 grid directions (both are sampled).
    let mut sum = 0.0;
    for i in 14..27 {
        let v = Vec3::new((i % 3) as f32 - 1.0, ((i / 3) % 3) as f32 - 1.0, (i / 9) as f32 - 1.0).normalize();
        sum += (dist(q + v * s) + dist(q - v * s) - 2.0 * dq) / (2.0 * s);
    }
    smoothstep(0.7, 0.6, sum / 13.0)
}

/// Wear and dirt at a surface point. `p`: the point in world meters (for the
/// chip and smudge noise). `dist(o, others)`: the shape's distance (meters) at
/// the point moved by `o` (meters, any fixed orientation); with `others`, the
/// nearest of it and the objects around it (dirt gathers where things meet;
/// wear looks at the object's own shape).
pub fn weather(wear: Option<&Wear>, dirt: Option<&Dirt>, p: Vec3, dist: &mut dyn FnMut(Vec3, bool) -> f32, f: Finish) -> Finish {
    let worn = wear.map_or(0.0, |w| edge_value(w, p, &mut |o| dist(o, false)));
    let dirty = dirt.map_or(0.0, |d| crevice_value(d, p, dist));
    weather_by(wear, dirt, worn, dirty, f)
}

/// [`weather`] with how worn (`worn`, the edges mask) and how dirty
/// (`dirty`, the crevices mask) the spot is already known.
pub fn weather_by(wear: Option<&Wear>, dirt: Option<&Dirt>, worn: f32, dirty: f32, f: Finish) -> Finish {
    let mut f = f;
    if let Some(w) = wear.filter(|_| worn > 0.0) {
        let v = worn;
        let c = w.color.unwrap_or(f.color + (Vec3::ONE - f.color) * 0.35);
        f.color = f.color.lerp(c, v);
        f.roughness += (w.roughness.unwrap_or(f.roughness * 0.7) - f.roughness) * v;
        f.metallic += (w.metallic.unwrap_or(f.metallic) - f.metallic) * v;
    }
    if let Some(d) = dirt.filter(|_| dirty > 0.0) {
        let v = dirty;
        f.color = f.color.lerp(d.color, v);
        f.roughness += (d.roughness - f.roughness) * v;
        f.metallic *= 1.0 - v;
    }
    f
}

/// How worn a surface point is, 0 to 1: the edges mask. Only `width`,
/// `amount`, `chips`, `chip_size` and `seed` of `w` count. `dist(o)`: the
/// object's own distance at the point moved by `o`.
pub fn edge_value(w: &Wear, p: Vec3, dist: &mut dyn FnMut(Vec3) -> f32) -> f32 {
    let k = w.width;
    let n = outward(dist, k * 0.05);
    let mut e = ((bend(dist, k, n) - 0.15) / 0.85).clamp(0.0, 1.0);
    if e > 0.0 {
        e *= body(dist, k);
    }
    if e <= 0.0 {
        return 0.0;
    }
    let noise = fbm(p / w.chip_size, 3, w.seed ^ 0x3c1);
    // `amount` is about how much of a sharp edge wears (e is 1 there):
    // at 0.2 a few chips, at 0.9 nearly all of it and the softer
    // curves around.
    let edge = 1.6 * (1.0 - w.amount.clamp(0.02, 0.98));
    // Chips break the band up, but only near an edge.
    let chipped = smoothstep(edge - 0.08, edge + 0.08, e * (1.0 + 1.6 * noise));
    // Rubbed: fades in smoothly toward the edge, a little uneven.
    let rubbed = smoothstep(edge - 0.5, edge + 0.3, e * (1.0 + 0.3 * noise));
    rubbed + (chipped - rubbed) * w.chips.clamp(0.0, 1.0)
}

/// How much dirt gathers at a surface point, 0 to 0.9: the crevices mask.
/// Only `width`, `amount` and `seed` of `d` count. `dist(o, others)` as in
/// `weather` (dirt also gathers where other objects come close).
pub fn crevice_value(d: &Dirt, p: Vec3, dist: &mut dyn FnMut(Vec3, bool) -> f32) -> f32 {
    let k = d.width;
    let e = ((hidden(dist, k) - 0.1) / 0.6).clamp(0.0, 1.0);
    if e <= 0.0 {
        return 0.0;
    }
    let smudge = fbm(p / (k * 2.0), 3, d.seed ^ 0x5a7);
    // Grows smoothly with how hidden the spot is (amount 0.5: as much as it
    // is hidden; 1: twice that), in uneven smudges.
    (e * 2.0 * d.amount * (1.0 + 0.6 * smudge)).clamp(0.0, 1.0) * 0.9
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pat(kind: Kind) -> Pattern {
        Pattern::new(kind, None, None, kind.default_scale(), Vec3::Y, 1.0, 1)
    }

    #[test]
    fn every_kind_varies_and_stays_in_range() {
        for kind in [Kind::Wood, Kind::Brushed, Kind::Spun, Kind::Fabric, Kind::Stone, Kind::Rust, Kind::Grain, Kind::Hair, Kind::Scales] {
            let p = pat(kind);
            let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
            for i in 0..400 {
                let x = Vec3::new(i as f32 * 0.37, (i * 7 % 13) as f32 * 0.21, (i * 3 % 11) as f32 * 0.13) * p.scale;
                let l = p.look(x, Vec3::Z, Vec3::new(0.6, 0.4, 0.2), 0.5, 0.0);
                let g = l.color.x;
                lo = lo.min(g);
                hi = hi.max(g);
                assert!(l.color.min_element() >= 0.0 && l.color.max_element() <= 1.0);
                assert!((0.0..=1.0).contains(&l.roughness));
                assert!((l.normal.length() - 1.0).abs() < 1e-3 && l.normal.dot(Vec3::Z) > 0.3, "{kind:?} {:?}", l.normal);
            }
            assert!(hi - lo > 0.05, "{kind:?} barely varies: {lo}..{hi}");
        }
    }

    #[test]
    fn no_bump_keeps_the_normal() {
        let mut p = pat(Kind::Fabric);
        p.bump = 0.0;
        assert_eq!(p.look(Vec3::new(0.1, 0.2, 0.3), Vec3::Z, Vec3::ONE, 0.5, 0.0).normal, Vec3::Z);
    }

    #[test]
    fn a_squashed_part_keeps_its_normal_without_bumps() {
        // In a part squashed or sheared out of shape, a pattern without bumps
        // gives back the normal it was given (it went in and out by matrices
        // that only undo each other for turns, which bent the shading).
        let mut p = pat(Kind::Fabric);
        p.bump = 0.0;
        let j = Mat3::from_cols(Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.4, 2.0, 0.0), Vec3::new(0.0, 0.3, 0.5));
        let n = Vec3::new(0.3, 0.8, 0.52).normalize();
        assert_eq!(p.look_in_part(Vec3::new(0.1, 0.2, 0.3), j, n, Vec3::ONE, 0.5, 0.0).normal, n);
    }

    #[test]
    fn features_smaller_than_a_pixel_average_out() {
        // Threads 3 mm apart seen through 1 cm pixels: one even shade, no stripes.
        let p = pat(Kind::Fabric);
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for i in 0..200 {
            let x = Vec3::new(i as f32 * 0.0137, i as f32 * 0.0071, 0.0);
            let l = p.look(x, Vec3::Z, Vec3::ONE, 0.5, 0.01);
            lo = lo.min(l.color.x);
            hi = hi.max(l.color.x);
            assert!(l.normal.dot(Vec3::Z) > 0.999, "far bumps should fade");
        }
        assert!(hi - lo < 0.02, "far fabric still varies: {lo}..{hi}");
    }

    #[test]
    fn edges_wear_and_creases_gather_dirt() {
        // A box edge along the z axis at x = y = 0, the solid at x, y < 0.
        let corner = |q: Vec3| q.x.max(q.y);
        let wear = Wear { color: Some(Vec3::ONE), metallic: Some(1.0), roughness: None, width: 0.01, amount: 0.5, chips: 1.0, chip_size: 0.015, seed: 0 };
        let red = Finish { color: Vec3::new(0.5, 0.0, 0.0), roughness: 0.5, metallic: 0.0 };
        let worn = Wear { amount: 0.9, ..wear.clone() };
        let at = |p: Vec3| weather(Some(&worn), None, p, &mut |o, _| corner(p + o), red);
        // Right at the edge: worn (bare metal); far along the top face: untouched.
        assert_eq!(at(Vec3::new(-0.0005, 0.0, 0.0)).metallic, 1.0);
        assert_eq!(at(Vec3::new(-0.05, 0.0, 0.0)), red);
        // Rubbed wear (chips 0) fades in smoothly toward the edge: many
        // in-between shades, fading out with distance.
        let rub = Wear { chips: 0.0, ..worn.clone() };
        let m: Vec<f32> = (0..40)
            .map(|i| {
                let p = Vec3::new(-0.0002 - i as f32 * 0.0003, 0.0, 0.0);
                weather(Some(&rub), None, p, &mut |o, _| corner(p + o), red).metallic
            })
            .collect();
        assert!(m[0] > 0.9 && *m.last().unwrap() < 0.1, "{m:?}");
        assert!(m.iter().filter(|&&v| v > 0.15 && v < 0.85).count() >= 4, "{m:?}");
        // `amount` is about how much of a sharp edge wears.
        let along = |a: f32| {
            let w = Wear { amount: a, ..wear.clone() };
            (0..400).map(|i| weather(Some(&w), None, Vec3::new(-0.0005, 0.0, i as f32 * 0.002), &mut |o, _| corner(Vec3::new(-0.0005, 0.0, 0.0) + o), red).metallic).sum::<f32>() / 400.0
        };
        let (few, half, most) = (along(0.2), along(0.5), along(0.9));
        assert!(few < 0.3 && (0.5..0.9).contains(&half) && most > 0.95, "{few} {half} {most}");
        // A broad curve (a tank 1 m across) stays clean.
        let tank = |q: Vec3| Vec3::new(q.x, 0.0, q.z).length() - 0.5;
        let p = Vec3::new(0.5, 0.0, 0.0);
        assert_eq!(weather(Some(&wear), None, p, &mut |o, _| tank(p + o), red), red);
        // Rods about as thin as the wear band stay painted (they bend like an
        // edge all the way round).
        for r in [0.005, 0.01, 0.015, 0.022] {
            let rod = |q: Vec3| Vec3::new(q.x, 0.0, q.z).length() - r;
            let p = Vec3::new(r, 0.0, 0.0);
            let f = weather(Some(&worn), None, p, &mut |o, _| rod(p + o), red);
            assert!(f.metallic < 0.1, "rod radius {r}: {f:?}");
        }
        // Also a handle (a rod 8 mm thick) 1 cm above a big body: all round it.
        let handle = |q: Vec3| (Vec3::new(q.x, q.y, 0.0).length() - 0.008).min(q.y + 0.018);
        for a in 0..8 {
            let t = a as f32 * std::f32::consts::FRAC_PI_4;
            let p = Vec3::new(t.cos(), t.sin(), 0.0) * 0.008;
            let f = weather(Some(&worn), None, p, &mut |o, _| handle(p + o), red);
            assert!(f.metallic < 0.1, "handle at {p}: {f:?}");
        }
        // A thick bar's edge still wears.
        let bar = |q: Vec3| (q.abs() - Vec3::new(0.1, 0.1, 1.0)).max_element();
        let p = Vec3::new(0.0995, 0.1, 0.0);
        assert_eq!(weather(Some(&worn), None, p, &mut |o, _| bar(p + o), red).metallic, 1.0);
        // The rim of a sheet 4 mm thick (wide, unlike a rod) wears.
        let sheet = |q: Vec3| (q.z.abs() - 0.002).max(q.x).max(-q.x - 0.2);
        let lip: f32 = (0..100)
            .map(|i| {
                let p = Vec3::new(0.0, i as f32 * 0.003, 0.0);
                weather(Some(&worn), None, p, &mut |o, _| sheet(p + o), red).metallic
            })
            .sum::<f32>()
            / 100.0;
        assert!(lip > 0.7, "sheet rim {lip}");
        // A hull wall 2 cm thick with a plank step on it (a wall, not a rod):
        // the step's edge wears, even with a band almost as wide as the wall.
        let step = |q: Vec3| {
            let lower = ((q.x + 0.01).abs() - 0.01).max(q.y);
            let upper = ((q.x + 0.024).abs() - 0.01).max(-q.y);
            lower.min(upper)
        };
        let plank = Wear { width: 0.008, ..worn.clone() };
        let edge: f32 = (0..100)
            .map(|i| {
                // Half on the step's top, half on the hull's outer face.
                let p = if i % 2 == 0 { Vec3::new(-0.0005, 0.0, i as f32 * 0.003) } else { Vec3::new(0.0, -0.0005, i as f32 * 0.003) };
                weather(Some(&plank), None, p, &mut |o, _| step(p + o), red).metallic
            })
            .sum::<f32>()
            / 100.0;
        assert!(edge > 0.7, "plank step {edge}");
        // A wall 6 mm thick (thinner than the 1 cm band), its face at x = 0:
        // with a gap behind it, or a block pressed against its back (soil in
        // a tub), the face stays painted.
        let wall = |q: Vec3| (q.x + 0.003).abs() - 0.003;
        let block = |q: Vec3| (q.x + 0.005).max(-q.x - 0.5);
        let heavy = Wear { amount: 0.9, ..wear.clone() };
        for i in 0..20 {
            let p = Vec3::new(0.0, i as f32 * 0.0137, i as f32 * 0.0071);
            assert_eq!(weather(Some(&heavy), None, p, &mut |o, _| wall(p + o), red), red);
            assert_eq!(weather(Some(&heavy), None, p, &mut |o, _| wall(p + o).min(block(p + o)), red), red);
        }
        // An inside corner: the solid at x, y > 0.
        let inside = |q: Vec3| -(q.x.max(q.y));
        let dirt = Dirt { color: Vec3::ZERO, roughness: 1.0, width: 0.02, amount: 0.5, seed: 0 };
        let p = Vec3::new(-0.001, 0.0, 0.0);
        let f = weather(None, Some(&dirt), p, &mut |o, _| inside(p + o), red);
        assert!(f.color.x < 0.2, "{f:?}");
        let p = Vec3::new(-0.2, 0.0, 0.0);
        assert_eq!(weather(None, Some(&dirt), p, &mut |o, _| inside(p + o), red), red);
        // A slot 5 mm wide cut into the top (y = 0) of a block: grime gathers
        // at the bottom of a deep one, only a little in a shallow one.
        let slot = |depth: f32| move |q: Vec3| q.y.max(-(Vec3::new(q.x.abs() - 0.0025, (q.y + depth * 0.5).abs() - depth * 0.5, 0.0).max(Vec3::ZERO).length() + (q.x.abs() - 0.0025).max((q.y + depth * 0.5).abs() - depth * 0.5).min(0.0)));
        let grime = |depth: f32| {
            let f = slot(depth);
            let p = Vec3::new(0.0, -depth, 0.0);
            weather(None, Some(&dirt), p, &mut |o, _| f(p + o), red).color.x
        };
        let (shallow, deep) = (grime(0.0025), grime(0.02));
        assert!(deep < 0.15 && shallow > 0.3, "deep {deep}, shallow {shallow}");
        // A wide gap (2 cm between two tall walls) still gathers some with a wide reach.
        let wide = Dirt { width: 0.045, ..dirt.clone() };
        let gap = |q: Vec3| (0.01 - q.x.abs()).min(q.y + 0.1);
        let p = Vec3::new(0.0, -0.1, 0.0);
        let f = weather(None, Some(&wide), p, &mut |o, _| gap(p + o), red);
        assert!(f.color.x < 0.3, "{f:?}");
    }

    #[test]
    fn amount_turns_more_of_the_surface() {
        let mut means = Vec::new();
        for a in [0.1, 0.5, 0.9] {
            let mut p = pat(Kind::Rust);
            p.set_amount(a);
            means.push(p.mean);
        }
        assert!(means[0] + 0.1 < means[1] && means[1] + 0.1 < means[2], "{means:?}");
        // A little rust is a little: under 5% of the surface at 0.1.
        assert!(means[0] < 0.05, "{means:?}");
        let mut none = pat(Kind::Rust);
        none.set_amount(0.0);
        assert_eq!(none.mean, 0.0);
    }
}
