//! How previews light a surface: a small studio room around the camera, and
//! the usual metal/roughness material math (the same kind three.js, Blender and
//! game engines use), so metal shines and rough things look soft.
//!
//! The room turns with the camera, so every view is lit from the same side. It
//! has a big key light up and to the right (which also casts the shadows), a
//! softer fill on the left, a long light overhead and a rim light behind. Its
//! blurred copies (one per roughness) and the soft light it gives a rough
//! surface are worked out once and kept.
//!
//! What shiny things reflect is the same room with more contrast (a dark
//! floor, darker walls, sharper and brighter lights, two tall softboxes at the
//! sides), about as bright on average: polished metal is only as lively as
//! what it mirrors, and a room of even gray made chrome look like gray
//! plastic (three.js and Blender, with their contrasty rooms, showed chrome).

use glam::Vec3;
use std::f32::consts::PI;
use std::sync::OnceLock;

use crate::material::Optics;

/// Directions here are in the camera's frame: x right, y up, z toward the viewer.
#[derive(Clone, Copy)]
pub struct Frame {
    pub right: Vec3,
    pub up: Vec3,
    /// From the scene toward the camera.
    pub back: Vec3,
}

impl Frame {
    fn local(&self, d: Vec3) -> Vec3 {
        Vec3::new(d.dot(self.right), d.dot(self.up), d.dot(self.back))
    }
    fn world(&self, l: Vec3) -> Vec3 {
        self.right * l.x + self.up * l.y + self.back * l.z
    }
    /// The key light's direction (toward the light) in world space.
    pub fn key(&self) -> Vec3 {
        self.world(KEY_DIR.normalize())
    }
    /// The rim light's direction (toward the light, behind the model) in world space.
    pub fn rim(&self) -> Vec3 {
        self.world(RIM_DIR.normalize())
    }
}

/// Toward the key light, in the camera frame: up and to the right, in front.
const KEY_DIR: Vec3 = Vec3::new(0.45, 0.6, 0.7);
/// Light the key gives a surface facing it straight on (it also shows in reflections).
const KEY_LIGHT: f32 = 1.0;
/// How bright the walls are (tuned so previews match three.js and Blender).
const WALLS: f32 = 2.2;
/// Size of the key panel as seen from the model (cosine of its angular radius).
const KEY_COS: f32 = 0.96;
/// Toward the rim light, behind the model (see `room`).
const RIM_DIR: Vec3 = Vec3::new(0.2, 0.35, -1.0);

/// A soft-edged round panel of light.
fn panel(d: Vec3, center: Vec3, cos_r: f32, soft: f32) -> f32 {
    let c = d.dot(center.normalize());
    ((c - cos_r) / soft).clamp(0.0, 1.0)
}

/// What the room looks like in direction `d` (camera frame). `key`: include
/// the key panel (reflections see it; soft light leaves it out because the key
/// is added on its own, with shadows).
fn room(d: Vec3, key: bool) -> Vec3 {
    let y = d.y;
    // Walls: darker floor, lighter ceiling.
    let wall = WALLS * if y < 0.0 { 0.20 + 0.12 * (1.0 + y) } else { 0.32 + 0.16 * y };
    let mut c = Vec3::new(wall, wall, wall * 1.03);
    // Overhead strip light, long from left to right.
    let strip = ((y - 0.80) / 0.08).clamp(0.0, 1.0) * ((0.55 - d.z.abs()) / 0.2).clamp(0.0, 1.0);
    c += Vec3::splat(1.4 * strip);
    // Fill on the left, large and soft.
    c += Vec3::new(0.9, 0.93, 1.0) * (0.8 * panel(d, Vec3::new(-0.85, 0.25, 0.45), 0.80, 0.12));
    // A soft glow from behind the camera, so sides turned from the key light
    // and the insides of open shapes (a lamp shade, a cup) are not murky.
    c += Vec3::splat(0.5 * panel(d, Vec3::new(0.0, 0.15, 1.0), 0.5, 0.3));
    // Rim light behind, so edges catch light.
    c += Vec3::splat(1.0 * panel(d, RIM_DIR, 0.88, 0.06));
    if key {
        // Radiance that gives KEY_LIGHT of light from a panel this size.
        let solid = 2.0 * PI * (1.0 - KEY_COS);
        c += Vec3::new(1.0, 0.98, 0.95) * (KEY_LIGHT / solid * panel(d, KEY_DIR, KEY_COS, 0.01));
    }
    c
}

