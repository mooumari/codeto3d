//! Preview renderer: a labeled grid of views, meant for humans and AI agents
//! to check a model. It either sphere-traces the SDF directly (the exact
//! shape) or rasterizes the exported meshes (what a game engine will get),
//! optionally with a wireframe.

use glam::{Vec2, Vec3, Vec4};

use crate::bounds::Aabb;
use crate::color::linear_to_srgb;
use crate::font::draw_text;
use crate::light;
use crate::par::par_map;
use crate::sdf::Sdf;
use crate::tape::{Evaluator, Tape};
use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
    Iso,
    /// Any angle, written `yaw:pitch` or `yaw:pitch:fov` in degrees. Yaw turns the
    /// camera around the model from the front (90 is the right side), pitch raises
    /// it (90 looks straight down), fov is the lens angle (0: no perspective).
    Angle { yaw: f32, pitch: f32, fov: f32 },
}

impl View {
    pub fn parse(s: &str) -> Result<View> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "front" => View::Front,
            "back" => View::Back,
            "left" => View::Left,
            "right" => View::Right,
            "top" => View::Top,
            "bottom" => View::Bottom,
            "iso" | "perspective" | "3d" => View::Iso,
            other if other.contains(':') => {
                let bad = || Error(format!("bad view {other:?}: write yaw:pitch or yaw:pitch:fov in degrees, like 30:15 or 30:15:40 (or a side and a pitch, like back:30)"));
                // A side's name stands for its yaw: back:30 is 180:30.
                let yaw_of = |x: &str| match x.trim() {
                    "front" => Some(0.0),
                    "right" => Some(90.0),
                    "back" => Some(180.0),
                    "left" => Some(-90.0),
                    _ => None,
                };
                let n: Vec<f32> = other
                    .split(':')
                    .enumerate()
                    .map(|(i, x)| match (i, yaw_of(x)) {
                        (0, Some(y)) => Ok(y),
                        _ => x.trim().parse::<f32>().map_err(|_| bad()),
                    })
                    .collect::<Result<_>>()?;
                if !(2..=3).contains(&n.len()) || n.iter().any(|v| !v.is_finite()) {
                    return Err(bad());
                }
                let fov = n.get(2).copied().unwrap_or(35.0);
                if !(0.0..=120.0).contains(&fov) {
                    return Err(Error(format!("view {other:?}: fov must be 0 to 120 degrees (0 means no perspective)")));
                }
                View::Angle { yaw: n[0], pitch: n[1].clamp(-90.0, 90.0), fov }
            }
            other => {
                return Err(Error(format!(
                    "unknown view {other:?} (use front, back, left, right, top, bottom, iso, or yaw:pitch[:fov] like 30:15)"
                )))
            }
        })
    }

    /// The view as written for `--view` (an angle as yaw:pitch:fov).
    pub fn spec(self) -> String {
        match self {
            View::Front => "front".into(),
            View::Back => "back".into(),
            View::Left => "left".into(),
            View::Right => "right".into(),
            View::Top => "top".into(),
            View::Bottom => "bottom".into(),
            View::Iso => "iso".into(),
            View::Angle { yaw, pitch, fov } => {
                let r = |v: f32| (v * 10.0).round() / 10.0;
                format!("{}:{}:{}", r(yaw), r(pitch), r(fov))
            }
        }
    }

    pub fn parse_list(s: &str) -> Result<Vec<View>> {
        s.split(',').filter(|x| !x.trim().is_empty()).map(View::parse).collect()
    }

    fn label(self) -> String {
        match self {
            View::Front => "FRONT".into(),
            View::Back => "BACK".into(),
            View::Left => "LEFT".into(),
            View::Right => "RIGHT".into(),
            View::Top => "TOP".into(),
            View::Bottom => "BOTTOM".into(),
            View::Iso => "ISO".into(),
            View::Angle { yaw, pitch, .. } => format!("YAW {yaw} PITCH {pitch}"),
        }
    }

    /// (forward direction, up vector, lens angle in degrees: 0 for none)
    fn camera(self) -> (Vec3, Vec3, f32) {
        match self {
            View::Front => (Vec3::NEG_Z, Vec3::Y, 0.0),
            View::Back => (Vec3::Z, Vec3::Y, 0.0),
            View::Right => (Vec3::NEG_X, Vec3::Y, 0.0),
            View::Left => (Vec3::X, Vec3::Y, 0.0),
            View::Top => (Vec3::NEG_Y, Vec3::NEG_Z, 0.0),
            View::Bottom => (Vec3::Y, Vec3::Z, 0.0),
            View::Iso => (-Vec3::new(1.0, 0.75, 1.4).normalize(), Vec3::Y, 35.0),
            View::Angle { yaw, pitch, fov } => {
                let (y, p) = (yaw.to_radians(), pitch.to_radians());
                let fwd = -Vec3::new(y.sin() * p.cos(), p.sin(), y.cos() * p.cos());
                // Straight down or up, "up" on screen is the model's back or front.
                let up = if p.cos() < 1e-3 { Vec3::new(-y.sin(), 0.0, -y.cos()) * p.signum() } else { Vec3::Y };
                (fwd.normalize(), up, fov)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Source {
    /// The exact shape, straight from the math.
    #[default]
    Field,
    /// The exported triangle meshes.
    Mesh,
    /// The exported meshes with their triangle edges drawn.
    Wireframe,
    /// The exported meshes colored by skin weights: one color per bone, mixed by
    /// weight. Objects without a skeleton are gray.
    Weights,
    /// The .glb file exactly as exported, read back: baked pictures included.
    Glb,
}

impl Source {
    pub fn parse(s: &str) -> Result<Source> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "field" | "sdf" | "exact" => Source::Field,
            "mesh" => Source::Mesh,
            "wire" | "wireframe" => Source::Wireframe,
            "weights" => Source::Weights,
            "glb" | "file" | "export" => Source::Glb,
            other => return Err(Error(format!("unknown render source {other:?} (use field, mesh, wireframe, weights, glb)"))),
        })
    }
}

#[derive(Clone, Debug)]
pub struct RenderOptions {
    /// Pixel size of each view tile.
    pub size: u32,
    pub views: Vec<View>,
    pub source: Source,
    /// A named skeleton pose to show (renders the mesh, deformed).
    pub pose: Option<String>,
    /// Draw bones on top (renders the mesh). The weights source always draws them.
    pub bones: bool,
    /// Show only this object (by name or path) and its children, framed to fit.
    pub focus: Option<String>,
    /// Zoom to this named part (every part with that name), still drawing what is around it.
    pub part: Option<String>,
    /// Write each view's name in its corner.
    pub labels: bool,
    /// Glowing parts spread a soft halo (off for `compare`, which needs the
    /// model's true outline).
    pub bloom: bool,
    /// Show only this material layer's mask ("wear", "dirt" or a layer's name).
    pub layer: Option<String>,
    /// With a zoom: leave out what is in front of the zoomed spot (a cut
    /// across the view just before it), so a close-up of a wall is not hidden
    /// by the truck parked in front of it. What is cut away casts no shadow.
    pub clip: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            size: 384,
            views: vec![View::Front, View::Right, View::Top, View::Iso],
            source: Source::Field,
            pose: None,
            bones: false,
            focus: None,
            part: None,
            labels: true,
            bloom: true,
            layer: None,
            clip: false,
        }
    }
}

/// Triangles in world space, ready to rasterize.
#[derive(Default)]
pub struct WorldMesh {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// Linear RGB.
    pub colors: Vec<Vec3>,
    /// Linear RGB light each vertex gives off (emissive materials), added on top
    /// of the lighting. Empty when nothing glows.
    pub glow: Vec<Vec3>,
    /// Opacity of each vertex's material (1 solid). Empty when all are solid.
    pub alpha: Vec<f32>,
    /// Metalness and roughness of each vertex's material. Empty: plain (0, 0.6).
    pub metallic: Vec<f32>,
    pub roughness: Vec<f32>,
    pub indices: Vec<u32>,
    /// Bones to draw on top: (head, tail, linear RGB color), in world space.
    pub bones: Vec<(Vec3, Vec3, Vec3)>,
    /// Names and colors listed under the picture (the weights view's bones).
    pub legend: Vec<(String, Vec3)>,
    /// Texture coordinates and tangents (xyz, w = handedness) of each vertex.
    /// Empty when nothing has pictures.
    pub uvs: Vec<Vec2>,
    pub tangents: Vec<Vec4>,
    /// Each triangle's pictures (an index into `textures`; u32::MAX none).
    /// Empty when nothing has pictures.
    pub tri_tex: Vec<u32>,
    pub textures: Vec<TexSet>,
    /// Each triangle's varnish, sheen, see-through, shine and subsurface
    /// settings (an index into `optics`). Empty when every triangle is plain.
    pub tri_optics: Vec<u32>,
    pub optics: Vec<crate::material::Optics>,
    /// Strands (hair, fur, grass) to draw over the triangles.
    pub strands: Vec<StrandSet>,
}

/// Strands to draw, in world space (see `strand_draw`).
#[derive(Clone, Debug, Default)]
pub struct StrandSet {
    /// Points per strand.
    pub per: usize,
    /// Every strand's points, one strand after another, root first.
    pub points: Vec<Vec3>,
    /// Width at each point (meters).
    pub widths: Vec<f32>,
    /// Each strand's root direction (out of the body); may be empty.
    pub normals: Vec<Vec3>,
    /// Linear RGB.
    pub color: Vec3,
    pub roughness: f32,
    pub hair: crate::material::HairLook,
}

impl StrandSet {
    pub fn count(&self) -> usize {
        if self.per == 0 { 0 } else { self.points.len() / self.per }
    }

    /// Made strands placed in the world by `m`, in material `mats`' look.
    pub fn placed(s: &crate::strands::Strands, m: glam::Mat4, mats: &crate::material::Materials) -> StrandSet {
        let info = &mats.list[s.material as usize];
        let scale = (m.x_axis.truncate().length() + m.y_axis.truncate().length() + m.z_axis.truncate().length()) / 3.0;
        let nm = m.inverse().transpose();
        StrandSet {
            per: s.per,
            points: s.points.iter().map(|&p| m.transform_point3(p)).collect(),
            widths: s.widths.iter().map(|&w| w * scale).collect(),
            normals: s.root_normals.iter().map(|&n| nm.transform_vector3(n).normalize_or(Vec3::Y)).collect(),
            color: info.color.unwrap_or(Vec3::splat(0.5)),
            roughness: info.roughness,
            hair: info.hair,
        }
    }

    pub fn bounds(&self) -> Aabb {
        Aabb::from_points(self.points.iter().copied())
    }
}

/// The box around all strands.
fn strands_bounds(sets: &[StrandSet]) -> Aabb {
    sets.iter().fold(Aabb::EMPTY, |b, s| b.union(&s.bounds()))
}

impl WorldMesh {
    /// The index of `o` in `optics`, added if new.
    pub fn optics_index(&mut self, o: crate::material::Optics) -> u32 {
        match self.optics.iter().position(|x| *x == o) {
            Some(i) => i as u32,
            None => {
                self.optics.push(o);
                (self.optics.len() - 1) as u32
            }
        }
    }

    /// Ends filling: drops the optics lists when every triangle is plain.
    pub fn trim_optics(&mut self) {
        if self.optics.iter().all(|o| o.is_plain()) {
            self.optics.clear();
            self.tri_optics.clear();
        }
    }

    fn tri_optic(&self, t: usize) -> Option<&crate::material::Optics> {
        self.tri_optics.get(t).and_then(|&i| self.optics.get(i as usize))
    }
}

/// One material's baked pictures, decoded.
pub struct TexSet {
    /// Base color, linear RGB.
    base: Option<Tex>,
    /// Roughness (G) and metalness (B), as in glTF.
    rough_metal: Option<Tex>,
    /// Tangent-space normal, -1..1.
    normal: Option<Tex>,
    /// How solid, 0..1 (in all three channels), for see-through materials.
    alpha: Option<Tex>,
    /// How open to the room's light (red), and how strongly that counts.
    occlusion: Option<(Tex, f32)>,
}

/// How much finer than one screen pixel the color pictures are read (see
/// the mesh raster): half a mipmap level.
const BASE_SHARPEN: f32 = 0.7071;

/// A picture and its smaller copies (mipmaps), each half the size of the one
/// before, every pixel the average of four: what a viewer reads when one
/// screen pixel covers many of the picture's pixels (three.js and Blender do
/// so too; reading the full picture there picks pixels at random: speckle).
struct Tex {
    levels: Vec<Level>,
}

