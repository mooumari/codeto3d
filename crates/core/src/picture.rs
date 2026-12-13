//! Pictures on the surface: a PNG or JPEG thrown onto the shape like a slide
//! projector. Only surfaces facing the projector get it (fading out as they
//! turn away, none on the back), and nothing that something else hides from
//! the projector. With several views of the same model (pictures made from
//! `guides` cameras), each spot takes its color mostly from the view that
//! sees it most squarely, so there are no seams where views meet.
//!
//! The pictures live in the shape tree (`Sdf::Picture`), in the frame of the
//! shape they paint. Before drawing or baking they are collected into world
//! space ([`Pictures`]), so previews and baked textures read them the same way.

use std::sync::{Arc, Mutex};

use glam::{Mat3, Mat4, Quat, Vec2, Vec3, Vec4};

use crate::bounds::Aabb;
use crate::pattern::Finish;
use crate::sdf::Sdf;
use crate::tape::{Evaluator, Tape};
use crate::{Error, Result};

/// A decoded picture: linear colors times alpha, with smaller copies (each
/// half the size) for spots that cover many of its pixels.
pub struct Image {
    pub w: usize,
    pub h: usize,
    levels: Vec<Level>,
}

struct Level {
    w: usize,
    h: usize,
    px: Vec<Vec4>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}x{})", self.w, self.h)
    }
}

impl Image {
    /// Reads a PNG or JPEG.
    pub fn decode(bytes: &[u8]) -> Result<Image> {
        let pic = crate::compare::decode(bytes)?;
        let lin = crate::color::srgb_to_linear;
        let px: Vec<Vec4> = (0..pic.w * pic.h)
            .map(|i| {
                let c = pic.rgb[i];
                let a = pic.alpha.as_ref().map_or(1.0, |a| a[i]);
                Vec4::new(lin(c[0]) * a, lin(c[1]) * a, lin(c[2]) * a, a)
            })
            .collect();
        Ok(Image::from_linear(pic.w, pic.h, px))
    }

    /// From linear colors already times alpha, rows from the top.
    pub fn from_linear(w: usize, h: usize, px: Vec<Vec4>) -> Image {
        let mut levels = vec![Level { w, h, px }];
        while levels.last().is_some_and(|l| l.w > 1 || l.h > 1) {
            let l = levels.last().unwrap();
            let (nw, nh) = (l.w.div_ceil(2), l.h.div_ceil(2));
            let mut px = Vec::with_capacity(nw * nh);
            for y in 0..nh {
                for x in 0..nw {
                    let mut s = Vec4::ZERO;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        s += l.px[(y * 2 + dy).min(l.h - 1) * l.w + (x * 2 + dx).min(l.w - 1)];
                    }
                    px.push(s * 0.25);
                }
            }
            levels.push(Level { w: nw, h: nh, px });
        }
        Image { w, h, levels }
    }

    /// The color (linear, times alpha) and alpha at `uv` (0..1, v from the
    /// top), for a spot `spread` picture pixels wide.
    pub fn sample(&self, uv: Vec2, spread: f32) -> Vec4 {
        let lod = spread.max(1.0).log2().min((self.levels.len() - 1) as f32);
        let l0 = lod.floor() as usize;
        let a = bilinear(&self.levels[l0], uv);
        let f = lod - l0 as f32;
        if f > 1e-3 && l0 + 1 < self.levels.len() {
            a.lerp(bilinear(&self.levels[l0 + 1], uv), f)
        } else {
            a
        }
    }
}

fn bilinear(l: &Level, uv: Vec2) -> Vec4 {
    let x = (uv.x * l.w as f32 - 0.5).clamp(0.0, (l.w - 1) as f32);
    let y = (uv.y * l.h as f32 - 0.5).clamp(0.0, (l.h - 1) as f32);
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(l.w - 1), (y0 + 1).min(l.h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let at = |x: usize, y: usize| l.px[y * l.w + x];
    at(x0, y0).lerp(at(x1, y0), fx).lerp(at(x0, y1).lerp(at(x1, y1), fx), fy)
}

/// Decoded pictures, kept while the same bytes come again (every command reads
/// the scene's materials several times).
static CACHE: Mutex<Vec<(u64, usize, Arc<Image>)>> = Mutex::new(Vec::new());

/// Decodes a picture given as base64 file bytes.
pub fn decode_base64(text: &str) -> Result<Arc<Image>> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let key = (h.finish(), text.len());
    if let Ok(c) = CACHE.lock() {
        if let Some((_, _, img)) = c.iter().find(|(k, n, _)| (*k, *n) == key) {
            return Ok(img.clone());
        }
    }
    let bytes = base64_decode(text).ok_or_else(|| Error("the picture is not valid base64".into()))?;
    let img = Arc::new(Image::decode(&bytes)?);
    if let Ok(mut c) = CACHE.lock() {
        c.push((key.0, key.1, img.clone()));
        if c.len() > 24 {
            c.remove(0);
        }
    }
    Ok(img)
}