/// The room as mirrors see it: `room` with more contrast, about the same
/// average light (so rough metal, which sees the average, stays as bright).
fn mirror_room(d: Vec3, key: bool) -> Vec3 {
    let y = d.y;
    // A dark floor brightening toward the horizon, mid walls, a dim ceiling.
    let wall = WALLS * if y < 0.0 { 0.05 + 0.10 * (1.0 + y).powi(3) } else { 0.24 + 0.10 * y };
    let mut c = Vec3::new(wall, wall, wall * 1.03);
    // The same lights as `room`, smaller and brighter.
    let strip = ((y - 0.80) / 0.06).clamp(0.0, 1.0) * ((0.55 - d.z.abs()) / 0.12).clamp(0.0, 1.0);
    c += Vec3::splat(2.6 * strip);
    c += Vec3::new(0.9, 0.93, 1.0) * (2.0 * panel(d, Vec3::new(-0.85, 0.25, 0.45), 0.86, 0.05));
    c += Vec3::splat(0.5 * panel(d, Vec3::new(0.0, 0.15, 1.0), 0.5, 0.3));
    c += Vec3::splat(2.2 * panel(d, Vec3::new(0.2, 0.35, -1.0), 0.90, 0.04));
    // Two tall softboxes toward the back, right and left: bright streaks down
    // the sides of round metal.
    let tall = ((0.55 - (y - 0.15).abs()) / 0.1).clamp(0.0, 1.0);
    let az = d.x.atan2(d.z);
    c += Vec3::splat(2.4 * tall * ((0.18 - (az - 2.1).abs()) / 0.05).clamp(0.0, 1.0));
    c += Vec3::splat(1.6 * tall * ((0.14 - (az + 2.3).abs()) / 0.05).clamp(0.0, 1.0));
    if key {
        let solid = 2.0 * PI * (1.0 - KEY_COS);
        c += Vec3::new(1.0, 0.98, 0.95) * (KEY_LIGHT / solid * panel(d, KEY_DIR, KEY_COS, 0.01));
    }
    c
}

// Pre-blurred rooms, stored as small latitude-longitude pictures.
const W: usize = 96;
const H: usize = 48;
const LEVELS: usize = 6;

struct Env {
    /// One picture per roughness 0, 0.2, ... 1.
    spec: Vec<Vec<Vec3>>,
    /// Soft light on a surface facing each direction (no key), as 9 spherical
    /// harmonics coefficients.
    sh: [Vec3; 9],
}

fn dir_of(px: f32, py: f32) -> Vec3 {
    let phi = (px / W as f32) * 2.0 * PI - PI;
    let th = (py / H as f32) * PI;
    Vec3::new(th.sin() * phi.sin(), th.cos(), th.sin() * phi.cos())
}

fn sample_pic(pic: &[Vec3], d: Vec3) -> Vec3 {
    let phi = d.x.atan2(d.z);
    let th = d.y.clamp(-1.0, 1.0).acos();
    let fx = (phi + PI) / (2.0 * PI) * W as f32 - 0.5;
    let fy = (th / PI * H as f32 - 0.5).clamp(0.0, H as f32 - 1.0);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let xi = |x: f32| (x as i64).rem_euclid(W as i64) as usize;
    let y1 = (y0 as usize + 1).min(H - 1);
    let at = |x: usize, y: usize| pic[y * W + x];
    let (xa, xb, ya) = (xi(x0), xi(x0 + 1.0), y0 as usize);
    let top = at(xa, ya) * (1.0 - tx) + at(xb, ya) * tx;
    let bot = at(xa, y1) * (1.0 - tx) + at(xb, y1) * tx;
    top * (1.0 - ty) + bot * ty
}