struct Level {
    w: usize,
    h: usize,
    px: Vec<Vec3>,
}

impl Level {
    /// Bilinear, wrapping (glTF's default sampler).
    fn at(&self, uv: Vec2) -> Vec3 {
        let x = uv.x * self.w as f32 - 0.5;
        let y = uv.y * self.h as f32 - 0.5;
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let get = |i: f32, j: f32| {
            let i = (i as i64).rem_euclid(self.w as i64) as usize;
            let j = (j as i64).rem_euclid(self.h as i64) as usize;
            self.px[j * self.w + i]
        };
        let top = get(x0, y0).lerp(get(x0 + 1.0, y0), fx);
        let bot = get(x0, y0 + 1.0).lerp(get(x0 + 1.0, y0 + 1.0), fx);
        top.lerp(bot, fy)
    }

    fn half(&self) -> Level {
        let (w, h) = ((self.w / 2).max(1), (self.h / 2).max(1));
        let get = |i: usize, j: usize| self.px[j.min(self.h - 1) * self.w + i.min(self.w - 1)];
        let px = (0..w * h)
            .map(|k| {
                let (i, j) = (k % w * 2, k / w * 2);
                (get(i, j) + get(i + 1, j) + get(i, j + 1) + get(i + 1, j + 1)) * 0.25
            })
            .collect();
        Level { w, h, px }
    }
}

impl Tex {
    fn new((w, h, rgb): (u32, u32, Vec<u8>), f: impl Fn(f32) -> f32) -> Tex {
        let px = rgb.chunks_exact(3).map(|p| Vec3::new(f(p[0] as f32 / 255.0), f(p[1] as f32 / 255.0), f(p[2] as f32 / 255.0))).collect();
        let mut levels = vec![Level { w: w as usize, h: h as usize, px }];
        while levels.last().is_some_and(|l| l.w > 1 || l.h > 1) {
            let next = levels.last().unwrap().half();
            levels.push(next);
        }
        Tex { levels }
    }

    /// Read at `uv`, where one screen pixel is `step` wide in uv units:
    /// between the two copies whose pixels are about that wide (trilinear).
    fn at(&self, uv: Vec2, step: f32) -> Vec3 {
        let top = &self.levels[0];
        let lod = (step * top.w.max(top.h) as f32).max(1e-6).log2().clamp(0.0, (self.levels.len() - 1) as f32);
        let i = lod.floor() as usize;
        let a = self.levels[i].at(uv);
        match self.levels.get(i + 1) {
            Some(next) if lod > i as f32 => a.lerp(next.at(uv), lod - i as f32),
            _ => a,
        }
    }
}

impl TexSet {
    pub fn new(base: Option<(u32, u32, Vec<u8>)>, rough_metal: Option<(u32, u32, Vec<u8>)>, normal: Option<(u32, u32, Vec<u8>)>) -> TexSet {
        let srgb = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        TexSet {
            base: base.map(|t| Tex::new(t, srgb)),
            rough_metal: rough_metal.map(|t| Tex::new(t, |c| c)),
            normal: normal.map(|t| Tex::new(t, |c| c * 2.0 - 1.0)),
            alpha: None,
            occlusion: None,
        }
    }

    /// With an occlusion picture (glTF's: red, 1 open) and its strength.
    pub fn with_occlusion(self, occlusion: Option<((u32, u32, Vec<u8>), f32)>) -> TexSet {
        TexSet { occlusion: occlusion.map(|(t, k)| (Tex::new(t, |c| c), k)), ..self }
    }

    /// With how solid each pixel is: `(w, h, one byte per pixel)`.
    pub fn with_alpha(self, alpha: Option<(u32, u32, Vec<u8>)>) -> TexSet {
        let alpha = alpha.map(|(w, h, a)| Tex::new((w, h, a.iter().flat_map(|&v| [v, v, v]).collect()), |c| c));
        TexSet { alpha, ..self }
    }

    pub fn has_alpha(&self) -> bool {
        self.alpha.is_some()
    }
}

pub(crate) struct Cam {
    pub(crate) origin: Vec3,
    pub(crate) fwd: Vec3,
    pub(crate) right: Vec3,
    pub(crate) up: Vec3,
    pub(crate) half: f32,
    pub(crate) ortho: bool,
    pub(crate) tan: f32,
    t_max: f32,
    /// One pixel's width in the picture's -1..1 units.
    px: f32,
}

impl Cam {
    /// Frames `b`; `outer` (holding `b`) is everything there is to see, so rays
    /// reach past `b` to what lies behind it.
    fn new(view: View, b: &Aabb, outer: &Aabb) -> Cam {
        let (fwd, up0, fov_deg) = view.camera();
        let ortho = fov_deg <= 0.0;
        let right = fwd.cross(up0).normalize();
        let up = right.cross(fwd).normalize();
        let center = b.center();
        let radius = (b.size().length() * 0.5).max(1e-9);
        // How far the rest of the scene reaches from the framed center.
        let reach = (outer.size().length() * 0.5 + outer.center().distance(center)).max(radius);
        // Zoomed in (on a part, a spot or a box): fit the box's corners as
        // they land in the picture, not a ball around the box. A ball around
        // a flat box seen at a slant left a third of the picture empty.
        let zoomed = b.min != outer.min || b.max != outer.max;
        if zoomed {
            return Cam::fit_corners(fwd, up0, ortho, fov_deg, b, &b.corners(), reach, radius);
        }
        if ortho {
            // Every straight-on view uses the same zoom, so sizes compare across views.
            // A 10% margin per side keeps the edges clear of the view label.
            let half = (b.size().max_element() * 0.5).max(1e-9) * 1.2;
            // Start outside everything, so nothing in front is cut away.
            let dist = reach * 3.0;
            Cam { origin: center - fwd * dist, fwd, right, up, half, ortho, tan: 0.0, t_max: dist + reach * 2.0, px: 0.0 }
        } else {
            let fov = fov_deg.to_radians();
            let near = radius / (fov * 0.5).sin() * 1.06;
            // Zoomed in on a small part, a camera that close would sit inside the
            // things around it and show them cut open. Step back outside them and
            // narrow the lens, so the part fills the picture the same way.
            let dist = near.max(reach * 1.05);
            let tan = (radius * 1.06 / dist).asin().tan();
            Cam { origin: center - fwd * dist, fwd, right, up, half: 0.0, ortho, tan, t_max: dist + reach * 2.0, px: 0.0 }
        }
    }

    /// A camera looking about along `fwd` that fills the picture with the
    /// corners of `b` (with a small margin), standing outside everything
    /// (`reach` from the box's middle). In perspective it turns a little to
    /// center the corners, and its lens narrows to just hold them.
    #[allow(clippy::too_many_arguments)]
    fn fit_corners(fwd: Vec3, up0: Vec3, ortho: bool, fov_deg: f32, b: &Aabb, corners: &[Vec3], reach: f32, radius: f32) -> Cam {
        let center = b.center();
        let axes = |fwd: Vec3| {
            let right = fwd.cross(up0).normalize();
            (right, right.cross(fwd).normalize())
        };
        let (right, up) = axes(fwd);
        if ortho {
            let dist = reach * 3.0;
            let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
            for &c in corners {
                let q = Vec2::new((c - center).dot(right), (c - center).dot(up));
                lo = lo.min(q);
                hi = hi.max(q);
            }
            let mid = (lo + hi) * 0.5;
            let half = ((hi - lo) * 0.5).max_element().max(1e-9) * 1.1;
            let origin = center + right * mid.x + up * mid.y - fwd * dist;
            return Cam { origin, fwd, right, up, half, ortho, tan: 0.0, t_max: dist + reach * 2.0, px: 0.0 };
        }
        let fov = fov_deg.to_radians();
        let dist = (radius / (fov * 0.5).sin() * 1.06).max(reach * 1.05);
        let origin = center - fwd * dist;
        let (mut fwd, mut right, mut up) = (fwd, right, up);
        let mut tan = 0.0;
        for k in 0..6 {
            let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
            for &c in corners {
                let d = c - origin;
                let z = d.dot(fwd).max(1e-6);
                let q = Vec2::new(d.dot(right), d.dot(up)) / z;
                lo = lo.min(q);
                hi = hi.max(q);
            }
            let mid = (lo + hi) * 0.5;
            tan = lo.abs().max(hi.abs()).max_element() * 1.06;
            if k == 5 || mid.length() < 1e-4 * tan.max(1e-6) {
                break;
            }
            fwd = (fwd + right * mid.x + up * mid.y).normalize();
            (right, up) = axes(fwd);
        }
        Cam { origin, fwd, right, up, half: 0.0, ortho, tan: tan.max(1e-6), t_max: dist + reach * 2.0, px: 0.0 }
    }

    /// Frames the points `pts` (a posed mesh's) as they land in the picture,
    /// all of `b` (holding them) seen: a wide, flat pose (a dragon gliding with
    /// its wings up in a V) fills the picture, where a ball round its box left
    /// it half the picture.
    fn fit_points(view: View, b: &Aabb, pts: &[Vec3]) -> Cam {
        let (fwd, up0, fov_deg) = view.camera();
        let radius = (b.size().length() * 0.5).max(1e-9);
        Cam::fit_corners(fwd, up0, fov_deg <= 0.0, fov_deg, b, pts, radius, radius)
    }

    /// How wide one pixel is on a surface `t` away along the ray.
    fn footprint(&self, t: f32) -> f32 {
        if self.ortho {
            self.half * self.px
        } else {
            self.tan * t * self.px
        }
    }

    /// The camera's own directions, which the preview's light room follows.
    pub(crate) fn frame(&self) -> light::Frame {
        light::Frame { right: self.right, up: self.up, back: -self.fwd }
    }

    /// u, v in [-1, 1].
    fn ray(&self, u: f32, v: f32) -> (Vec3, Vec3) {
        if self.ortho {
            (self.origin + self.right * (u * self.half) + self.up * (v * self.half), self.fwd)
        } else {
            (self.origin, (self.fwd + self.right * (u * self.tan) + self.up * (v * self.tan)).normalize())
        }
    }
}

/// Entry and exit distances of a ray through a box, if it hits.
fn ray_box(ro: Vec3, rd: Vec3, b: &Aabb) -> Option<(f32, f32)> {
    let inv = rd.recip();
    let t0 = (b.min - ro) * inv;
    let t1 = (b.max - ro) * inv;
    let near = t0.min(t1).max_element().max(0.0);
    let far = t0.max(t1).min_element();
    (near <= far).then_some((near, far))
}

#[allow(clippy::too_many_arguments)]
/// `solid`: the scene without see-through materials, for shadows and
/// occlusion (glass does not darken what is behind it). `parts`: each object
/// alone, so wear, edges and other masks see the object hit, not its
/// neighbors (as baking does). The ray starts at `t_from` (past glass already
/// seen); the hit comes back with how far along the ray it is.
/// What a ray asks of a shape: the whole-shape evaluator, or a probe that
/// switches to a tape cut down to the part of space it is in (a scene of
/// thousands of parts is quick to trace that way).
trait Trace {
    fn eval(&mut self, p: Vec3) -> f32;
    fn normal(&mut self, p: Vec3, eps: f32) -> Vec3;
    fn sample(&mut self, p: Vec3) -> crate::sdf::Sample;
}

impl Trace for Evaluator<'_> {
    fn eval(&mut self, p: Vec3) -> f32 {
        Evaluator::eval(self, p)
    }
    fn normal(&mut self, p: Vec3, eps: f32) -> Vec3 {
        Evaluator::normal(self, p, eps)
    }
    fn sample(&mut self, p: Vec3) -> crate::sdf::Sample {
        Evaluator::sample(self, p)
    }
}

impl Trace for crate::mesh::Probe<'_> {
    fn eval(&mut self, p: Vec3) -> f32 {
        crate::mesh::Probe::eval(self, p)
    }
    fn normal(&mut self, p: Vec3, eps: f32) -> Vec3 {
        crate::mesh::Probe::normal(self, p, eps)
    }
    fn sample(&mut self, p: Vec3) -> crate::sdf::Sample {
        crate::mesh::Probe::sample(self, p)
    }
}