/// Standard base64 (with or without padding; spaces and line breaks skipped).
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub fn base64_encode(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            if k <= c.len() {
                out.push(T[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Where a picture is thrown from and how wide it spreads.
#[derive(Clone, Debug)]
pub struct Projector {
    pub image: Arc<Image>,
    pub origin: Vec3,
    pub fwd: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    /// Half the picture's width and height: meters (straight), or per meter
    /// of distance (`persp`).
    pub half: Vec2,
    pub persp: bool,
}

/// Where a spot lands in a projector's picture.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    /// In the picture, 0..1 from its top left.
    pub uv: Vec2,
    /// Direction from the spot toward the projector.
    pub to: Vec3,
    /// How far the projector is.
    pub dist: f32,
    /// How wide one picture pixel is there, in meters.
    pub pixel: f32,
}

impl Projector {
    /// `width` (and `height`, else from the picture's proportions) in meters;
    /// with `persp`, measured at the distance of `toward`.
    pub fn new(image: Arc<Image>, from: Vec3, toward: Vec3, up: Option<Vec3>, width: f32, height: Option<f32>, persp: bool) -> std::result::Result<Projector, String> {
        let fwd = (toward - from).normalize_or_zero();
        if fwd == Vec3::ZERO {
            return Err("from and toward are the same point".into());
        }
        let up0 = match up {
            Some(u) => u,
            None if fwd.y.abs() > 0.999 => Vec3::new(0.0, 0.0, -fwd.y.signum()),
            None => Vec3::Y,
        };
        let right = fwd.cross(up0).normalize_or_zero();
        if right == Vec3::ZERO {
            return Err("up points the same way as the projector looks".into());
        }
        let up = right.cross(fwd).normalize();
        if !(width.is_finite() && width > 0.0) {
            return Err(format!("width must be > 0, got {width}"));
        }
        let height = height.unwrap_or(width * image.h as f32 / image.w.max(1) as f32);
        if !(height.is_finite() && height > 0.0) {
            return Err(format!("height must be > 0, got {height}"));
        }
        let mut half = Vec2::new(width, height) * 0.5;
        if persp {
            half /= (toward - from).length();
        }
        Ok(Projector { image, origin: from, fwd, right, up, half, persp })
    }

    /// The same projector moved by `m` (directions turned with it; a
    /// straight picture grows with the scale).
    pub fn moved(&self, m: Mat4) -> Projector {
        let (r, u, f) = (m.transform_vector3(self.right), m.transform_vector3(self.up), m.transform_vector3(self.fwd));
        let half = if self.persp { self.half } else { self.half * Vec2::new(r.length(), u.length()) };
        let fwd = f.normalize_or(self.fwd);
        let right = r.normalize_or(self.right);
        let up = right.cross(fwd).normalize_or(self.up);
        Projector { image: self.image.clone(), origin: m.transform_point3(self.origin), fwd, right, up, half, persp: self.persp }
    }

    /// Where `p` lands in the picture, if it does.
    pub fn project(&self, p: Vec3) -> Option<Hit> {
        let q = p - self.origin;
        let along = q.dot(self.fwd);
        if along <= 0.0 {
            return None;
        }
        let (x, y, to, dist, across) = if self.persp {
            let len = q.length();
            (q.dot(self.right) / (along * self.half.x), q.dot(self.up) / (along * self.half.y), -q / len, len, self.half.x * along)
        } else {
            (q.dot(self.right) / self.half.x, q.dot(self.up) / self.half.y, -self.fwd, along, self.half.x)
        };
        if x.abs() > 1.0 || y.abs() > 1.0 {
            return None;
        }
        Some(Hit { uv: Vec2::new((x + 1.0) * 0.5, (1.0 - y) * 0.5), to, dist, pixel: 2.0 * across / self.image.w.max(1) as f32 })
    }
}

/// The pictures of one `picture` node, in the frame of the shape it paints.
#[derive(Clone, Debug)]
pub struct PictureSet {
    pub views: Vec<Projector>,
    /// Only inside this shape.
    pub region: Option<Sdf>,
    /// Only on this material.
    pub material: Option<u32>,
    /// Degrees from facing the projector at which the picture is gone.
    pub fade: f32,
    pub opacity: f32,
    /// Where it covers the surface: this roughness and metalness.
    pub roughness: Option<f32>,
    pub metallic: Option<f32>,
    /// The views are placed in the world, not in the shape's frame.
    pub world: bool,
    /// A mesh file's own look (`meshShape`): read at the nearest point of its
    /// surface, where the surface lies on it and keeps the color and material
    /// in `own` (paint over it wins). No views then.
    pub source: Option<Arc<crate::source::MeshSource>>,
    pub own: (Vec3, u32),
    /// A mesh file's look only covers the surface the file makes in the shape
    /// tree (the side that wins each join or cut): it hands over to the other
    /// side's over this width, in meters.
    pub blend: f32,
    /// No file's look inside this shape (the file's frame), coming back over
    /// the width given with it.
    pub off: Option<(Sdf, f32)>,
}

/// Which surface a mesh file's look covers: the shape tree of the object
/// around it, with the file's own shape marked, evaluated for the distance and
/// for how much of the surface there is the file's (1: it wins every join and
/// cut on the way up; 0: another shape makes the surface: a part blended on,
/// the walls of a cut). Parts far from the point are skipped by their boxes.
enum Own {
    /// No file's shape inside: just its distance (shape only).
    Plain { sdf: Sdf, b: Aabb },
    /// The file's shape.
    Target { sdf: Sdf },
    Join { union: bool, kids: Vec<Own>, k: f32 },
    Cut { base: Box<Own>, cut: Box<Own>, k: f32 },
    /// A node with one child (moves, copies, bends, offsets), its own child left empty.
    Wrap { node: Sdf, child: Box<Own> },
}

fn holds(s: &Sdf, target: &Arc<PictureSet>) -> bool {
    match s {
        Sdf::Picture { set, .. } if Arc::ptr_eq(set, target) => true,
        Sdf::Picture { base, .. } | Sdf::Paint { base, .. } => holds(base, target),
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().any(|c| holds(c, target)),
        Sdf::Subtract { base, cut, .. } => holds(base, target) || holds(cut, target),
        other => crate::bounds::single_child(other).is_some_and(|c| holds(c, target)),
    }
}

impl Own {
    fn build(s: &Sdf, target: &Arc<PictureSet>) -> Own {
        if !holds(s, target) {
            return Own::Plain { sdf: s.shape_only(), b: crate::bounds::bounds(s) };
        }
        match s {
            Sdf::Picture { base, set } if Arc::ptr_eq(set, target) => Own::Target { sdf: base.shape_only() },
            Sdf::Picture { base, .. } | Sdf::Paint { base, .. } | Sdf::Named { child: base, .. } => Own::build(base, target),
            Sdf::Union { children, k } => Own::Join { union: true, kids: children.iter().map(|c| Own::build(c, target)).collect(), k: *k },
            Sdf::Intersect { children, k } => Own::Join { union: false, kids: children.iter().map(|c| Own::build(c, target)).collect(), k: *k },
            Sdf::Subtract { base, cut, k } => Own::Cut { base: Box::new(Own::build(base, target)), cut: Box::new(Own::build(cut, target)), k: *k },
            other => {
                let child = crate::bounds::single_child(other).expect("the remaining nodes have one child");
                Own::Wrap { node: other.with_child(Sdf::Empty), child: Box::new(Own::build(child, target)) }
            }
        }
    }

    /// The distance at `p`, and how much of the surface there is the file's.
    /// `fade`: the hand-over width in this frame.
    fn eval(&self, p: Vec3, fade: f32) -> (f32, f32) {
        // How much the second side wins over the first (`a` and `b` the
        // values compared; the larger wins for `max`).
        let wins = |a: f32, b: f32, max: bool| {
            let x = if max { b - a } else { a - b };
            if fade <= 0.0 { if x > 0.0 { 1.0 } else { 0.0 } } else { (0.5 + x / fade).clamp(0.0, 1.0) }
        };
        match self {
            Own::Plain { sdf, .. } => (sdf.dist(p), 0.0),
            Own::Target { sdf } => (sdf.dist(p), 1.0),
            Own::Join { union, kids, k } => {
                let mut acc: Option<(f32, f32)> = None;
                // The parts holding the file first, then the others (far ones skipped: in a
                // union a part farther than the blend and hand-over changes nothing).
                for kid in kids.iter().filter(|c| !matches!(c, Own::Plain { .. })).chain(kids.iter().filter(|c| matches!(c, Own::Plain { .. }))) {
                    if let (true, Some((d, _)), Own::Plain { b, .. }) = (*union, acc, kid) {
                        if b.is_empty() || box_distance(b, p) > (d.max(0.0) + k + fade) * 1.5 + 1e-6 {
                            continue;
                        }
                    }
                    let (cd, co) = kid.eval(p, fade);
                    acc = Some(match acc {
                        None => (cd, co),
                        Some((d, o)) => {
                            let w = wins(d, cd, !*union);
                            let nd = if *union { crate::tape::smin_d(d, cd, *k) } else { crate::tape::smax_d(d, cd, *k) };
                            (nd, o + (co - o) * w)
                        }
                    });
                }
                acc.unwrap_or((1e9, 0.0))
            }
            Own::Cut { base, cut, k } => {
                let (d, o) = base.eval(p, fade);
                if let Own::Plain { b, .. } = cut.as_ref() {
                    if b.is_empty() || box_distance(b, p) > (d.abs() + k + fade) * 1.5 + 1e-6 {
                        return (d, o);
                    }
                }
                let (cd, co) = cut.eval(p, fade);
                let w = wins(d, -cd, true);
                (crate::tape::smax_d(d, -cd, *k), o + (co - o) * w)
            }
            Own::Wrap { node, child } => match node {
                Sdf::Transform { t, inv_rot, s, s_min, .. } => {
                    let (d, o) = child.eval((*inv_rot * (p - *t)) / *s, fade / s_min.max(1e-12));
                    (d * s_min, o)
                }
                Sdf::Mirror { axes, .. } => {
                    let mut q = p;
                    for (i, on) in axes.iter().enumerate() {
                        if *on {
                            q[i] = q[i].abs();
                        }
                    }
                    child.eval(q, fade)
                }
                Sdf::Repeat { spacing, count, .. } => child.eval(crate::tape::repeat_point(p, *spacing, *count), fade),
                Sdf::RadialRepeat { count, phase, .. } => child.eval(crate::tape::radial_point(p, *count, *phase), fade),
                Sdf::Twist { k, .. } => {
                    let (sn, cs) = (k * p.y).sin_cos();
                    child.eval(Vec3::new(cs * p.x - sn * p.z, p.y, sn * p.x + cs * p.z), fade)
                }
                Sdf::Bend { k, .. } => {
                    let (sn, cs) = (k * p.x).sin_cos();
                    child.eval(Vec3::new(cs * p.x - sn * p.y, sn * p.x + cs * p.y, p.z), fade)
                }
                Sdf::Lift { map, .. } => child.eval(map.unlift(p), fade),
                // A swollen surface is still the file's own.
                Sdf::Warp { warp, .. } => {
                    let (q, swell) = warp.back_and_swell(p);
                    let (d, o) = child.eval(q, fade);
                    (d - swell, o)
                }
                Sdf::Slice { n, off, .. } => {
                    let (d, o) = child.eval(p, fade);
                    let plane = p.dot(*n) - off;
                    (d.max(plane), o * (1.0 - wins(d, plane, true)))
                }
                Sdf::Round { r, .. } => {
                    let (d, o) = child.eval(p, fade);
                    (d - r, o)
                }
                Sdf::Shell { t, .. } => {
                    let (d, o) = child.eval(p, fade);
                    (d.max(-(d + t)), o)
                }
                Sdf::Displace { amp, freq, seed, .. } => {
                    let (d, o) = child.eval(p, fade);
                    (d + amp * crate::noise::noise3(p * *freq, *seed), o)
                }
                Sdf::Band { band, .. } => {
                    let (d, o) = child.eval(p, fade);
                    (band.dist(p, d), o)
                }
                _ => child.eval(p, fade),
            },
        }
    }
}

/// How far `p` is from the box (0 inside it).
fn box_distance(b: &Aabb, p: Vec3) -> f32 {
    (b.min - p).max(p - b.max).max(Vec3::ZERO).length()
}

/// How strongly a surface facing `cos` (cosine of the angle to the projector)
/// takes the picture: 0 at the fade angle, full from two fifths of the way
/// from there to facing it squarely.
pub fn facing(cos: f32, fade_deg: f32) -> f32 {
    let gone = fade_deg.to_radians().cos();
    let full = gone + (1.0 - gone) * 0.4;
    let t = ((cos - gone) / (full - gone).max(1e-4)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How much a view counts where several see the same spot: the squarer, the
/// more (a view at 60° counts 1/16 of one facing it).
pub fn view_weight(cos: f32) -> f32 {
    cos.max(0.0).powi(4)
}

/// Mixes what the views see at one spot: (color, alpha, facing cosine) per
/// view that sees it. Returns the color and how much of the spot it covers.
/// Coverage adds up across views: on an edge seen by two views, each picture's
/// outline pixel is half see-through, and together they cover it.
pub fn blend(seen: &[(Vec3, f32, f32)], fade_deg: f32) -> Option<(Vec3, f32)> {
    let (mut sum, mut wsum, mut cover) = (Vec3::ZERO, 0.0f32, 0.0f32);
    for &(c, a, cos) in seen {
        let f = facing(cos, fade_deg);
        let w = view_weight(cos) * f * a;
        sum += c * w;
        wsum += w;
        cover += f * a;
    }
    (wsum > 1e-9).then(|| (sum / wsum, cover.min(1.0)))
}

/// One step from a picture's shape out to the world: a move (turn and
/// scale), or a warp's soft push and pull.
#[derive(Clone)]
enum Link {
    Move(Vec3, Quat, Vec3),
    Warp(Arc<crate::warp::Warp>),
}

/// The steps from the world in to a picture's shape, outermost first.
type Chain = Vec<Link>;

/// `sdf` placed by the chain. `swells`: with the warps' swells (a shape's
/// surface), or only where they move points (a region given in the shape's
/// frame).
fn wrap(chain: &Chain, sdf: Sdf, swells: bool) -> Sdf {
    chain.iter().rev().fold(sdf, |acc, link| match link {
        &Link::Move(t, rot, s) => Sdf::Transform { t, rot, inv_rot: rot.inverse(), s, s_min: s.abs().min_element(), child: Box::new(acc) },
        Link::Warp(w) => {
            let w = if swells || !w.swells() { w.clone() } else { Arc::new(w.without_swells()) };
            if w.brushes.is_empty() { acc } else { Sdf::Warp { warp: w, child: Box::new(acc) } }
        }
    })
}

/// The chain's moves as one matrix (warps left out: thrown pictures stay
/// where they were thrown).
fn matrix(chain: &Chain) -> Mat4 {
    chain.iter().fold(Mat4::IDENTITY, |m, link| match link {
        &Link::Move(t, r, s) => m * Mat4::from_scale_rotation_translation(s, r, t),
        Link::Warp(_) => m,
    })
}

/// From the world to a mesh file's own frame, through moves and warps.
struct ToShape(Chain);

impl ToShape {
    /// The shape's point for the world point `p`, and the world direction `n`
    /// turned into the shape's frame (normals turn by the transposed stretch);
    /// also each step's point, for `normal_out`.
    fn map(&self, p: Vec3, n: Vec3) -> (Vec3, Vec3, Vec<Vec3>) {
        let (mut x, mut n) = (p, n);
        let mut pts = Vec::with_capacity(self.0.len());
        for link in &self.0 {
            match link {
                &Link::Move(t, r, s) => {
                    let inv = r.inverse();
                    x = (inv * (x - t)) / s;
                    n = (s * (inv * n)).normalize_or(n);
                }
                Link::Warp(w) => {
                    // A swollen spot reads the file back along the surface's
                    // normal by the swell, where it was pushed out from (the
                    // nearest point alone flips between the sides of a groove
                    // a swell fills, giving a ragged paint edge).
                    let swell = if w.swells() { w.swell(x) } else { 0.0 };
                    (x, n) = w.back_normal(x, n);
                    x -= n * swell;
                }
            }
            pts.push(x);
        }
        (x, n, pts)
    }

    /// A normal in the shape's frame turned back out to the world (`pts`
    /// from `map`).
    fn normal_out(&self, pts: &[Vec3], n: Vec3) -> Vec3 {
        let mut n = n;
        for (link, q) in self.0.iter().zip(pts).rev() {
            n = match link {
                &Link::Move(_, r, s) => (r * (n / s)).normalize_or(n),
                Link::Warp(w) => w.normal_out(*q, n),
            };
        }
        n
    }
}

/// Finds every `picture` node, inner ones first (later paints go on top),
/// with the transforms above it.
fn walk(s: &Sdf, chain: &mut Chain, out: &mut Vec<(Chain, Sdf, Arc<PictureSet>)>) {
    match s {
        Sdf::Transform { t, rot, s: sc, child, .. } => {
            chain.push(Link::Move(*t, *rot, *sc));
            walk(child, chain, out);
            chain.pop();
        }
        // A warp moves the picture's shape and its look with it.
        Sdf::Warp { warp, child } => {
            chain.push(Link::Warp(warp.clone()));
            walk(child, chain, out);
            chain.pop();
        }
        Sdf::Picture { base, set } => {
            walk(base, chain, out);
            out.push((chain.clone(), (**base).clone(), set.clone()));
        }
        // Copies (mirror, repeat) and bent space: the picture stays on the
        // original, placed as it is before the copying or bending.
        Sdf::Named { child, .. }
        | Sdf::Mirror { child, .. }
        | Sdf::Repeat { child, .. }
        | Sdf::RadialRepeat { child, .. }
        | Sdf::Slice { child, .. }
        | Sdf::Twist { child, .. }
        | Sdf::Bend { child, .. }
        | Sdf::Lift { child, .. }
        | Sdf::Round { child, .. }
        | Sdf::Shell { child, .. }
        | Sdf::Displace { child, .. }
        | Sdf::Band { child, .. } => walk(child, chain, out),
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().for_each(|c| walk(c, chain, out)),
        Sdf::Subtract { base, .. } | Sdf::Paint { base, .. } => walk(base, chain, out),
        Sdf::Empty | Sdf::Prim { .. } => {}
    }
}

/// Whether a shape tree has any pictures thrown from projectors (a mesh
/// file's own look rides on its shape, wherever that is placed).
pub fn has_pictures(s: &Sdf) -> bool {
    let mut out = Vec::new();
    walk(s, &mut Vec::new(), &mut out);
    out.iter().any(|(_, _, set)| set.source.is_none())
}

struct Placed {
    views: Vec<Projector>,
    /// The painted shape, in the world: only its surface gets the picture.
    base: Tape,
    region: Option<Tape>,
    material: Option<u32>,
    fade: f32,
    opacity: f32,
    roughness: Option<f32>,
    metallic: Option<f32>,
    /// A mesh file's own look (see `PictureSet::source`), and where its shape
    /// sits: world to the shape's frame, its scale, and the color and
    /// material its surface has where nothing is painted over it.
    source: Option<(Arc<crate::source::MeshSource>, ToShape, f32, (Vec3, u32))>,
    /// For a file's look: which surface is the file's (the object's shape in
    /// the world), the hand-over width, and where the look is off (world).
    owner: Option<(Own, f32, Option<(Tape, f32)>)>,
}

/// Every picture in a scene, placed in the world, with the scene itself to
/// tell what hides what from each projector.
pub struct Pictures {
    list: Vec<Placed>,
    occluder: crate::bake::Near,
    bounds: Aabb,
    /// Half the scene's diagonal.
    scale: f32,
    lip: f32,
}

impl std::fmt::Debug for Pictures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pictures({})", self.list.len())
    }
}

impl Pictures {
    /// `roots`: each object's own shape and where it sits in the world.
    /// None when there are no pictures.
    pub fn collect<'a>(roots: impl IntoIterator<Item = (Mat4, &'a Sdf)>) -> Option<Pictures> {
        let mut found = Vec::new();
        let mut world = Vec::new();
        // Each picture's object (its index in `world`).
        let mut root_of = Vec::new();
        for (m, s) in roots {
            let (sc, rot, t) = m.to_scale_rotation_translation();
            let mut chain = vec![Link::Move(t, rot, sc)];
            walk(s, &mut chain, &mut found);
            root_of.resize(found.len(), world.len());
            world.push(wrap(&chain, s.clone(), true));
        }
        if found.is_empty() {
            return None;
        }
        let world_all = Sdf::Union { children: world.clone(), k: 0.0 };
        let bounds = crate::bounds::bounds(&world_all);
        let bounds = if bounds.is_empty() || !bounds.min.is_finite() || !bounds.max.is_finite() { crate::bounds::tight_bounds(&world_all, crate::TIGHT_BOUNDS_DEPTH) } else { bounds };
        let scale = (bounds.size().length() * 0.5).max(1e-6);
        let lip = crate::bounds::lipschitz(&world_all).clamp(1.0, 50.0);
        let region = bounds.expand(scale * 0.05);
        let occluder = crate::bake::Near::new(Tape::compile(&world_all), region, scale / 24.0, scale * 0.02);
        let list = found
            .into_iter()
            .zip(root_of)
            .map(|((chain, base, set), root)| {
                let m = matrix(&chain);
                let owner = set.source.as_ref().map(|_| {
                    let off = set.off.as_ref().map(|(r, f)| (Tape::compile(&wrap(&chain, r.clone(), false)), *f));
                    (Own::build(&world[root], &set), set.blend, off)
                });
                Placed {
                    views: if set.world { set.views.clone() } else { set.views.iter().map(|v| v.moved(m)).collect() },
                    base: Tape::compile(&wrap(&chain, base, true)),
                    region: set.region.as_ref().map(|r| Tape::compile(&wrap(&chain, r.clone(), false))),
                    material: set.material,
                    fade: set.fade,
                    opacity: set.opacity,
                    roughness: set.roughness,
                    metallic: set.metallic,
                    source: set.source.as_ref().map(|s| {
                        let lin = Mat3::from_mat4(m);
                        (s.clone(), ToShape(chain.clone()), lin.determinant().abs().cbrt().max(1e-12), set.own)
                    }),
                    owner,
                }
            })
            .collect();
        Some(Pictures { list, occluder, bounds, scale, lip })
    }

    /// One per thread.
    pub fn probe(&self) -> PictureProbe<'_> {
        PictureProbe {
            pics: self,
            base: self.list.iter().map(|p| Evaluator::new(&p.base)).collect(),
            region: self.list.iter().map(|p| p.region.as_ref().map(Evaluator::new)).collect(),
            off: self.list.iter().map(|p| p.owner.as_ref().and_then(|o| o.2.as_ref()).map(|(t, _)| Evaluator::new(t))).collect(),
            occ: self.occluder.probe(),
            seen: Vec::new(),
        }
    }
}