fn hammersley(i: u32, n: u32) -> (f32, f32) {
    (i as f32 / n as f32, i.reverse_bits() as f32 * 2.328_306_4e-10)
}

fn basis(n: Vec3) -> (Vec3, Vec3) {
    let a = if n.y.abs() < 0.99 { Vec3::Y } else { Vec3::X };
    let t = a.cross(n).normalize();
    (t, n.cross(t))
}

fn sh9(d: Vec3) -> [f32; 9] {
    [
        0.282_095,
        0.488_603 * d.y,
        0.488_603 * d.z,
        0.488_603 * d.x,
        1.092_548 * d.x * d.y,
        1.092_548 * d.y * d.z,
        0.315_392 * (3.0 * d.z * d.z - 1.0),
        1.092_548 * d.x * d.z,
        0.546_274 * (d.x * d.x - d.y * d.y),
    ]
}

fn build() -> Env {
    // Level 0: the sharp room (fine samples average each texel, so the panels'
    // edges do not flicker).
    let base: Vec<Vec3> = (0..W * H)
        .map(|i| {
            let (x, y) = ((i % W) as f32, (i / W) as f32);
            let mut c = Vec3::ZERO;
            for sy in 0..3 {
                for sx in 0..3 {
                    c += mirror_room(dir_of(x + (sx as f32 + 0.5) / 3.0, y + (sy as f32 + 0.5) / 3.0), true);
                }
            }
            c / 9.0
        })
        .collect();
    let mut spec = vec![base.clone()];
    for l in 1..LEVELS {
        let rough = l as f32 / (LEVELS - 1) as f32;
        let a = (rough * rough).max(1e-3);
        let n_s = 256u32;
        // One thread on purpose: this runs inside a OnceLock, often from a
        // parallel loop, and work stealing there could re-enter it.
        let pic: Vec<Vec3> = (0..W * H).map(|i| {
            let n = dir_of((i % W) as f32 + 0.5, (i / W) as f32 + 0.5);
            let (t, b) = basis(n);
            let (mut sum, mut wsum) = (Vec3::ZERO, 0.0);
            for k in 0..n_s {
                // GGX importance sampling, view = normal (the usual split-sum shortcut).
                let (u, v) = hammersley(k, n_s);
                let phi = 2.0 * PI * u;
                let ct = ((1.0 - v) / (1.0 + (a * a - 1.0) * v)).sqrt();
                let st = (1.0 - ct * ct).max(0.0).sqrt();
                let h = t * (st * phi.cos()) + b * (st * phi.sin()) + n * ct;
                let l = h * (2.0 * n.dot(h)) - n;
                let nl = n.dot(l);
                if nl > 0.0 {
                    sum += sample_pic(&base, l) * nl;
                    wsum += nl;
                }
            }
            sum / wsum.max(1e-6)
        }).collect();
        spec.push(pic);
    }
    // Soft light: project the room without the key onto 9 harmonics.
    let mut coef = [Vec3::ZERO; 9];
    let n_s = 4096u32;
    for k in 0..n_s {
        let (u, v) = hammersley(k, n_s);
        let y = 1.0 - 2.0 * v;
        let r = (1.0 - y * y).max(0.0).sqrt();
        let phi = 2.0 * PI * u;
        let d = Vec3::new(r * phi.sin(), y, r * phi.cos());
        let c = room(d, false);
        for (j, s) in sh9(d).iter().enumerate() {
            coef[j] += c * *s;
        }
    }
    for c in coef.iter_mut() {
        *c *= 4.0 * PI / n_s as f32;
    }
    // Cosine convolution (irradiance), then divided by pi so a white surface
    // shows the light it gets.
    let band = [PI, 2.0 * PI / 3.0, PI / 4.0];
    for (j, c) in coef.iter_mut().enumerate() {
        let l = if j == 0 { 0 } else if j < 4 { 1 } else { 2 };
        *c *= band[l] / PI;
    }
    Env { spec, sh: coef }
}