/// How much faster than true distance the field can change (its Lipschitz
/// bound), where: rays step by the field divided by it. One number for the
/// whole scene made every ray crawl when one part was strongly displaced or
/// bent, and rays near it ran out of steps (holes); each part's own bound
/// counts only near that part.
pub(crate) struct Lip {
    /// The largest anywhere.
    all: f32,
    /// Boxes where it is more than 1, with their bounds. Empty when there are
    /// too many to check per step: then `all` holds everywhere.
    regions: Vec<(Aabb, f32)>,
}

impl Lip {
    const MOST: f32 = 50.0;

    pub(crate) fn new(sdf: &Sdf) -> Lip {
        let mut regions: Vec<(Aabb, f32)> = crate::bounds::lipschitz_regions(sdf).into_iter().map(|(b, l)| (b, l.min(Self::MOST))).collect();
        let all = regions.iter().map(|r| r.1).fold(1.0, f32::max);
        if regions.len() > 256 {
            regions.clear();
        }
        Lip { all, regions }
    }

    /// The bound for a step from `p` of up to `reach`: the largest of the
    /// parts whose box the step could get into.
    fn at(&self, p: Vec3, reach: f32) -> f32 {
        if self.all <= 1.0 {
            return 1.0;
        }
        if self.regions.is_empty() {
            return self.all;
        }
        let reach2 = reach * reach;
        self.regions
            .iter()
            .filter(|(b, _)| {
                let gap = (b.min - p).max(p - b.max).max(Vec3::ZERO);
                gap.length_squared() < reach2
            })
            .map(|r| r.1)
            .fold(1.0, f32::max)
    }
}

/// Blocks of space with their own cut-down tapes for tracing `sdf` over `b`:
/// about this many cells across (16 to a block).
const TRACE_CELLS: f32 = 512.0;

fn trace_field(sdf: &Sdf, b: &Aabb) -> crate::mesh::Field {
    crate::mesh::field_with_air(sdf, b, (b.size().max_element() / TRACE_CELLS).max(1e-6))
}

/// The field a picture is traced through: blocks over the whole scene, and,
/// zoomed in on a small part of it, finer blocks around what is framed. There
/// every ray ends, and the scene's own blocks (a 500th of a whole street) held
/// whole bowls of noodles each: each step read all of them.
struct TraceField {
    coarse: crate::mesh::Field,
    fine: Option<(crate::mesh::Field, Aabb)>,
    /// Each object alone with its box, when the shape is a plain union of
    /// objects: for points outside the blocks (see `TraceProbe::eval`).
    objects: Vec<(Tape, Aabb)>,
    /// Each object alone, cut into blocks over its own box: wear, dirt and
    /// layers read the object hit (not its neighbors) a dozen times or more
    /// per pixel, and its whole tape each time made a close look at one
    /// object slower than a picture of the whole scene.
    own: Vec<crate::mesh::Field>,
}

/// Blocks of an object's own field: about this many cells across its box.
const OWN_CELLS: f32 = 128.0;

impl TraceField {
    /// `own`: also each object's own field (for the scene drawn; the scene
    /// without its glass, read for shadows, needs none).
    fn new(sdf: &Sdf, b: &Aabb, frame: &Aabb, own: bool) -> TraceField {
        let coarse = trace_field(sdf, b);
        let small = frame.size().max_element() * 3.0 < b.size().max_element();
        let fine = small.then(|| {
            let around = frame.expand(frame.size().max_element() * 0.5).intersect(b);
            (!around.is_empty()).then(|| (trace_field(sdf, &around), around))
        });
        let children: &[Sdf] = match sdf {
            Sdf::Union { children, k } if *k == 0.0 && children.len() > 1 => children,
            _ => &[],
        };
        let made = par_map(children, |c| {
            let b = crate::bounds::bounds(c);
            let own = if b.is_empty() || !own {
                // Unused (or nothing to cut): the whole tape everywhere.
                crate::mesh::bare_field(c, 1e6)
            } else {
                crate::mesh::field_with_air(c, &b, (b.size().max_element() / OWN_CELLS).max(1e-6))
            };
            ((Tape::compile(c), b), own)
        });
        let (objects, own) = made.into_iter().unzip();
        TraceField { coarse, fine: fine.flatten(), objects, own }
    }

    /// Each object's own field, with its box, to read from one thread.
    fn own_probes(&self) -> Vec<(crate::mesh::Probe<'_>, Aabb)> {
        self.own.iter().zip(&self.objects).map(|(f, (_, b))| (f.probe(), *b)).collect()
    }

    fn probe(&self) -> TraceProbe<'_> {
        TraceProbe {
            coarse: self.coarse.probe(),
            fine: self.fine.as_ref().map(|(f, b)| (f.probe(), *b)),
            objects: &self.objects,
            one: self.objects.first().map(|o| Evaluator::new(&o.0)),
            order: Vec::with_capacity(self.objects.len()),
        }
    }
}

struct TraceProbe<'a> {
    coarse: crate::mesh::Probe<'a>,
    fine: Option<(crate::mesh::Probe<'a>, Aabb)>,
    objects: &'a [(Tape, Aabb)],
    /// Reads one object's tape at a time.
    one: Option<Evaluator<'a>>,
    order: Vec<(f32, usize)>,
}

impl<'a> TraceProbe<'a> {
    fn at(&mut self, p: Vec3) -> &mut crate::mesh::Probe<'a> {
        match &mut self.fine {
            Some((f, b)) if b.min.cmple(p).all() && b.max.cmpge(p).all() => f,
            _ => &mut self.coarse,
        }
    }

    /// The distance at a point outside the blocks (a ray just entering the
    /// scene's box, a shadow ray leaving it): the nearest object's, nearest
    /// box first, stopping at a box farther than the nearest distance found
    /// (no object is nearer than its box). Out there the blocks gave the whole
    /// scene's tape, every object at every step: 7% of a cathedral's reads
    /// took 80% of its picture's time.
    fn eval_outside(&mut self, p: Vec3) -> Option<f32> {
        let one = self.one.as_mut()?;
        self.order.clear();
        for (i, (_, b)) in self.objects.iter().enumerate() {
            let gap = (b.min - p).max(p - b.max).max(Vec3::ZERO).length();
            if gap.is_finite() {
                self.order.push((gap, i));
            }
        }
        self.order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut best = f32::INFINITY;
        for &(gap, i) in &self.order {
            if gap >= best {
                break;
            }
            one.set_tape(&self.objects[i].0);
            best = best.min(one.eval(p));
        }
        best.is_finite().then_some(best)
    }
}

impl Trace for TraceProbe<'_> {
    fn eval(&mut self, p: Vec3) -> f32 {
        if self.fine.as_ref().is_none_or(|(_, b)| !(b.min.cmple(p).all() && b.max.cmpge(p).all())) && !self.coarse.inside_grid(p) {
            if let Some(d) = self.eval_outside(p) {
                return d;
            }
        }
        self.at(p).eval(p)
    }
    fn normal(&mut self, p: Vec3, eps: f32) -> Vec3 {
        self.at(p).normal(p, eps)
    }
    fn sample(&mut self, p: Vec3) -> crate::sdf::Sample {
        self.at(p).sample(p)
    }
}

/// `p` (a hit within `tol` of the surface) moved onto the surface: Newton
/// steps along the field's slope, measured `h` wide. A step that would carry
/// it farther than a couple of `tol` (a glancing hit by an edge, a field
/// with no clear slope) leaves it where it was.
fn settle(sdf: &mut impl Trace, p: Vec3, h: f32, tol: f32) -> Vec3 {
    let mut q = p;
    for _ in 0..3 {
        let d = sdf.eval(q);
        if d.abs() < tol * 0.01 {
            break;
        }
        // Tetrahedron differences: four reads for the whole slope.
        let k = [Vec3::new(1.0, -1.0, -1.0), Vec3::new(-1.0, -1.0, 1.0), Vec3::new(-1.0, 1.0, -1.0), Vec3::new(1.0, 1.0, 1.0)];
        let g = k.iter().map(|&k| k * sdf.eval(q + k * h)).sum::<Vec3>() / (4.0 * h);
        let g2 = g.length_squared();
        if !(g2 > 0.04) {
            break;
        }
        let next = q - g * (d / g2);
        if next.distance(p) > tol * 2.0 || !next.is_finite() {
            break;
        }
        q = next;
    }
    q
}

/// The cut of `--clip`: points with `p . n < d` (in front of the zoomed spot,
/// `n` the camera's forward direction) are left out.
#[derive(Clone, Copy)]
struct Clip {
    n: Vec3,
    d: f32,
}