pub struct PictureProbe<'a> {
    pics: &'a Pictures,
    base: Vec<Evaluator<'a>>,
    region: Vec<Option<Evaluator<'a>>>,
    off: Vec<Option<Evaluator<'a>>>,
    occ: crate::bake::NearProbe<'a>,
    seen: Vec<(Vec3, f32, f32)>,
}

impl PictureProbe<'_> {
    /// The surface's look `f` with the pictures laid over it, at the world
    /// point `p` on the surface facing `n` (outward), of material `m`; `foot`:
    /// how wide the spot is, in meters.
    pub fn apply(&mut self, p: Vec3, n: Vec3, m: u32, foot: f32, f: Finish) -> Finish {
        let mut shade = n;
        self.apply_shaded(p, n, m, None, foot, f, &mut shade)
    }

    /// `apply`, with the spot's own color `c` (the shape's, before patterns:
    /// a mesh file's look gives way where paint changed it; None: not known).
    /// `shade`: the direction the surface shades with (world), which a mesh
    /// file's look turns to its own (its bumps and normal map).
    #[allow(clippy::too_many_arguments)]
    pub fn apply_shaded(&mut self, p: Vec3, n: Vec3, m: u32, c: Option<Vec3>, foot: f32, f: Finish, shade: &mut Vec3) -> Finish {
        let pics = self.pics;
        let mut f = f;
        // Within this of a shape's surface counts as on it.
        let tol = foot.max(pics.scale * 2e-4) * 2.0;
        for (i, pl) in pics.list.iter().enumerate() {
            if let Some((src, to_shape, scale, (own_c, own_m))) = &pl.source {
                // Painted over with another material: the paint shows.
                if m != *own_m {
                    continue;
                }
                // Painted another color: fading as the paint takes over.
                let painted = c.map_or(1.0, |c| 1.0 - ((c - *own_c).abs().max_element() / 0.15).clamp(0.0, 1.0));
                if painted <= 0.0 {
                    continue;
                }
                // Only on the surface the file makes: not on a part blended
                // on or the walls of a cut, however near the file's surface
                // they lie (handing over softly where the two meet).
                let Some((owner, blend, off)) = &pl.owner else { continue };
                let (d, own) = owner.eval(p, *blend);
                let on = (2.0 - d.abs() / tol).clamp(0.0, 1.0);
                let mut k = on * painted * own;
                if let (Some((_, fade)), Some(ev)) = (off, self.off[i].as_mut()) {
                    if k > 0.0 {
                        let r = ev.eval(p);
                        k *= if *fade > 0.0 { (r / fade).clamp(0.0, 1.0) } else if r > 0.0 { 1.0 } else { 0.0 };
                    }
                }
                if k <= 0.0 {
                    continue;
                }
                // Through the moves and warps above the file: a warped
                // spot reads the file where it came from.
                let (q, nl, steps) = to_shape.map(p, n);
                let l = src.look(q, nl, foot / scale);
                f.color = f.color.lerp(l.color, k);
                f.roughness += (l.roughness - f.roughness) * k;
                f.metallic += (l.metallic - f.metallic) * k;
                // Back to the world: normals turn by the inverse transpose.
                let wn = to_shape.normal_out(&steps, l.normal).normalize_or(*shade);
                *shade = shade.lerp(wn, k).normalize_or(*shade);
                continue;
            }
            if pl.material.is_some_and(|mm| mm != m) {
                continue;
            }
            let d = self.base[i].eval(p);
            if d > tol * 2.0 {
                continue;
            }
            // Fading out just off the shape (a smooth join to another part).
            let on = (2.0 - d / tol).clamp(0.0, 1.0);
            if let Some(r) = self.region[i].as_mut() {
                if r.eval(p) > tol {
                    continue;
                }
            }
            self.seen.clear();
            for v in &pl.views {
                let Some(h) = v.project(p) else { continue };
                let cos = n.dot(h.to);
                if facing(cos, pl.fade) <= 0.0 {
                    continue;
                }
                let s = v.image.sample(h.uv, foot / h.pixel);
                if s.w < 1e-3 {
                    continue;
                }
                if !self.visible(p, n, h.to, h.dist) {
                    continue;
                }
                self.seen.push((s.truncate() / s.w, s.w, cos));
            }
            if let Some((c, cover)) = blend(&self.seen, pl.fade) {
                let k = cover * pl.opacity * on;
                f.color = f.color.lerp(c, k);
                if let Some(r) = pl.roughness {
                    f.roughness += (r - f.roughness) * k;
                }
                if let Some(mm) = pl.metallic {
                    f.metallic += (mm - f.metallic) * k;
                }
            }
        }
        f
    }

    /// Whether nothing stands between `p` and the projector, `dist` away along `to`.
    fn visible(&mut self, p: Vec3, n: Vec3, to: Vec3, dist: f32) -> bool {
        let pics = self.pics;
        let s = pics.scale;
        let start = p + n * (s * 2e-3) + to * (s * 1e-3);
        // Past the scene's box nothing can be in the way.
        let far = match ray_exit(start, to, &pics.bounds) {
            Some(t) => t.min(dist),
            None => return true,
        };
        let eps = s * 4e-4;
        let mut t = 0.0;
        for _ in 0..160 {
            if t >= far {
                return true;
            }
            let d = self.occ.eval(start + to * t);
            if d < eps {
                return false;
            }
            t += (d * 0.9 / pics.lip).max(eps * 0.5);
        }
        true
    }
}