/// Builds the room's pictures now (call before a parallel loop that lights things).
pub fn warm() {
    env();
}

fn env() -> &'static Env {
    static E: OnceLock<Env> = OnceLock::new();
    E.get_or_init(build)
}

/// Soft light on a surface facing `n` (camera frame), without the key.
fn soft(n: Vec3) -> Vec3 {
    let s = sh9(n);
    env().sh.iter().zip(s).fold(Vec3::ZERO, |a, (c, w)| a + *c * w).max(Vec3::ZERO)
}

/// The room's reflection in direction `r` (camera frame), blurred for `rough`.
fn reflection(r: Vec3, rough: f32) -> Vec3 {
    let e = env();
    let f = rough.clamp(0.0, 1.0) * (LEVELS - 1) as f32;
    let l0 = f.floor() as usize;
    let l1 = (l0 + 1).min(LEVELS - 1);
    let t = f - l0 as f32;
    sample_pic(&e.spec[l0], r) * (1.0 - t) + sample_pic(&e.spec[l1], r) * t
}

/// Karis' fit of the split-sum reflection table: (scale, bias) for F0.
fn env_brdf(nv: f32, rough: f32) -> (f32, f32) {
    let c0 = [-1.0, -0.0275, -0.572, 0.022];
    let c1 = [1.0, 0.0425, 1.04, -0.04];
    let r = [rough * c0[0] + c1[0], rough * c0[1] + c1[1], rough * c0[2] + c1[2], rough * c0[3] + c1[3]];
    let a004 = (r[0] * r[0]).min((-9.28 * nv).exp2()) * r[0] + r[1];
    (-1.04 * a004 + r[2], 1.04 * a004 + r[3])
}

/// A surface point to light.
pub struct Surface {
    pub albedo: Vec3,
    pub metallic: f32,
    pub roughness: f32,
    /// Unit normal facing the viewer, world space.
    pub n: Vec3,
    /// Unit direction from the point toward the eye, world space.
    pub v: Vec3,
    /// How much of the key light gets here (1 lit, 0 in shadow).
    pub shadow: f32,
    /// How open the point is to the room (1 open, 0 deep in a crack).
    pub ao: f32,
    /// Varnish, sheen, shine and subsurface settings (transmission is the
    /// renderer's: see `through`).
    pub optics: Optics,
    /// For subsurface: how thin the body is here, 1 thin enough for light from
    /// behind to shine through (an ear), 0 thick.
    pub thin: f32,
}

impl Surface {
    /// A plain surface (no varnish, sheen or subsurface).
    pub fn plain(albedo: Vec3, metallic: f32, roughness: f32, n: Vec3, v: Vec3, shadow: f32, ao: f32) -> Surface {
        Surface { albedo, metallic, roughness, n, v, shadow, ao, optics: Optics::default(), thin: 0.0 }
    }
}

/// The share of light a dielectric surface reflects head on, for an index of refraction.
fn ior_f0(ior: f32) -> f32 {
    if ior == 1.5 {
        return 0.04; // exactly, as before there were other indices
    }
    ((ior - 1.0) / (ior + 1.0)).powi(2)
}

/// Schlick's Fresnel.
fn fresnel(f0: Vec3, cos: f32) -> Vec3 {
    f0 + (Vec3::ONE - f0) * (1.0 - cos.clamp(0.0, 1.0)).powi(5)
}