#[allow(clippy::too_many_arguments)]
fn shade(
    sdf: &mut impl Trace,
    mut solid: Option<&mut TraceProbe>,
    parts: &mut [(crate::mesh::Probe, Aabb)],
    cam: &Cam,
    bounds: &Aabb,
    ro: Vec3,
    rd: Vec3,
    t_from: f32,
    scale: f32,
    lip: &Lip,
    looks: &Looks,
    mut pics: Option<&mut crate::picture::PictureProbe>,
    clip: Option<Clip>,
) -> Option<(Hit, f32)> {
    let eps = scale * 2e-4;
    let (t_in, t_out) = ray_box(ro, rd, &bounds.expand(scale * 0.01))?;
    let t_max = t_out.min(cam.t_max);
    let mut t = t_in.max(t_from);
    // Cut away (`--clip`): start at the cut. A solid the cut goes through is
    // walked through, not drawn cut open.
    let mut cut = false;
    if let Some(c) = clip {
        let along = rd.dot(c.n);
        if along > 1e-6 {
            let t_cut = (c.d - ro.dot(c.n)) / along;
            if t_cut > t {
                t = t_cut;
                cut = true;
            }
        }
    }
    let mut t_out_last = t_in; // last point known to be outside
    let mut hit = false;
    let mut tol = eps;
    let mut sheets = 0;
    // Steps are cut short near parts whose field changes faster than
    // distance; those rays get more steps (as many as 600 full ones would
    // be), so they reach the surface instead of giving up in front of it.
    let (mut work, mut steps) = (0.0f32, 0);
    while work < 600.0 && steps < 6000 {
        steps += 1;
        let d = sdf.eval(ro + rd * t);
        tol = eps * (1.0 + t / scale);
        if cut {
            if d < tol {
                t += (-d).max(tol);
                if t > t_max {
                    break;
                }
                continue;
            }
            cut = false;
            t_out_last = t;
        }
        if d.abs() < tol {
            // The solid must really start here: just ahead, the field goes
            // below zero. A wall of no thickness (the faces of a cut and of
            // what it cuts lying exactly on each other) only touches zero and
            // rises again; it has no inside, and the mesh has no triangles
            // for it: walk on through. (A surface met at a glancing angle is
            // found by walking on, too.) Looked at just past the surface
            // too: in a big scene `tol` is several millimeters, and steps of
            // it from here all passed a cloth 6 mm thick (a banner on a
            // gatehouse drawn as a thin curve, cracked where a step landed
            // past it).
            let past = d.max(0.0);
            let solid = d < 0.0 || [past + tol * 0.1, past + tol * 0.3, tol, tol * 2.0, tol * 4.0].iter().any(|&k| sdf.eval(ro + rd * (t + k)) < 0.0);
            if !solid && sheets < 32 {
                sheets += 1;
                t_out_last = t;
                t += d.max(tol);
                continue;
            }
            hit = true;
            break;
        }
        if d < 0.0 {
            // Stepped past the surface (fields that overstate distance): find the
            // crossing between the last outside point and here.
            let (mut lo, mut hi) = (t_out_last, t);
            for _ in 0..24 {
                let mid = 0.5 * (lo + hi);
                if sdf.eval(ro + rd * mid) > 0.0 { lo = mid } else { hi = mid }
            }
            t = hi;
            hit = true;
            break;
        }
        t_out_last = t;
        let l = lip.at(ro + rd * t, d * 0.9);
        t += (d * 0.9 / l).max(eps * 0.5);
        work += 1.0 / l;
        if t > t_max {
            break;
        }
    }
    if !hit {
        return None;
    }
    // The march stops anywhere within `tol` of the surface, and where exactly
    // depends on the step sizes, so on how near other objects are. Slide the
    // point onto the surface (a few Newton steps on the field), so what is
    // read from it below does not change with what is around it.
    let p = settle(sdf, ro + rd * t, scale * 5e-4, tol);
    let n = sdf.normal(p, scale * 5e-4);
    // The color and material from just past the hit, inside: there the part
    // that was hit is clearly nearest. At the hit itself, a part behind a
    // thin wall can read nearer when its field understates distance (a rib
    // inside a hull: the mesh export never mixes them up).
    // Only a little past it: far from the camera (a narrow lens) the hit
    // tolerance grows to millimeters, deeper than thin paint reaches.
    let surface = sdf.eval(p).max(0.0);
    let inside = surface + tol.min(eps * 3.0);
    // The object hit: the one whose own field is lowest there.
    let count = parts.len();
    let mut nearest = |q: Vec3| {
        // q is inside the object hit, so its field is below zero there; an
        // object whose box does not hold q reads above zero. Those holding it
        // first: reading every object's whole field at every pixel was most
        // of a zoomed view's time in a big scene.
        let pick = |ps: &mut [(crate::mesh::Probe, Aabb)], all: bool| {
            ps.iter_mut()
                .enumerate()
                .filter(|(_, (_, b))| all || (b.min.cmple(q).all() && b.max.cmpge(q).all()))
                .map(|(i, (e, _))| (i, e.eval(q)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
        };
        match pick(parts, false) {
            Some((i, d)) if d <= 0.0 => i,
            _ => pick(parts, true).map_or(0, |x| x.0),
        }
    };
    let many = count > 1;
    let own = if many { Some(nearest(p - n * inside)) } else { None };
    // But paint can be thinner than that depth (a drum head painted 0.5 mm deep,
    // seen from afar): the color comes from just under the surface, unless
    // that spot belongs to another object (the thin-wall case above).
    let shallow = p - n * (surface + tol.min(eps * 3.0) * 0.05);
    let same = match own {
        Some(o) => nearest(shallow) == o,
        None => true,
    };
    let at = if same { shallow } else { p - n * inside };
    let sample = sdf.sample(at);
    let glow = looks.glow.get(sample.m as usize).copied().unwrap_or(Vec3::ZERO);
    let alpha = looks.opacity.get(sample.m as usize).copied().unwrap_or(1.0);
    let frame = cam.frame();
    let light = frame.key();

    // Soft shadow.
    let mut occluder = |q: Vec3| match solid.as_deref_mut() {
        Some(e) => e.eval(q),
        None => sdf.eval(q),
    };
    let mut shadow: f32 = 1.0;
    let mut st = scale * 4e-3;
    let st_end = scale * 2.0;
    for _ in 0..48 {
        let q = p + n * scale * 1e-3 + light * st;
        // Out of the box that holds everything and moving away from it, the
        // distance only grows: at least the gap to the box along an axis,
        // which grows by the light's share of each step. Once even that can't
        // lower the shadow before the walk ends, nothing further can: stop
        // (the steps out there would each measure the whole scene).
        let mut gone = 0.0f32;
        for a in 0..3 {
            let (gap, rate) = if q[a] > bounds.max[a] && light[a] > 0.0 {
                (q[a] - bounds.max[a], light[a])
            } else if q[a] < bounds.min[a] && light[a] < 0.0 {
                (bounds.min[a] - q[a], -light[a])
            } else {
                continue;
            };
            // 10 * (gap + rate * x) / (st + x) for x from 0 to the end: lowest at an end.
            let left = (st_end - st).max(0.0);
            gone = gone.max((10.0 * gap / st).min(10.0 * (gap + rate * left) / (st + left)));
        }
        if gone >= shadow.min(1.0) {
            break;
        }
        // Cut away: what is in front of the cut casts no shadow.
        if clip.is_some_and(|c| q.dot(c.n) < c.d) {
            break;
        }
        let h = occluder(q);
        shadow = shadow.min(10.0 * h / st);
        if shadow < 0.02 {
            break;
        }
        st += h.clamp(scale * 2e-3, scale * 0.1);
        if st > scale * 2.0 {
            break;
        }
    }
    let shadow = shadow.clamp(0.0, 1.0);

    let ao = light::ambient_occlusion(scale, &mut |hd| occluder(p + n * hd));

    let m = sample.m as usize;
    let roughness = looks.roughness.get(m).copied().unwrap_or(0.5);
    let geo_n = n;
    // Seen at a slant, a pixel covers more of the surface.
    let foot = cam.footprint(t) / n.dot(-rd).abs().max(0.25);
    if let Some(name) = &looks.show {
        // One layer's mask alone: white where it shows, dark blue where it
        // doesn't, gray on materials without it.
        let mut d = |o: Vec3, others: bool| match own {
            Some(i) if !others => parts[i].0.eval(p + o),
            _ => sdf.eval(p + o),
        };
        let mut spot = crate::layers::Spot { p, n, foot, dist: &mut d };
        let albedo = match looks.mask_value(m, name, &mut spot) {
            Some(v) => Vec3::new(0.01, 0.02, 0.08).lerp(Vec3::splat(0.9), v),
            None => Vec3::splat(0.12),
        };
        let surf = light::Surface::plain(albedo, 0.0, 0.9, if n.dot(rd) > 0.0 { -n } else { n }, -rd, shadow, ao);
        let (diffuse, spec) = light::shade(&surf, &frame);
        return Some((Hit { col: diffuse, spec, glow: Vec3::ZERO, alpha: 1.0, pass: Vec3::ZERO, albedo, n: geo_n, m: sample.m }, t));
    }
    // Beside a feathered paint region, two looks mixed (see `bake`): what is
    // under the paint and the paint's own, each worked out in full.
    let n0 = n;
    let soft = sample.soft;
    let first = crate::sdf::Sample { c: sample.base_color(), ..sample };
    let mut mixed: Option<(Vec3, f32, f32, f32, Vec3)> = None;
    for (second, sample, share) in [(false, first, 1.0 - soft.w), (true, crate::sdf::Sample { c: soft.c, m: soft.m, l: soft.l, ..sample }, soft.w)] {
        if share <= 0.0 {
            continue;
        }
        let m = sample.m as usize;
        let mut roughness = looks.roughness.get(m).copied().unwrap_or(0.5);
        let (mut albedo, mut n) = (sample.c, n0);
        let mut alpha = looks.opacity.get(m).copied().unwrap_or(1.0);
        if let Some(Some(pat)) = looks.patterns.get(m) {
            let l = if pat.world {
                pat.look(p, n, albedo, roughness, foot)
            } else {
                // The frame is measured around the spot the color came from: around
                // the hit point instead, the gap between the two (which changes with
                // where the ray happened to stop) reads as a shear, and turned the
                // pattern's normal into rings that follow nearby objects.
                let j = crate::pattern::part_frame(sample.l, &mut |o| { let s = sdf.sample(at + o); if second { s.soft.l } else { s.l } }, scale * 1e-4);
                pat.look_in_part(sample.l, j, n, albedo, roughness, foot)
            };
            (albedo, roughness, n) = (l.color, l.roughness, l.normal);
        }
        let mut metallic = looks.metallic.get(m).copied().unwrap_or(0.0);
        if let Some((wear, dirt)) = looks.weather.get(m) {
            if wear.is_some() || dirt.is_some() {
                let mut d = |o: Vec3, others: bool| match own {
                    Some(i) if !others => parts[i].0.eval(p + o),
                    _ => sdf.eval(p + o),
                };
                let f = crate::pattern::weather(wear.as_ref(), dirt.as_ref(), p, &mut d, crate::pattern::Finish { color: albedo, roughness, metallic });
                (albedo, roughness, metallic) = (f.color, f.roughness, f.metallic);
            }
        }
        if let Some(ls) = looks.layers.get(m).filter(|l| !l.is_empty()) {
            let mut d = |o: Vec3, others: bool| match own {
                Some(i) if !others => parts[i].0.eval(p + o),
                _ => sdf.eval(p + o),
            };
            let mut spot = crate::layers::Spot { p, n: geo_n, foot, dist: &mut d };
            let (f, nn, a) = crate::layers::apply_alpha(ls, &mut spot, crate::pattern::Finish { color: albedo, roughness, metallic }, n, alpha);
            (albedo, roughness, metallic, n, alpha) = (f.color, f.roughness, f.metallic, nn, a);
        }
        if let Some(pp) = pics.as_deref_mut() {
            let f = pp.apply_shaded(p, geo_n, sample.m, Some(sample.c), foot, crate::pattern::Finish { color: albedo, roughness, metallic }, &mut n);
            (albedo, roughness, metallic) = (f.color, f.roughness, f.metallic);
        }
        mixed = Some(match mixed {
            None => (albedo, roughness, metallic, alpha, n),
            Some((c0, r0, m0, a0, nn)) => (c0.lerp(albedo, share), r0 + (roughness - r0) * share, m0 + (metallic - m0) * share, a0 + (alpha - a0) * share, nn.lerp(n, share).normalize_or(nn)),
        });
    }
    let (albedo, roughness, metallic, alpha, n) = mixed.unwrap_or((sample.c, roughness, 0.0, alpha, n0));
    let optics = looks.optics.get(m).copied().unwrap_or_default();
    // Subsurface: how thin the body is here, read from the field a little
    // way in (past the far side already: thin, like an ear).
    let thin = if optics.subsurface > 0.0 {
        let d = (optics.subsurface_radius * 1.5).max(scale * 1e-3);
        ((sdf.eval(p - geo_n * d) + d) / d).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let surf = light::Surface {
        albedo,
        metallic,
        roughness,
        n: if n.dot(rd) > 0.0 { -n } else { n },
        v: -rd,
        shadow,
        ao,
        optics,
        thin,
    };
    let (diffuse, spec) = light::shade(&surf, &frame);
    let (alpha, pass) = see_through(alpha, &surf);
    Some((Hit { col: diffuse + glow, spec, glow, alpha, pass, albedo, n: geo_n, m: sample.m }, t))
}

/// How much of a surface's own light shows (`alpha`: its diffuse light is
/// faded by it, its reflections are not) and how much of what is behind it
/// shows through, per color: opacity lets light past untouched, transmission
/// tinted by the surface's color and less what it reflects.
fn see_through(opacity: f32, surf: &light::Surface) -> (f32, Vec3) {
    let t = surf.optics.transmission * (1.0 - surf.metallic);
    if t <= 0.0 {
        return (opacity, Vec3::splat(1.0 - opacity));
    }
    (opacity * (1.0 - t), Vec3::splat(1.0 - opacity) + light::through(surf) * (opacity * t))
}

/// What a ray sees: the lit color, the light the surface gives off, and how
/// solid it is.
struct Hit {
    /// Diffuse light plus glow (fades with opacity).
    col: Vec3,
    /// Reflections (stay on see-through surfaces).
    spec: Vec3,
    glow: Vec3,
    alpha: f32,
    /// What shows through from behind, per color (1 - alpha on plain see-through).
    pass: Vec3,
    /// The surface's own color, before light (linear).
    albedo: Vec3,
    /// Which way the surface faces (outward).
    n: Vec3,
    /// Material index.
    m: u32,
}

/// How each material looks in previews, by material index.
#[derive(Clone, Debug, Default)]
pub struct Looks {
    /// Light given off (linear RGB, already times its strength).
    pub glow: Vec<Vec3>,
    /// 1 solid, 0 invisible.
    pub opacity: Vec<f32>,
    pub metallic: Vec<f32>,
    pub roughness: Vec<f32>,
    /// Surface patterns by material.
    pub patterns: Vec<Option<crate::pattern::Pattern>>,
    /// Worn edges and dirt by material.
    pub weather: Vec<(Option<crate::pattern::Wear>, Option<crate::pattern::Dirt>)>,
    /// Layers by material.
    pub layers: Vec<Vec<crate::layers::Layer>>,
    /// Varnish, sheen, see-through, shine and subsurface by material.
    pub optics: Vec<crate::material::Optics>,
    /// Show only this layer's mask (`render --layer`).
    pub show: Option<String>,
    /// Pictures laid on surfaces, in the world.
    pub pictures: Option<std::sync::Arc<crate::picture::Pictures>>,
    /// Strands (hair, fur, grass) to draw over the shape.
    pub strands: Vec<StrandSet>,
}

impl Looks {
    /// How strongly material `m`'s layer `name` shows at a spot ("wear" and
    /// "dirt" are the material's own); None when the material has no such layer.
    pub fn mask_value(&self, m: usize, name: &str, spot: &mut crate::layers::Spot) -> Option<f32> {
        let (wear, dirt) = self.weather.get(m)?;
        match (name, wear, dirt) {
            ("wear", Some(w), _) => Some(crate::pattern::edge_value(w, spot.p, &mut |o| (spot.dist)(o, false))),
            ("dirt", _, Some(d)) => Some(crate::pattern::crevice_value(d, spot.p, spot.dist)),
            _ => self.layers.get(m)?.iter().find(|l| l.name == name).map(|l| l.strength(spot)),
        }
    }

    fn any_see_through(&self) -> bool {
        (0..self.opacity.len()).any(|m| !self.solid(m))
    }

    /// Whether material `m` hides what is behind it (and casts a full shadow).
    fn solid(&self, m: usize) -> bool {
        self.opacity.get(m).is_none_or(|&a| a >= 0.999) && self.optics.get(m).is_none_or(|o| o.transmission < 0.001)
    }
}

/// Turns linear colors into an sRGB tile. Glowing pixels also spread a soft
/// halo around them (bloom), so glow reads at a glance.
fn finish(img: &[Vec3], glow: &[Vec3], size: usize, bloom: bool) -> Vec<u8> {
    let mut img = img.to_vec();
    if bloom && glow.iter().any(|g| g.max_element() > 1e-4) {
        let r = (size / 60).max(2);
        let mut halo = glow.to_vec();
        let mut tmp = vec![Vec3::ZERO; halo.len()];
        // Three box blurs each way: close to a Gaussian.
        for _ in 0..3 {
            for y in 0..size {
                let row = &halo[y * size..(y + 1) * size];
                let mut acc = Vec3::ZERO;
                for x in 0..=r.min(size - 1) {
                    acc += row[x];
                }
                for x in 0..size {
                    tmp[y * size + x] = acc / (2 * r + 1) as f32;
                    if x + r + 1 < size {
                        acc += row[x + r + 1];
                    }
                    if x >= r {
                        acc -= row[x - r];
                    }
                }
            }
            for x in 0..size {
                let mut acc = Vec3::ZERO;
                for y in 0..=r.min(size - 1) {
                    acc += tmp[y * size + x];
                }
                for y in 0..size {
                    halo[y * size + x] = acc / (2 * r + 1) as f32;
                    if y + r + 1 < size {
                        acc += tmp[(y + r + 1) * size + x];
                    }
                    if y >= r {
                        acc -= tmp[(y - r) * size + x];
                    }
                }
            }
        }
        for ((c, h), g) in img.iter_mut().zip(&halo).zip(glow) {
            // A faint halo: most viewers (three.js and Blender as set up by
            // default) draw none, so the preview must not promise much.
            *c += *h * 0.6;
            // Too bright glow: scale the whole color down rather than clipping
            // each channel, which would turn strong orange glow yellow. (Plain
            // highlights still clip to white.)
            let top = c.max_element();
            if top > 1.0 && (h.max_element() > 1e-3 || g.max_element() > 1e-3) {
                *c /= top;
            }
        }
    }
    let mut out = vec![0u8; size * size * 3];
    for (i, c) in img.iter().enumerate() {
        out[i * 3] = (linear_to_srgb(c.x) * 255.0).round() as u8;
        out[i * 3 + 1] = (linear_to_srgb(c.y) * 255.0).round() as u8;
        out[i * 3 + 2] = (linear_to_srgb(c.z) * 255.0).round() as u8;
    }
    out
}

/// `solid`: the scene without its see-through materials (for shadows). Through
/// a see-through surface the ray goes on: out of the glass, on to the next
/// surface (the liquid, the back wall), each laid over what is behind it.
#[allow(clippy::too_many_arguments)]
fn render_tile(field: &TraceField, solid: Option<&TraceField>, view: View, b: &Aabb, frame: &Aabb, size: usize, lip: &Lip, looks: &Looks, bloom: bool, clip: bool) -> Vec<u8> {
    let mut cam = Cam::new(view, frame, b);
    cam.px = 2.0 / size as f32;
    // The cut goes just in front of the framed box's ball, across the view.
    let clip = clip.then(|| Clip { n: cam.fwd, d: frame.center().dot(cam.fwd) - (frame.size().length() * 0.5).max(1e-9) });
    let scale = (b.size().length() * 0.5).max(1e-9);
    light::warm();
    let rows: Vec<usize> = (0..size).collect();
    let lines = par_map(&rows, |&y| {
        let mut ev = field.probe();
        let mut behind = solid.map(TraceField::probe);
        let mut own = field.own_probes();
        let mut pics = looks.pictures.as_deref().map(crate::picture::Pictures::probe);
        let eps = scale * 2e-4;
        let mut line = Vec::with_capacity(size);
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let v = 1.0 - (y as f32 + 0.5) / size as f32 * 2.0;
            let (ro, rd) = cam.ray(u, v);
            let bg = background(y, size);
            // Front to back: each see-through surface lets (1 - alpha) of
            // what is behind it through.
            let (mut col, mut glow, mut through) = (Vec3::ZERO, Vec3::ZERO, Vec3::ONE);
            let mut t_from = f32::NEG_INFINITY;
            // The view depth of the first surface (strands behind it are hidden).
            let mut first = f32::INFINITY;
            for layer in 0..8 {
                let hit = shade(&mut ev, behind.as_mut(), &mut own, &cam, b, ro, rd, t_from, scale, lip, looks, pics.as_mut(), clip);
                if let (Some((_, t)), true) = (&hit, first.is_infinite()) {
                    first = (ro + rd * *t - cam.origin).dot(cam.fwd);
                }
                match hit {
                    Some((h, t)) if h.alpha < 0.999 && layer < 7 => {
                        col += light::tone_map(h.col * h.alpha + h.spec) * through;
                        glow += h.glow * h.alpha * through;
                        through *= h.pass;
                        if through.max_element() < 0.004 {
                            break;
                        }
                        // Out the other side of this solid, then on; unless
                        // something solid sits inside the glass (a cube in a
                        // glass ball): then that is what shows next.
                        // The hit stops up to a step in front of the surface:
                        // first step in (else the same face was met again, two
                        // or three times, and a 60% see-through pane came out
                        // nearly solid), then out the other side.
                        let mut s = t + eps;
                        for _ in 0..16 {
                            if ev.eval(ro + rd * s) <= 0.0 {
                                break;
                            }
                            s += eps * (1.0 + s / scale);
                        }
                        let mut inner = None;
                        for _ in 0..400 {
                            let d = ev.eval(ro + rd * s);
                            if d > 0.0 {
                                break;
                            }
                            let ds = behind.as_mut().map_or(f32::INFINITY, |e| e.eval(ro + rd * s));
                            if ds < eps {
                                inner = Some(s);
                                break;
                            }
                            s += (-d).min(ds).max(eps * 0.5);
                        }
                        if let Some(s) = inner {
                            if let Some((k, _)) = behind.as_mut().and_then(|e| shade(e, None, &mut [], &cam, b, ro, rd, s - 4.0 * eps, scale, lip, looks, pics.as_mut(), None)) {
                                col += light::tone_map(k.col + k.spec) * through;
                                glow += k.glow * through;
                                through = Vec3::ZERO;
                            }
                            break;
                        }
                        t_from = s + eps;
                    }
                    Some((h, _)) => {
                        col += light::tone_map(h.col + h.spec) * through;
                        glow += h.glow * through;
                        through = Vec3::ZERO;
                        break;
                    }
                    None => break,
                }
            }
            line.push((col + bg * through, glow, first));
        }
        line
    });
    let mut img = Vec::with_capacity(size * size);
    let mut glow = Vec::with_capacity(size * size);
    let mut depth = Vec::with_capacity(size * size);
    for (c, g, z) in lines.into_iter().flatten() {
        img.push(c);
        glow.push(g);
        depth.push(z);
    }
    if !looks.strands.is_empty() {
        let body = BodyLight::traced(field, lip, &looks.strands, cam.frame().key(), b);
        crate::strand_draw::draw(&mut img, &depth, &cam, size, &looks.strands, &|p| body.light(p));
    }
    finish(&img, &glow, size, bloom)
}

/// The body's shadow on strands, in the field preview: the body's first
/// surface toward the key light, found by tracing the exact shape from the
/// light over the strands' box.
struct BodyLight {
    right: Vec3,
    up: Vec3,
    dir: Vec3,
    lo: (f32, f32),
    cell: f32,
    n: usize,
    depth: Vec<f32>,
}

impl BodyLight {
    fn traced(field: &TraceField, lip: &Lip, sets: &[StrandSet], toward_light: Vec3, all: &Aabb) -> BodyLight {
        let dir = -toward_light;
        let a = if dir.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let right = a.cross(dir).normalize();
        let up = dir.cross(right);
        let sb = strands_bounds(sets);
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        let mut zlo = f32::MAX;
        for c in sb.corners() {
            lo = (lo.0.min(c.dot(right)), lo.1.min(c.dot(up)));
            hi = (hi.0.max(c.dot(right)), hi.1.max(c.dot(up)));
            zlo = zlo.min(c.dot(dir));
        }
        let n = 160usize;
        let cell = ((hi.0 - lo.0).max(hi.1 - lo.1) / (n - 2) as f32).max(1e-7);
        let lo = (lo.0 - cell, lo.1 - cell);
        let reach = all.union(&sb).size().length().max(1e-6);
        let start = zlo - reach;
        let scale = reach * 0.5;
        let eps = scale * 2e-4;
        let rows: Vec<usize> = (0..n).collect();
        let depth: Vec<f32> = par_map(&rows, |&y| {
            let mut ev = field.probe();
            (0..n)
                .map(|x| {
                    let o = right * (lo.0 + (x as f32 + 0.5) * cell) + up * (lo.1 + (y as f32 + 0.5) * cell) + dir * start;
                    let mut t = 0.0;
                    for _ in 0..400 {
                        let p = o + dir * t;
                        let d = ev.eval(p);
                        if d < eps * (1.0 + t / scale) {
                            return start + t;
                        }
                        t += d / lip.at(p, d.abs()).max(1.0);
                        if t > reach * 3.0 {
                            break;
                        }
                    }
                    f32::INFINITY
                })
                .collect::<Vec<f32>>()
        })
        .into_iter()
        .flatten()
        .collect();
        BodyLight { right, up, dir, lo, cell, n, depth }
    }

    /// How lit `p` is by the key light past the body: soft over 3 x 3 cells.
    fn light(&self, p: Vec3) -> f32 {
        let fx = (p.dot(self.right) - self.lo.0) / self.cell;
        let fy = (p.dot(self.up) - self.lo.1) / self.cell;
        let z = p.dot(self.dir) - self.cell * 1.5;
        let (cx, cy) = (fx.floor() as i64, fy.floor() as i64);
        let (mut lit, mut count) = (0.0, 0.0);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (x, y) = (cx + dx, cy + dy);
                count += 1.0;
                if x < 0 || y < 0 || x >= self.n as i64 || y >= self.n as i64 || z <= self.depth[y as usize * self.n + x as usize] {
                    lit += 1.0;
                }
            }
        }
        lit / count
    }
}