/// How far along the ray it leaves the box (None: it never meets it).
fn ray_exit(ro: Vec3, rd: Vec3, b: &Aabb) -> Option<f32> {
    let inv = rd.recip();
    let t0 = (b.min - ro) * inv;
    let t1 = (b.max - ro) * inv;
    let near = t0.min(t1).max_element().max(0.0);
    let far = t0.max(t1).min_element();
    (near <= far).then_some(far)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: usize, h: usize, f: impl Fn(usize, usize) -> Vec4) -> Arc<Image> {
        Arc::new(Image::from_linear(w, h, (0..w * h).map(|i| f(i % w, i / w)).collect()))
    }

    #[test]
    fn base64_round_trip() {
        for n in 0..10 {
            let b: Vec<u8> = (0..n as u8).map(|i| i.wrapping_mul(37)).collect();
            assert_eq!(base64_decode(&base64_encode(&b)).unwrap(), b);
        }
        assert_eq!(base64_encode(b"Man"), "TWFu");
    }

    #[test]
    fn straight_projection_maps_corners_and_center() {
        let img = flat(4, 2, |_, _| Vec4::ONE);
        // From the front, 2 m wide; height from the picture: 1 m.
        let p = Projector::new(img, Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, None, 2.0, None, false).unwrap();
        let c = p.project(Vec3::ZERO).unwrap();
        assert!((c.uv - Vec2::splat(0.5)).length() < 1e-5);
        assert!((c.to - Vec3::Z).length() < 1e-5 && (c.dist - 5.0).abs() < 1e-4);
        // Top left of the picture is -x (the projector's left), +y.
        let tl = p.project(Vec3::new(-0.99, 0.49, 0.3)).unwrap();
        assert!(tl.uv.x < 0.01 && tl.uv.y < 0.02, "{:?}", tl.uv);
        assert!(p.project(Vec3::new(1.1, 0.0, 0.0)).is_none());
        assert!(p.project(Vec3::new(0.0, 0.6, 0.0)).is_none());
        // Behind the projector: nothing.
        assert!(p.project(Vec3::new(0.0, 0.0, 6.0)).is_none());
        assert!((c.pixel - 0.5).abs() < 1e-5);
    }

    #[test]
    fn perspective_spreads_with_distance() {
        let img = flat(2, 2, |_, _| Vec4::ONE);
        let p = Projector::new(img, Vec3::new(0.0, 0.0, 2.0), Vec3::ZERO, None, 1.0, None, true).unwrap();
        // 1 m wide at 2 m away: 2 m wide at 4 m away.
        assert!((p.project(Vec3::new(0.49, 0.0, 0.0)).unwrap().uv.x - 0.99).abs() < 1e-3);
        assert!((p.project(Vec3::new(0.98, 0.0, -2.0)).unwrap().uv.x - 0.99).abs() < 1e-3);
        assert!(p.project(Vec3::new(0.6, 0.0, 0.0)).is_none());
        let to = p.project(Vec3::new(0.4, 0.0, 0.0)).unwrap().to;
        assert!((to - (Vec3::new(0.0, 0.0, 2.0) - Vec3::new(0.4, 0.0, 0.0)).normalize()).length() < 1e-5);
    }

    #[test]
    fn moved_projector_follows_the_shape() {
        let img = flat(2, 2, |_, _| Vec4::ONE);
        let p = Projector::new(img, Vec3::new(0.0, 0.0, 1.0), Vec3::ZERO, None, 1.0, None, false).unwrap();
        // Turned 90° around Y and scaled 2x, then moved: now looks along -X from x = 2 + 3.
        let m = Mat4::from_scale_rotation_translation(Vec3::splat(2.0), Quat::from_rotation_y(90f32.to_radians()), Vec3::new(3.0, 0.0, 0.0));
        let q = p.moved(m);
        assert!((q.origin - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-4);
        assert!((q.fwd - Vec3::NEG_X).length() < 1e-4);
        assert!((q.half.x - 1.0).abs() < 1e-4);
        assert!(q.project(Vec3::new(3.0, 0.0, 0.9)).is_some() && q.project(Vec3::new(3.0, 0.0, 1.1)).is_none());
    }

    #[test]
    fn facing_fades_and_rejects_the_back() {
        assert_eq!(facing(1.0, 80.0), 1.0);
        assert_eq!(facing(-0.5, 80.0), 0.0);
        assert_eq!(facing(0.0, 80.0), 0.0);
        assert_eq!(facing(80f32.to_radians().cos(), 80.0), 0.0);
        let mid = facing(70f32.to_radians().cos(), 80.0);
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        // Gets stronger the squarer it faces.
        let mut last = 0.0;
        for a in (0..=80).rev().step_by(5) {
            let f = facing((a as f32).to_radians().cos(), 80.0);
            assert!(f >= last);
            last = f;
        }
    }

    #[test]
    fn blending_prefers_the_squarest_view_and_has_no_jump() {
        let (red, blue) = (Vec3::X, Vec3::Z);
        // Seen squarely by red, at 60° by blue: nearly all red.
        let (c, cover) = blend(&[(red, 1.0, 1.0), (blue, 1.0, 0.5)], 85.0).unwrap();
        assert!(c.x > 0.9 && cover == 1.0, "{c:?}");
        // Halfway between two views at 45° each: half and half.
        let h = 45f32.to_radians().cos();
        let (c, _) = blend(&[(red, 1.0, h), (blue, 1.0, h)], 85.0).unwrap();
        assert!((c.x - 0.5).abs() < 1e-5 && (c.z - 0.5).abs() < 1e-5);
        // Turning from one view to the other changes the mix smoothly.
        let mut last = 1.0;
        for a in 0..=90 {
            let t = (a as f32).to_radians();
            let (c, _) = blend(&[(red, 1.0, t.cos()), (blue, 1.0, t.sin())], 85.0).unwrap();
            assert!(c.x <= last + 1e-6 && last - c.x < 0.08, "a jump at {a}°: {} -> {}", last, c.x);
            last = c.x;
        }
        // A see-through pixel counts less.
        let (c, cover) = blend(&[(red, 0.1, 1.0), (blue, 1.0, 1.0)], 85.0).unwrap();
        assert!(c.z > 0.85 && cover == 1.0);
        assert!(blend(&[], 80.0).is_none());
    }

    #[test]
    fn image_reads_colors_and_averages_far_away() {
        // Left half red, right half blue.
        let img = flat(8, 8, |x, _| if x < 4 { Vec4::new(1.0, 0.0, 0.0, 1.0) } else { Vec4::new(0.0, 0.0, 1.0, 1.0) });
        assert!(img.sample(Vec2::new(0.1, 0.5), 1.0).x > 0.99);
        assert!(img.sample(Vec2::new(0.9, 0.5), 1.0).z > 0.99);
        // A spot covering the whole picture sees the average.
        let avg = img.sample(Vec2::new(0.1, 0.5), 8.0);
        assert!((avg.x - 0.5).abs() < 0.01 && (avg.z - 0.5).abs() < 0.01, "{avg:?}");
    }
}