/// One shiny layer: the room's reflection blurred for `rough`, with the key
/// light's share taken out where it is in shadow. Camera-frame vectors.
fn gloss(n: Vec3, v: Vec3, l: Vec3, rough: f32, f0: Vec3, shadow: f32, ao: f32, key: Vec3) -> Vec3 {
    let nv = n.dot(v).clamp(1e-4, 1.0);
    let nl = n.dot(l).max(0.0);
    let r = (n * (2.0 * n.dot(v)) - v).normalize();
    let (sc, bias) = env_brdf(nv, rough);
    let room_spec = reflection(r, rough) * (f0 * sc + Vec3::splat(bias)) * ao;
    // The key panel is already in the reflections; in shadow it must not shine.
    let key_seen = (1.0 - shadow) * nl;
    let key_spec = if key_seen > 0.0 {
        // Remove what the shadowed key adds to the room reflection.
        let h = (l + v).normalize();
        let a = rough * rough;
        let nh = n.dot(h).max(0.0);
        let d = a * a / (PI * (nh * nh * (a * a - 1.0) + 1.0).powi(2));
        let k = (rough + 1.0).powi(2) / 8.0;
        let g = nv / (nv * (1.0 - k) + k) * nl / (nl * (1.0 - k) + k);
        let fr = fresnel(f0, v.dot(h).max(0.0));
        key * fr * (d * g / (4.0 * nv * nl.max(1e-4))) * nl * key_seen
    } else {
        Vec3::ZERO
    };
    (room_spec - key_spec).max(Vec3::ZERO)
}

/// How much of what is behind a see-through (transmission) surface shows
/// through it, per color: its tint, less what the surface reflects.
pub fn through(s: &Surface) -> Vec3 {
    let nv = s.n.dot(s.v).abs();
    let f0 = Vec3::splat(ior_f0(s.optics.ior) * s.optics.specular) * s.optics.specular_color;
    s.optics.through_tint(s.albedo) * (Vec3::ONE - fresnel(f0.min(Vec3::ONE), nv))
}

/// The light leaving a surface toward the eye: (diffuse, specular). See-through
/// surfaces fade only the diffuse part; their reflections stay.
///
/// The optics are drawn cheaply, to show what each does, not to match a film
/// renderer: varnish as a second, sharper reflection over the surface; sheen
/// as a soft brightening toward the outline; subsurface as light wrapping
/// past where the lit side ends, in the subsurface color, softer shadows
/// tinted the same way, and thin parts glowing with the rim light behind them.
pub fn shade(s: &Surface, f: &Frame) -> (Vec3, Vec3) {
    let n = f.local(s.n);
    let v = f.local(s.v);
    let l = KEY_DIR.normalize();
    let o = &s.optics;
    let rough = s.roughness.clamp(0.04, 1.0);
    let nv = n.dot(v).clamp(1e-4, 1.0);
    let nl_raw = n.dot(l);
    let nl = nl_raw.max(0.0);
    let dielectric = (Vec3::splat(ior_f0(o.ior) * o.specular) * o.specular_color).min(Vec3::ONE);
    let f0 = dielectric.lerp(s.albedo, s.metallic);
    let diffuse_color = s.albedo * (1.0 - s.metallic);
    let key = Vec3::new(1.0, 0.98, 0.95) * KEY_LIGHT;

    // Diffuse: soft room light (dimmed in cracks) plus the key (dimmed in shadow).
    let mut diffuse = if o.subsurface > 0.0 {
        let w = o.subsurface * (1.0 - s.metallic);
        // The color light turns under the surface, brightest channel 1.
        let tint = o.subsurface_color / o.subsurface_color.max_element().max(1e-4);
        // Light wraps round past the lit side's edge, in the subsurface color.
        let wrap = 0.5 * w;
        let wrapped = ((nl_raw + wrap) / (1.0 + wrap)).max(0.0);
        let edge = (wrapped - nl).max(0.0) * tint;
        // Shadow edges and cracks soften and redden (a power below 1 lifts
        // the half-dark values, more for the colors that travel farther).
        let soften = |x: f32| -> Vec3 {
            let x = x.clamp(0.0, 1.0);
            Vec3::new(x.powf(1.0 - 0.6 * w * tint.x), x.powf(1.0 - 0.6 * w * tint.y), x.powf(1.0 - 0.6 * w * tint.z))
        };
        let shadow = soften(s.shadow);
        let ao = soften(s.ao);
        // Thin parts glow with the light behind them (an ear against the rim
        // light), and with the room's light from their far side.
        let rim = RIM_DIR.normalize();
        let back_view = v.dot(-(rim + n * 0.3).normalize()).max(0.0).powi(3);
        let glow_through = (Vec3::splat(1.6 * back_view) + soft(-n) * 0.5) * (s.thin * w) * tint;
        diffuse_color * (soft(n) * ao + key * (nl + edge) * shadow + glow_through)
    } else {
        diffuse_color * (soft(n) * s.ao + key * (nl * s.shadow))
    };

    // Reflections of the room (split-sum), dimmed in cracks.
    let mut spec = gloss(n, v, l, rough, f0, s.shadow, s.ao, key);

    // Sheen: soft light gathered toward the outline (velvet, knit, hair),
    // wider and softer with its roughness.
    if o.has_sheen() {
        let power = 5.0 - 3.0 * o.sheen_roughness;
        let edge = (1.0 - nv).powf(power);
        let light = soft(n) * s.ao + key * (nl * s.shadow);
        let sheen = o.sheen_color * light * (0.06 + 1.5 * edge);
        // What the sheen catches does not reach the surface under it.
        diffuse *= 1.0 - o.sheen_color.max_element() * 0.25;
        diffuse += sheen;
    }

    // Varnish: a clear layer on top with its own, usually sharper, reflection;
    // what it reflects does not reach the surface under it.
    if o.clearcoat > 0.0 {
        let cc_rough = o.clearcoat_roughness.clamp(0.04, 1.0);
        let fc = fresnel(Vec3::splat(0.04), nv) * o.clearcoat;
        let coat = gloss(n, v, l, cc_rough, Vec3::splat(0.04), s.shadow, s.ao, key) * o.clearcoat;
        diffuse *= Vec3::ONE - fc;
        spec = spec * (Vec3::ONE - fc) + coat;
    }
    (diffuse, spec)
}