/// The preview background's color in row `y`, as written to the PNG.
pub(crate) fn background_rgb8(y: usize, size: usize) -> [u8; 3] {
    let c = background(y, size);
    [c.x, c.y, c.z].map(|v| (linear_to_srgb(v) * 255.0).round() as u8)
}

fn background(y: usize, size: usize) -> Vec3 {
    let g = 0.93 - 0.1 * (y as f32 / size as f32);
    Vec3::new(g, g, g + 0.015)
}

/// A depth picture of the solid triangles seen from the key light, so the mesh
/// preview can tell what is in shadow.
struct ShadowMap {
    right: Vec3,
    up: Vec3,
    dir: Vec3,
    lo: (f32, f32),
    texel: f32,
    n: usize,
    depth: Vec<f32>,
}

impl ShadowMap {
    /// `solid(i, corners)`: whether triangle `i` casts a shadow.
    fn new(m: &WorldMesh, toward_light: Vec3, solid: impl Fn(usize, &[u32]) -> bool) -> Option<ShadowMap> {
        if m.positions.is_empty() {
            return None;
        }
        let dir = -toward_light; // light travels this way
        let a = if dir.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let right = a.cross(dir).normalize();
        let up = dir.cross(right);
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for p in &m.positions {
            let (x, y) = (p.dot(right), p.dot(up));
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
        let n = 2048usize;
        let texel = ((hi.0 - lo.0).max(hi.1 - lo.1) / (n - 2) as f32).max(1e-9);
        let lo = (lo.0 - texel, lo.1 - texel);
        let mut depth = vec![f32::INFINITY; n * n];
        for (ti, t) in m.indices.chunks_exact(3).enumerate() {
            if !solid(ti, t) {
                continue;
            }
            let q = [0, 1, 2].map(|k| {
                let p = m.positions[t[k] as usize];
                ((p.dot(right) - lo.0) / texel, (p.dot(up) - lo.1) / texel, p.dot(dir))
            });
            // In f64: on a long thin sliver the f32 weights came out wrong by
            // more than the triangle, a depth far nearer the light (dark
            // patches on a thin plate's top).
            let qd = q.map(|v| (v.0 as f64, v.1 as f64));
            let area = (qd[1].0 - qd[0].0) * (qd[2].1 - qd[0].1) - (qd[1].1 - qd[0].1) * (qd[2].0 - qd[0].0);
            if area.abs() < 1e-12 {
                continue;
            }
            let (zlo, zhi) = (q[0].2.min(q[1].2).min(q[2].2), q[0].2.max(q[1].2).max(q[2].2));
            let x0 = q.iter().map(|v| v.0).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
            let x1 = (q.iter().map(|v| v.0).fold(f32::MIN, f32::max).ceil() as usize).min(n);
            let y0 = q.iter().map(|v| v.1).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
            let y1 = (q.iter().map(|v| v.1).fold(f32::MIN, f32::max).ceil() as usize).min(n);
            for py in y0..y1 {
                for px in x0..x1 {
                    let (fx, fy) = (px as f64 + 0.5, py as f64 + 0.5);
                    let w0 = ((qd[1].0 - fx) * (qd[2].1 - fy) - (qd[1].1 - fy) * (qd[2].0 - fx)) / area;
                    let w1 = ((qd[2].0 - fx) * (qd[0].1 - fy) - (qd[2].1 - fy) * (qd[0].0 - fx)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let z = (w0 as f32 * q[0].2 + w1 as f32 * q[1].2 + w2 as f32 * q[2].2).clamp(zlo, zhi);
                    let d = &mut depth[py * n + px];
                    if z < *d {
                        *d = z;
                    }
                }
            }
        }
        Some(ShadowMap { right, up, dir, lo, texel, n, depth })
    }

    /// How far (meters) the point lies behind the first surface the light
    /// meets on its way to it: about 0 on the lit side, the body's thickness
    /// on the far side. Averaged over a few texels, as the light softens.
    fn depth_behind(&self, p: Vec3) -> f32 {
        let fx = (p.dot(self.right) - self.lo.0) / self.texel;
        let fy = (p.dot(self.up) - self.lo.1) / self.texel;
        let z = p.dot(self.dir);
        let (cx, cy) = (fx.floor() as i64, fy.floor() as i64);
        let (mut sum, mut count) = (0.0, 0.0);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (x, y) = (cx + dx, cy + dy);
                if x < 0 || y < 0 || x >= self.n as i64 || y >= self.n as i64 {
                    continue;
                }
                let d = self.depth[y as usize * self.n + x as usize];
                if d.is_finite() {
                    sum += (z - d).max(0.0);
                    count += 1.0;
                }
            }
        }
        if count > 0.0 { sum / count } else { 0.0 }
    }