/// The light leaving a point of a strand (hair, fur, grass) toward the eye,
/// in the preview's room. A strand is a thin tube, so light is worked out
/// from its direction `t` instead of a surface normal (Kajiya and Kay): it
/// is lit by how square the light crosses it, and shines in a band along
/// it. Two shines, as on real hair: a white one, and a wider one in the
/// strand's color, shifted toward the tip; light from behind (the rim)
/// glows through the strand's edges.
///
/// `out`: about away from the body (the root's normal). `lit`: how much key
/// light gets here (shadows by the body and other strands), `open`: how much
/// of the room's soft light. Everything in world directions.
#[allow(clippy::too_many_arguments)]
pub fn hair(color: Vec3, t: Vec3, v: Vec3, out: Vec3, lit: f32, open: f32, roughness: f32, coat: f32, f: &Frame) -> Vec3 {
    let t = f.local(t);
    let v = f.local(v);
    let out = f.local(out);
    let l = KEY_DIR.normalize();
    let across = |a: Vec3| (1.0 - t.dot(a).powi(2)).max(0.0).sqrt();
    let key = Vec3::new(1.0, 0.98, 0.95) * KEY_LIGHT;
    // The side of the strand the eye sees: out of the hair, turned to the eye.
    let side = (out + v * 0.6 - t * t.dot(out + v * 0.6)).normalize_or(v);
    let mut c = color * (key * (across(l) * lit * 0.65) + soft(side) * (0.45 * open));
    // Shine: about as wide as the roughness says.
    let rough = roughness.clamp(0.05, 1.0);
    let e1 = (2.0 / (rough * rough)).clamp(6.0, 800.0);
    let h = (l + v).normalize_or(v);
    let band = |tt: Vec3, e: f32| {
        let th = tt.dot(h);
        (1.0 - th * th).max(0.0).sqrt().powf(e)
    };
    let t1 = (t - out * 0.10).normalize_or(t);
    let t2 = (t + out * 0.16).normalize_or(t);
    let tint = Vec3::new(color.x.sqrt(), color.y.sqrt(), color.z.sqrt());
    let r = band(t1, e1) * (0.10 + 0.25 * coat) * (e1 / 20.0).sqrt();
    let trt = band(t2, e1 * 0.35) * 0.22 * (e1 / 60.0).sqrt();
    c += key * ((tint * trt + Vec3::splat(r)) * lit);
    // Light from behind passing through the strand's edges.
    let rim = RIM_DIR.normalize();
    let back = (-v.dot(rim)).max(0.0).powi(2) * 0.6 + (1.0 - v.dot(side).abs()).powi(3) * 0.25;
    c += tint * (across(rim) * back * open.max(0.3) * 0.35);
    c
}