    /// How lit a point with normal `nrm` is: 1 lit, 0 in shadow, soft in between.
    fn light(&self, p: Vec3, nrm: Vec3) -> f32 {
        // Push the point off its own surface a little (more where the light grazes it).
        let graze = 1.0 - nrm.dot(-self.dir).abs();
        let q = p + nrm * (self.texel * (1.5 + 2.0 * graze));
        let fx = (q.dot(self.right) - self.lo.0) / self.texel;
        let fy = (q.dot(self.up) - self.lo.1) / self.texel;
        let z = q.dot(self.dir) - self.texel * 1.5;
        let (cx, cy) = (fx.floor() as i64, fy.floor() as i64);
        let mut lit = 0.0;
        let mut count = 0.0;
        for dy in -2..=2 {
            for dx in -2..=2 {
                let (x, y) = (cx + dx, cy + dy);
                count += 1.0;
                if x < 0 || y < 0 || x >= self.n as i64 || y >= self.n as i64 || z <= self.depth[y as usize * self.n + x as usize] {
                    lit += 1.0;
                }
            }
        }
        lit / count
    }
}

/// Rasterizes triangles with a z-buffer. Shading matches the field renderer
/// minus the dimming in cracks (shadows come from a shadow map), so the two can be
/// compared side by side.
#[allow(clippy::too_many_arguments)]
fn raster_tile(m: &WorldMesh, view: View, b: &Aabb, frame: &Aabb, fit: Option<&[Vec3]>, size: usize, wire: bool, bones: bool, bloom: bool, clip: bool) -> Vec<u8> {
    let cam = match fit {
        Some(pts) if !pts.is_empty() => Cam::fit_points(view, b, pts),
        _ => Cam::new(view, frame, b),
    };
    // `--clip`: what is in front of the zoomed spot is left out (and casts no
    // shadow), as on the exact shape: the view depth where the cut is.
    let cut = clip.then(|| frame.center().dot(cam.fwd) - (frame.size().length() * 0.5).max(1e-9) - cam.origin.dot(cam.fwd));
    let cut_tri = |t: &[u32]| cut.is_some_and(|c| t.iter().all(|&i| (m.positions[i as usize] - cam.origin).dot(cam.fwd) < c));
    let lframe = cam.frame();
    light::warm();
    let s = size as f32;
    // Screen position (pixels) and view depth of a point.
    let project = |p: Vec3| -> Option<(f32, f32, f32)> {
        let d = p - cam.origin;
        let z = d.dot(cam.fwd);
        let (u, v) = if cam.ortho {
            (d.dot(cam.right) / cam.half, d.dot(cam.up) / cam.half)
        } else {
            if z <= 1e-6 {
                return None;
            }
            (d.dot(cam.right) / (z * cam.tan), d.dot(cam.up) / (z * cam.tan))
        };
        Some(((u + 1.0) * 0.5 * s, (1.0 - v) * 0.5 * s, z))
    };
    let mut depth = vec![f32::INFINITY; size * size];
    let mut img = vec![Vec3::ZERO; size * size];
    let mut glow = vec![Vec3::ZERO; size * size];
    for y in 0..size {
        for x in 0..size {
            img[y * size + x] = background(y, size);
        }
    }
    // Solid triangles first; then see-through ones from back to front, blended
    // over what is already drawn.
    let alpha_of = |t: &[u32]| if m.alpha.is_empty() { 1.0 } else { t.iter().map(|&i| m.alpha[i as usize]).sum::<f32>() / 3.0 };
    // Light passing through (transmission) makes a triangle see-through too.
    let clear_tri = |ti: usize, t: &[u32]| alpha_of(t) < 0.999 || m.tri_optic(ti).is_some_and(|o| o.transmission >= 0.001);
    let tris: Vec<&[u32]> = m.indices.chunks_exact(3).collect();
    let mut order: Vec<usize> = (0..tris.len()).filter(|&i| !clear_tri(i, tris[i])).collect();
    let mut clear: Vec<(f32, usize)> = (0..tris.len())
        .filter(|&i| clear_tri(i, tris[i]))
        .map(|i| {
            let c = tris[i].iter().map(|&v| m.positions[v as usize]).sum::<Vec3>() / 3.0;
            ((c - cam.origin).dot(cam.fwd), i)
        })
        .collect();
    clear.sort_by(|a, b| b.0.total_cmp(&a.0));
    let first_clear = order.len();
    let mut frags: Vec<Vec<(f32, Vec3, f32, Vec3, Vec3)>> = vec![Vec::new(); if clear.is_empty() { 0 } else { size * size }];
    let solid_tri = |ti: usize, t: &[u32]| !clear_tri(ti, t) && !cut_tri(t);
    let shadows = if wire { None } else { ShadowMap::new(m, lframe.key(), solid_tri) };
    // Subsurface: how much body lies between each point and the rim light
    // behind (a second depth map, toward that light), so thin parts glow.
    let backs = if wire || !m.optics.iter().any(|o| o.subsurface > 0.0) {
        None
    } else {
        ShadowMap::new(m, lframe.rim(), solid_tri)
    };
    order.extend(clear.iter().map(|&(_, i)| i));
    for (k, &ti) in order.iter().enumerate() {
        let t = tris[ti];
        let blend = k >= first_clear;
        let tri_alpha = if blend { alpha_of(t) } else { 1.0 };
        // See-through triangles facing away are skipped: a pane of glass shows
        // as one layer, as in the field view, not as its front and back.
        if blend {
            let p = [0, 1, 2].map(|k| m.positions[t[k] as usize]);
            let to = if cam.ortho { cam.fwd } else { (p[0] + p[1] + p[2]) / 3.0 - cam.origin };
            if (p[1] - p[0]).cross(p[2] - p[0]).dot(to) > 0.0 {
                continue;
            }
        }
        let (Some(a), Some(bb), Some(c)) = (project(m.positions[t[0] as usize]), project(m.positions[t[1] as usize]), project(m.positions[t[2] as usize])) else {
            continue;
        };
        // Weights in f64 (see the shadow map: a sliver's f32 weights were wrong
        // by more than the triangle, and so its depth, direction and place).
        let (ad, bd, cd) = ((a.0 as f64, a.1 as f64), (bb.0 as f64, bb.1 as f64), (c.0 as f64, c.1 as f64));
        let area_d = (bd.0 - ad.0) * (cd.1 - ad.1) - (bd.1 - ad.1) * (cd.0 - ad.0);
        let area = area_d as f32;
        if area.abs() < 1e-12 {
            continue;
        }
        let (zlo, zhi) = (a.2.min(bb.2).min(c.2), a.2.max(bb.2).max(c.2));
        // Pixel heights of the triangle over each edge, for the wireframe.
        let edge_len = |p: (f32, f32, f32), q: (f32, f32, f32)| ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt().max(1e-6);
        let heights = [area.abs() / edge_len(bb, c), area.abs() / edge_len(c, a), area.abs() / edge_len(a, bb)];
        let x0 = a.0.min(bb.0).min(c.0).floor().max(0.0) as usize;
        let x1 = (a.0.max(bb.0).max(c.0).ceil() as usize).min(size);
        let y0 = a.1.min(bb.1).min(c.1).floor().max(0.0) as usize;
        let y1 = (a.1.max(bb.1).max(c.1).ceil() as usize).min(size);
        for py in y0..y1 {
            for px in x0..x1 {
                let (fx, fy) = (px as f64 + 0.5, py as f64 + 0.5);
                let w0 = ((bd.0 - fx) * (cd.1 - fy) - (bd.1 - fy) * (cd.0 - fx)) / area_d;
                let w1 = ((cd.0 - fx) * (ad.1 - fy) - (cd.1 - fy) * (ad.0 - fx)) / area_d;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let sw = (w0 as f32, w1 as f32, w2 as f32);
                // In a perspective view depth is not even across the screen:
                // 1/depth is. (A long thin triangle over a 2 mm plate came out
                // behind the bottom's, which showed through as dark patches.)
                // The rest is weighted so too.
                let (w0, w1, w2) = if cam.ortho {
                    sw
                } else {
                    let q = Vec3::new(sw.0 / a.2, sw.1 / bb.2, sw.2 / c.2);
                    let t = q.x + q.y + q.z;
                    (q.x / t, q.y / t, q.z / t)
                };
                let z = (w0 * a.2 + w1 * bb.2 + w2 * c.2).clamp(zlo, zhi);
                let i = py * size + px;
                if z >= depth[i] || cut.is_some_and(|c| z < c) {
                    continue;
                }
                if !blend {
                    depth[i] = z;
                }
                let ix = [t[0] as usize, t[1] as usize, t[2] as usize];
                let mut n = (m.normals[ix[0]] * w0 + m.normals[ix[1]] * w1 + m.normals[ix[2]] * w2).normalize_or_zero();
                let mut albedo = m.colors[ix[0]] * w0 + m.colors[ix[1]] * w1 + m.colors[ix[2]] * w2;
                let lerp3 = |v: &[f32], or: f32| if v.is_empty() { or } else { v[ix[0]] * w0 + v[ix[1]] * w1 + v[ix[2]] * w2 };
                let (mut metallic, mut roughness) = (lerp3(&m.metallic, 0.0), lerp3(&m.roughness, 0.6));
                let mut alpha = tri_alpha;
                let mut ao = 1.0;
                if let Some(tex) = m.tri_tex.get(ti).and_then(|&k| m.textures.get(k as usize)) {
                    // Pictures follow the surface, not the screen: weights corrected for depth.
                    let pw = Vec3::new(w0, w1, w2);
                    let uv = m.uvs[ix[0]] * pw.x + m.uvs[ix[1]] * pw.y + m.uvs[ix[2]] * pw.z;
                    // How wide one screen pixel is in the picture, here: the
                    // triangle's size in the picture over its size on screen,
                    // and nearer or farther than its middle by the depth.
                    let (u0, u1, u2) = (m.uvs[ix[0]], m.uvs[ix[1]], m.uvs[ix[2]]);
                    let uv_area = (u1 - u0).perp_dot(u2 - u0).abs();
                    let mid = (a.2 + bb.2 + c.2) / 3.0;
                    let step = (uv_area / area.abs()).sqrt() * if cam.ortho { 1.0 } else { z / mid.max(1e-6) };
                    if let Some(b) = &tex.base {
                        // Colors a little sharper than the plain blend (a
                        // half level finer, as viewers' sharpening does):
                        // small lettering read pale beside the exact shape's
                        // preview. Bumps keep the plain level (they speckle).
                        albedo *= b.at(uv, step * BASE_SHARPEN);
                    }
                    if let (Some(a), true) = (&tex.alpha, blend) {
                        alpha *= a.at(uv, step).x;
                    }
                    if let Some(rm) = &tex.rough_metal {
                        let v = rm.at(uv, step);
                        roughness *= v.y;
                        metallic *= v.z;
                    }
                    if let Some((oc, k)) = &tex.occlusion {
                        ao = 1.0 + k * (oc.at(uv, step).x - 1.0);
                    }
                    if let Some(nt) = &tex.normal {
                        let t4 = m.tangents[ix[0]] * pw.x + m.tangents[ix[1]] * pw.y + m.tangents[ix[2]] * pw.z;
                        let tg = (t4.truncate() - n * n.dot(t4.truncate())).normalize_or_zero();
                        if tg != Vec3::ZERO {
                            let bt = n.cross(tg) * if m.tangents[ix[0]].w < 0.0 { -1.0 } else { 1.0 };
                            let d = nt.at(uv, step);
                            n = (tg * d.x + bt * d.y + n * d.z).normalize_or(n);
                        }
                    }
                }
                if n.dot(cam.fwd) > 0.0 {
                    n = -n; // back face seen through a gap: shade it like a front face
                }
                let p = m.positions[ix[0]] * w0 + m.positions[ix[1]] * w1 + m.positions[ix[2]] * w2;
                let eye = if cam.ortho { -cam.fwd } else { (cam.origin - p).normalize_or_zero() };
                let optics = m.tri_optic(ti).copied().unwrap_or_default();
                let thin = match &backs {
                    Some(bm) if optics.subsurface > 0.0 => {
                        let d = (optics.subsurface_radius * 1.5).max(bm.texel * 2.0);
                        (2.0 - bm.depth_behind(p) / d).clamp(0.0, 1.0)
                    }
                    _ => 0.0,
                };
                let surf = light::Surface {
                    albedo,
                    metallic,
                    roughness,
                    n,
                    v: eye,
                    shadow: shadows.as_ref().map_or(1.0, |sm| sm.light(p, n)),
                    ao,
                    optics,
                    thin,
                };
                let (diffuse, spec) = light::shade(&surf, &lframe);
                let (alpha, pass) = see_through(alpha, &surf);
                let mut g = Vec3::ZERO;
                if !m.glow.is_empty() {
                    g = m.glow[ix[0]] * w0 + m.glow[ix[1]] * w1 + m.glow[ix[2]] * w2;
                }
                let mut col = if blend { light::tone_map((diffuse + g) * alpha + spec) } else { light::tone_map(diffuse + g + spec) };
                if wire {
                    let edge = (sw.0 * heights[0]).min(sw.1 * heights[1]).min(sw.2 * heights[2]);
                    if edge < 0.7 {
                        col = col * 0.35;
                    }
                }
                if blend {
                    // Kept per pixel and laid over in depth order at the end:
                    // sorting whole triangles goes wrong for long thin ones.
                    frags[i].push((z, col, alpha, pass, g));
                } else {
                    img[i] = col;
                    glow[i] = g;
                }
            }
        }
    }
    for (i, f) in frags.iter_mut().enumerate() {
        if f.is_empty() {
            continue;
        }
        // Far to near; diffuse already faded by alpha, reflections stay.
        f.sort_by(|a, b| b.0.total_cmp(&a.0));
        for &(_, col, alpha, pass, g) in f.iter() {
            img[i] = col + img[i] * pass;
            glow[i] = g * alpha + glow[i] * (1.0 - alpha);
        }
    }
    if !m.strands.is_empty() && !wire {
        crate::strand_draw::draw(&mut img, &depth, &cam, size, &m.strands, &|p| shadows.as_ref().map_or(1.0, |sm| sm.light(p, lframe.key())));
    }
    if bones {
        // Cut bones at the near plane, so a bone reaching behind the camera still
        // draws its visible part. `f0`/`f1`: where the kept piece starts and ends
        // along the bone (0 = head, 1 = tail).
        let near = 1e-4;
        let depth_of = |p: Vec3| (p - cam.origin).dot(cam.fwd);
        let pieces: Vec<BonePiece> = m
            .bones
            .iter()
            .filter_map(|&(h, t, color)| {
                let (zh, zt) = (depth_of(h), depth_of(t));
                if cam.ortho || (zh >= near && zt >= near) {
                    return Some(BonePiece { h, t, f0: 0.0, f1: 1.0, color });
                }
                if zh < near && zt < near {
                    return None;
                }
                let f = (near - zh) / (zt - zh);
                let cut = h + (t - h) * f;
                Some(if zh < near {
                    BonePiece { h: cut, t, f0: f, f1: 1.0, color }
                } else {
                    BonePiece { h, t: cut, f0: 0.0, f1: f, color }
                })
            })
            .collect();
        draw_bones(&mut img, &depth, size, &pieces, &project);
    }
    finish(&img, &glow, size, bloom)
}