/// How open a surface spot is to the room's light (1 open, down to 0.4 in a
/// crack): the field preview's ambient occlusion, also baked into exported
/// pictures so a glTF viewer darkens the same cracks. `dist(h)`: the distance
/// to the nearest solid from `h` meters out along the spot's normal. `scale`:
/// the scene's size (half its box's diagonal), which sets how far it looks.
pub fn ambient_occlusion(scale: f32, dist: &mut dyn FnMut(f32) -> f32) -> f32 {
    let mut occ = 0.0;
    let mut w = 1.0;
    for i in 1..=5 {
        let hd = scale * 0.02 * i as f32;
        occ += (hd - dist(hd)) * w;
        w *= 0.7;
    }
    // Never fully black: light bounces into real gaps and hollows too.
    0.4 + 0.6 * (1.0 - occ / (scale * 0.06)).clamp(0.0, 1.0)
}

/// Khronos PBR Neutral tone mapping: keeps colors as they are up to bright
/// highlights, then rolls them off to white (as three.js and Blender do with
/// the same setting).
pub fn tone_map(c: Vec3) -> Vec3 {
    let start = 0.8 - 0.04;
    let desat = 0.15;
    let x = c.min_element();
    let offset = if x < 0.08 { x - 6.25 * x * x } else { 0.04 };
    let c = c - Vec3::splat(offset);
    let peak = c.max_element();
    if peak < start {
        return c;
    }
    let d = 1.0 - start;
    let new_peak = 1.0 - d * d / (peak + d - start);
    let c = c * (new_peak / peak);
    let g = 1.0 - 1.0 / (desat * (peak - new_peak) + 1.0);
    c.lerp(Vec3::splat(new_peak), g)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn front() -> Frame {
        Frame { right: Vec3::X, up: Vec3::Y, back: Vec3::Z }
    }

    #[test]
    fn white_matte_facing_the_key_is_bright_but_not_blown_out() {
        let f = front();
        let s = Surface::plain(Vec3::ONE, 0.0, 0.8, f.key(), Vec3::Z, 1.0, 1.0);
        let (d, sp) = shade(&s, &f);
        let c = tone_map(d + sp);
        assert!(c.x > 0.75 && c.x <= 1.0, "{c}");
    }

    #[test]
    fn shiny_metal_takes_its_color_from_reflections() {
        let f = front();
        let gold = Vec3::new(1.0, 0.7, 0.3);
        let s = Surface::plain(gold, 1.0, 0.2, Vec3::Z, Vec3::Z, 1.0, 1.0);
        let (d, sp) = shade(&s, &f);
        assert_eq!(d, Vec3::ZERO);
        assert!(sp.x > sp.z * 2.0, "gold reflections are warm: {sp}");
    }

    #[test]
    fn shadow_darkens_diffuse_and_key_shine() {
        let f = front();
        let mut s = Surface::plain(Vec3::splat(0.8), 0.0, 0.3, f.key(), Vec3::Z, 1.0, 1.0);
        let lit = shade(&s, &f);
        s.shadow = 0.0;
        let dark = shade(&s, &f);
        assert!(dark.0.x < lit.0.x * 0.7, "{} vs {}", dark.0.x, lit.0.x);
        assert!(dark.1.x <= lit.1.x);
    }

    #[test]
    fn room_builds_quickly() {
        let t = std::time::Instant::now();
        warm();
        assert!(t.elapsed().as_secs_f32() < 5.0, "{:?}", t.elapsed());
    }

    #[test]
    fn tone_map_keeps_midtones() {
        let c = Vec3::new(0.5, 0.3, 0.2);
        assert!((tone_map(c) - (c - Vec3::splat(0.04))).length() < 1e-6);
        assert!(tone_map(Vec3::splat(10.0)).max_element() <= 1.0);
    }
}