/// A bone (or the part of it in front of the camera) to draw.
struct BonePiece {
    h: Vec3,
    t: Vec3,
    /// Where `h` and `t` sit along the whole bone (0 = head, 1 = tail).
    f0: f32,
    f1: f32,
    color: Vec3,
}

/// Draws each bone as a stick from head to tail with a dot at the head (the joint),
/// outlined in dark gray. Parts hidden behind the mesh are drawn faded. Bones are
/// clipped to the tile first, so a huge bone costs no more than a small one.
fn draw_bones(
    img: &mut [Vec3],
    depth: &[f32],
    size: usize,
    bones: &[BonePiece],
    project: &dyn Fn(Vec3) -> Option<(f32, f32, f32)>,
) {
    let r = (size as f32 / 200.0).max(1.0);
    let outline = Vec3::splat(0.08);
    let pad = r * 4.0;
    let (lo, hi) = (-pad, size as f32 + pad);
    // Outlines of every bone first, so a bone's color is never covered by a neighbor's outline.
    for pass in 0..2 {
        for bone in bones {
            let (Some(a), Some(b)) = (project(bone.h), project(bone.t)) else { continue };
            // Liang-Barsky: keep the part of a..b inside the padded tile.
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let (mut s0, mut s1) = (0.0f32, 1.0f32);
            let mut inside = true;
            for (p, q) in [(-dx, a.0 - lo), (dx, hi - a.0), (-dy, a.1 - lo), (dy, hi - a.1)] {
                if p == 0.0 {
                    if q < 0.0 {
                        inside = false;
                    }
                } else {
                    let t = q / p;
                    if p < 0.0 {
                        s0 = s0.max(t);
                    } else {
                        s1 = s1.min(t);
                    }
                }
            }
            if !inside || s0 > s1 || !s0.is_finite() || !s1.is_finite() {
                continue;
            }
            let len = (dx * dx + dy * dy).sqrt() * (s1 - s0);
            let steps = (len.ceil() as usize).max(1);
            for k in 0..=steps {
                let sk = s0 + (s1 - s0) * (k as f32 / steps as f32);
                let (x, y, z) = (a.0 + dx * sk, a.1 + dy * sk, a.2 + (b.2 - a.2) * sk);
                // Thick at the joint, thinner toward the tail.
                let f = bone.f0 + (bone.f1 - bone.f0) * sk;
                let rad = if f == 0.0 { r * 2.6 } else { r * (1.4 - 0.6 * f) };
                let (rad, col) = if pass == 0 { (rad + r * 0.9, outline) } else { (rad, bone.color) };
                let x0 = (x - rad).floor().max(0.0) as usize;
                let x1 = ((x + rad).ceil().max(0.0) as usize).min(size);
                let y0 = (y - rad).floor().max(0.0) as usize;
                let y1 = ((y + rad).ceil().max(0.0) as usize).min(size);
                for py in y0..y1 {
                    for px in x0..x1 {
                        let (ex, ey) = (px as f32 + 0.5 - x, py as f32 + 0.5 - y);
                        if ex * ex + ey * ey > rad * rad {
                            continue;
                        }
                        let i = py * size + px;
                        let hidden = depth[i] < z;
                        img[i] = if hidden { img[i] * 0.55 + col * 0.45 } else { col };
                    }
                }
            }
        }
    }
}

/// `looks`: per material index, its glow and opacity.
/// `frame`: the box to fit in view (default: the whole shape).
pub fn render_png(sdf: &Sdf, opts: &RenderOptions, looks: &Looks, frame: Option<Aabb>) -> Result<Vec<u8>> {
    let times = std::env::var_os("CODETO3D_TIMES").is_some();
    let t = crate::Watch::start();
    let b = crate::bounds::tight_bounds(sdf, crate::TIGHT_BOUNDS_DEPTH).union(&strands_bounds(&looks.strands));
    if times {
        eprintln!("render: bounds {:.2} s", t.secs());
    }
    if b.is_empty() {
        return Err(Error("nothing to render: the scene has no shapes".into()));
    }
    let zoomed = frame.is_some();
    let frame = frame.unwrap_or(b);
    let t = crate::Watch::start();
    let solid = looks.any_see_through().then(|| {
        let keep: Vec<bool> = (0..looks.opacity.len()).map(|m| looks.solid(m)).collect();
        // Cut into blocks like the whole scene: shadow and occlusion steps
        // read it at every lit pixel, and the whole tape of a big scene at
        // each step made zoomed views (lit pixels everywhere) 3-4x slower.
        TraceField::new(&sdf.only_materials(&keep), &b, &frame, false)
    });
    if times && solid.is_some() {
        eprintln!("render: see-through field {:.2} s", t.secs());
    }
    let t = crate::Watch::start();
    let lip = Lip::new(sdf);
    if times {
        eprintln!("render: lipschitz {:.2} ({} regions) in {:.2} s", lip.all, lip.regions.len(), t.secs());
    }
    // Each object alone (the scene is a union of them).
    let t = crate::Watch::start();
    let field = TraceField::new(sdf, &b, &frame, true);
    if times {
        eprintln!("render: tapes and blocks {:.2} s", t.secs());
    }
    let clip = opts.clip && zoomed;
    let mut covered = Vec::new();
    let png = compose(opts, |view, size| {
        let t = crate::Watch::start();
        let tile = render_tile(&field, solid.as_ref(), view, &b, &frame, size, &lip, looks, opts.bloom, clip);
        if zoomed && !clip && spot_covered(&field, view, &b, &frame, &lip) {
            covered.push(view.label().to_lowercase());
        }
        if times {
            eprintln!("render: view {:.2} s", t.secs());
        }
        tile
    })?;
    if !covered.is_empty() {
        eprintln!(
            "note: zoom: something in front covers the spot in the {} view{}; add --clip to leave out what is in front of it",
            covered.join(", "),
            if covered.len() > 1 { "s" } else { "" }
        );
    }
    Ok(png)
}

/// Whether the ray through the middle of a zoomed view meets a surface well
/// before the framed box: something in front hides the spot.
fn spot_covered(field: &TraceField, view: View, b: &Aabb, frame: &Aabb, lip: &Lip) -> bool {
    let cam = Cam::new(view, frame, b);
    let (ro, rd) = cam.ray(0.0, 0.0);
    let (Some((t0, t1)), Some((f0, _))) = (ray_box(ro, rd, b), ray_box(ro, rd, frame)) else {
        return false;
    };
    // A quarter of the box in front of it still counts as the spot (a round
    // part bulging out of its box's middle).
    let before = (f0 - frame.size().max_element() * 0.25).min(t1);
    let scale = (b.size().length() * 0.5).max(1e-9);
    let eps = scale * 2e-4;
    let mut ev = field.probe();
    let mut t = t0;
    for _ in 0..4000 {
        if t >= before {
            return false;
        }
        let q = ro + rd * t;
        let d = ev.eval(q);
        if d < eps * (1.0 + t / scale) {
            return true;
        }
        t += (d * 0.9 / lip.at(q, d * 0.9)).max(eps * 0.5);
    }
    false
}

/// Whether the ray through the middle of a zoomed view of a mesh meets a
/// triangle well before the framed box (see `spot_covered`).
fn mesh_spot_covered(m: &WorldMesh, view: View, b: &Aabb, frame: &Aabb) -> bool {
    let cam = Cam::new(view, frame, b);
    let (ro, rd) = cam.ray(0.0, 0.0);
    let Some((f0, _)) = ray_box(ro, rd, frame) else { return false };
    let before = f0 - frame.size().max_element() * 0.25;
    if before <= 0.0 {
        return false;
    }
    m.indices.chunks_exact(3).any(|t| {
        let (a, b2, c) = (m.positions[t[0] as usize], m.positions[t[1] as usize], m.positions[t[2] as usize]);
        // Möller-Trumbore.
        let (e1, e2) = (b2 - a, c - a);
        let p = rd.cross(e2);
        let det = e1.dot(p);
        if det.abs() < 1e-12 {
            return false;
        }
        let inv = 1.0 / det;
        let s = ro - a;
        let u = s.dot(p) * inv;
        if !(0.0..=1.0).contains(&u) {
            return false;
        }
        let q = s.cross(e1);
        let v = rd.dot(q) * inv;
        if v < 0.0 || u + v > 1.0 {
            return false;
        }
        let t = e2.dot(q) * inv;
        t > 0.0 && t < before
    })
}

/// Where a guide camera stands and how it sees: the same camera `render`
/// uses for a view of the whole scene. Pixel (x, y) of an n x n picture looks
/// from `position + right * u * width/2 + up * v * width/2` along `direction`
/// (no perspective), or from `position` along `direction + (right * u + up * v)
/// * tan(fov/2)`, with u = (x + 0.5) / n * 2 - 1 and v = 1 - (y + 0.5) / n * 2.
#[derive(Clone, Copy, Debug)]
pub struct CameraInfo {
    pub position: Vec3,
    pub direction: Vec3,
    pub up: Vec3,
    pub right: Vec3,
    /// Lens angle across the picture, degrees; 0: no perspective.
    pub fov: f32,
    /// Without perspective: how wide the picture is, in meters.
    pub width: f32,
}

/// What one pixel of a guide view sees.
#[derive(Clone, Copy, Debug)]
pub struct GuidePixel {
    /// How far in front of the camera, along its direction.
    pub depth: f32,
    /// Which way the surface faces (world, outward).
    pub normal: Vec3,
    /// The surface's own color, before light (linear).
    pub albedo: Vec3,
    pub material: u32,
    /// Where the ray meets the surface (world).
    pub point: Vec3,
}

/// The camera `render` uses for `view` of all of `sdf`, and what each of its
/// `size` x `size` pixels sees (rows from the top; None: the background).
pub fn guide_tile(sdf: &Sdf, looks: &Looks, view: View, size: usize) -> Result<(CameraInfo, Vec<Option<GuidePixel>>)> {
    let b = crate::bounds::tight_bounds(sdf, crate::TIGHT_BOUNDS_DEPTH);
    if b.is_empty() {
        return Err(Error("nothing to draw: the scene has no shapes".into()));
    }
    let solid = looks.any_see_through().then(|| {
        let keep: Vec<bool> = (0..looks.opacity.len()).map(|m| looks.solid(m)).collect();
        // Cut into blocks like the whole scene: shadow and occlusion steps
        // read it at every lit pixel, and the whole tape of a big scene at
        // each step made zoomed views (lit pixels everywhere) 3-4x slower.
        TraceField::new(&sdf.only_materials(&keep), &b, &b, false)
    });
    let lip = Lip::new(sdf);
    let field = TraceField::new(sdf, &b, &b, true);
    let mut cam = Cam::new(view, &b, &b);
    cam.px = 2.0 / size as f32;
    let scale = (b.size().length() * 0.5).max(1e-9);
    light::warm();
    let info = CameraInfo {
        position: cam.origin,
        direction: cam.fwd,
        up: cam.up,
        right: cam.right,
        fov: if cam.ortho { 0.0 } else { 2.0 * cam.tan.atan().to_degrees() },
        width: if cam.ortho { 2.0 * cam.half } else { 0.0 },
    };
    let rows: Vec<usize> = (0..size).collect();
    let lines = par_map(&rows, |&y| {
        let mut ev = field.probe();
        let mut behind = solid.as_ref().map(TraceField::probe);
        let mut own = field.own_probes();
        let mut pics = looks.pictures.as_deref().map(crate::picture::Pictures::probe);
        (0..size)
            .map(|x| {
                let u = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
                let v = 1.0 - (y as f32 + 0.5) / size as f32 * 2.0;
                let (ro, rd) = cam.ray(u, v);
                let (h, t) = shade(&mut ev, behind.as_mut(), &mut own, &cam, &b, ro, rd, f32::NEG_INFINITY, scale, &lip, looks, pics.as_mut(), None)?;
                let point = ro + rd * t;
                Some(GuidePixel { depth: (point - cam.origin).dot(cam.fwd), normal: h.n, albedo: h.albedo, material: h.m, point })
            })
            .collect::<Vec<_>>()
    });
    Ok((info, lines.into_iter().flatten().collect()))
}

pub fn render_mesh_png(m: &WorldMesh, opts: &RenderOptions, frame: Option<Aabb>) -> Result<Vec<u8>> {
    let b = Aabb::from_points(m.positions.iter().copied()).union(&strands_bounds(&m.strands));
    if (m.indices.is_empty() && m.strands.is_empty()) || b.is_empty() {
        return Err(Error("nothing to render: the meshes are empty".into()));
    }
    let wire = opts.source == Source::Wireframe;
    let views = opts.views.clone();
    let size = opts.size.clamp(32, 4096) as usize;
    let bones = opts.bones || opts.source == Source::Weights;
    // A pose shown whole: framed on its posed points, not a ball round them.
    let fit: Option<Vec<Vec3>> = (frame.is_none() && opts.pose.is_some()).then(|| {
        let every = (m.positions.len() / 20_000).max(1);
        m.positions.iter().step_by(every).copied().collect()
    });
    let zoomed = frame.is_some();
    let frame = frame.unwrap_or(b);
    let clip = opts.clip && zoomed;
    let tiles = par_map(&views, |v| raster_tile(m, *v, &b, &frame, fit.as_deref(), size, wire, bones, opts.bloom, clip));
    // A zoom on the mesh or the file can be hidden by what stands in front,
    // as on the exact shape: said the same way.
    if zoomed && fit.is_none() && !clip {
        let covered: Vec<String> = views.iter().filter(|v| mesh_spot_covered(m, **v, &b, &frame)).map(|v| v.label().to_lowercase()).collect();
        if !covered.is_empty() {
            eprintln!(
                "note: zoom: something in front covers the spot in the {} view{}; add --clip to leave out what is in front of it, or draw it from another side",
                covered.join(", "),
                if covered.len() > 1 { "s" } else { "" }
            );
        }
    }
    let mut it = tiles.into_iter();
    compose_with_legend(opts, &m.legend, |_, _| it.next().unwrap())
}

/// Lays out tiles in a labeled grid and encodes a PNG.
fn compose(opts: &RenderOptions, tile_for: impl FnMut(View, usize) -> Vec<u8>) -> Result<Vec<u8>> {
    compose_with_legend(opts, &[], tile_for)
}

/// `compose`, with a list of colored names (a swatch and a name each) under the grid.
fn compose_with_legend(
    opts: &RenderOptions,
    legend: &[(String, Vec3)],
    mut tile_for: impl FnMut(View, usize) -> Vec<u8>,
) -> Result<Vec<u8>> {
    if opts.views.is_empty() {
        return Err(Error("no views requested".into()));
    }
    let size = opts.size.clamp(32, 4096) as usize;
    let n = opts.views.len();
    let cols = (n as f32).sqrt().ceil() as usize;
    let rows = n.div_ceil(cols);
    let gap = 2;
    let w = cols * size + (cols - 1) * gap;
    let grid_h = rows * size + (rows - 1) * gap;
    // Legend: entries in columns as wide as the longest name, rows of 12 pixels.
    let longest = legend.iter().map(|(n, _)| n.chars().count()).max().unwrap_or(0);
    let entry_w = 16 + longest * 6 + 12;
    let per_row = (w.saturating_sub(8) / entry_w).max(1);
    let legend_h = if legend.is_empty() { 0 } else { gap + 8 + legend.len().div_ceil(per_row) * 12 + 4 };
    let h = grid_h + legend_h;
    let mut img = vec![90u8; w * h * 3];
    if !legend.is_empty() {
        img[(grid_h + gap) * w * 3..].fill(245);
        for (k, (name, c)) in legend.iter().enumerate() {
            let (x, y) = (8 + (k % per_row) * entry_w, grid_h + gap + 8 + (k / per_row) * 12);
            let rgb = [c.x, c.y, c.z].map(|v| (crate::color::linear_to_srgb(v) * 255.0).round() as u8);
            for py in y..(y + 9).min(h) {
                for px in x..(x + 11).min(w) {
                    img[(py * w + px) * 3..(py * w + px) * 3 + 3].copy_from_slice(&rgb);
                }
            }
            draw_text(&mut img, w, x + 16, y + 1, name, 1, [40, 40, 50]);
        }
    }

    for (i, view) in opts.views.iter().enumerate() {
        let tile = tile_for(*view, size);
        let (tx, ty) = ((i % cols) * (size + gap), (i / cols) * (size + gap));
        for y in 0..size {
            let dst = ((ty + y) * w + tx) * 3;
            img[dst..dst + size * 3].copy_from_slice(&tile[y * size * 3..(y + 1) * size * 3]);
        }
        if opts.labels {
            let scale = if size >= 256 { 2 } else { 1 };
            draw_text(&mut img, w, tx + 8, ty + 8, &view.label(), scale, [60, 60, 70]);
        }
    }

    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| Error(e.to_string()))?;
        writer.write_image_data(&img).map_err(|e| Error(e.to_string()))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outside_the_blocks_the_nearest_object_gives_the_distance() {
        // Objects of exact fields: out of the blocks (the ray coming in, a
        // shadow ray going out) the nearest boxes' objects give what the whole
        // scene's tape gives.
        let children: Vec<serde_json::Value> = (0..30)
            .map(|k| {
                let t = [(k % 6) as f32 * 0.5, (k / 6) as f32 * 0.3, ((k * 7) % 5) as f32 * 0.2];
                let shape = if k % 2 == 0 { serde_json::json!({ "op": "sphere", "radius": 0.1 }) } else { serde_json::json!({ "op": "box", "size": [0.2, 0.1, 0.15] }) };
                serde_json::json!({ "op": "transform", "translate": t, "child": shape })
            })
            .collect();
        let node: crate::ir::Node = serde_json::from_value(serde_json::json!({ "op": "union", "children": children })).unwrap();
        let sdf = crate::sdf::compile_standalone(&node, Vec3::ONE).unwrap();
        let b = crate::bounds::tight_bounds(&sdf, crate::TIGHT_BOUNDS_DEPTH);
        let field = TraceField::new(&sdf, &b, &b, true);
        assert_eq!(field.objects.len(), 30);
        let full = Tape::compile(&sdf);
        let (mut probe, mut ev) = (field.probe(), Evaluator::new(&full));
        let mut s = 99u32;
        let mut r = || {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            (s >> 8) as f32 / (1u32 << 24) as f32
        };
        let around = b.expand(2.0);
        let mut outside = 0;
        for _ in 0..20000 {
            let p = around.min + Vec3::new(r(), r(), r()) * around.size();
            outside += !field.coarse.probe().inside_grid(p) as usize;
            let (want, got) = (ev.eval(p), probe.eval(p));
            assert!((want - got).abs() <= 1e-5 * want.abs().max(1.0), "at {p}: {got}, should be {want}");
        }
        assert!(outside > 10000);
    }
}
