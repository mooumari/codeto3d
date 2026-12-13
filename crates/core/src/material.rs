//! The scene's material table. Index 0 is the default material.

use std::collections::HashMap;

use glam::Vec3;

use crate::color::parse_color;
use crate::ir::{LayerDef, MaskDef, MaterialDef, MaterialRef, Object, Scene};
use crate::{object_path, Error, Result};

pub const DEFAULT_MATERIAL: u32 = 0;

#[derive(Clone, Debug)]
pub struct MaterialInfo {
    pub name: String,
    /// Linear RGB. None: the color comes from the shapes.
    pub color: Option<Vec3>,
    pub metallic: f32,
    pub roughness: f32,
    /// Linear RGB glow (zero for none), before `emissive_strength`.
    pub emissive: Vec3,
    pub emissive_strength: f32,
    pub opacity: f32,
    pub pattern: Option<crate::pattern::Pattern>,
    pub wear: Option<crate::pattern::Wear>,
    pub dirt: Option<crate::pattern::Dirt>,
    /// Fills stacked over the surface after pattern, wear and dirt.
    pub layers: Vec<crate::layers::Layer>,
    /// Varnish, sheen, see-through, shine and subsurface settings (all off
    /// by default).
    pub optics: Optics,
    /// How strands with this material look (see `HairLook`).
    pub hair: HairLook,
}

/// How strands look: color from root to tip, how much strands differ, and
/// the shine. Only strands use it (a surface ignores it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HairLook {
    /// Linear RGB at the root and the tip (the material's color when not set).
    pub root_color: Option<Vec3>,
    pub tip_color: Option<Vec3>,
    /// How much each strand's color differs, 0..1.
    pub variation: f32,
    pub radial_roughness: f32,
    pub coat: f32,
    /// Whether the material set any hair option.
    pub set: bool,
}

impl Default for HairLook {
    fn default() -> Self {
        HairLook { root_color: None, tip_color: None, variation: 0.15, radial_roughness: 0.3, coat: 0.0, set: false }
    }
}

/// How light behaves past plain color, metal and roughness: a clear
/// varnish on top, a soft sheen at grazing angles, light passing through,
/// the strength of the shine, and light going under the surface. All off by
/// default. These are exported as glTF material settings (never baked into
/// pictures), so they stay the same whatever textures an object gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Optics {
    /// Varnish on top, 0..1, and how blurry its shine is.
    pub clearcoat: f32,
    pub clearcoat_roughness: f32,
    /// Linear RGB; zero is no sheen.
    pub sheen_color: Vec3,
    pub sheen_roughness: f32,
    /// How much light passes through, 0..1.
    pub transmission: f32,
    pub ior: f32,
    /// Meters; 0 is a thin sheet.
    pub thickness: f32,
    /// Linear RGB light turns after `attenuation_distance` meters inside.
    pub attenuation_color: Vec3,
    /// Meters; infinite: no tint inside.
    pub attenuation_distance: f32,
    /// Strength and tint (linear RGB) of the non-metal shine.
    pub specular: f32,
    pub specular_color: Vec3,
    /// Light under the surface: how much (0..1), the color it turns (linear
    /// RGB) and how far it goes (meters).
    pub subsurface: f32,
    pub subsurface_color: Vec3,
    pub subsurface_radius: f32,
}

/// The subsurface color when none is given: red goes farthest under skin
/// (Blender's own default radius).
pub const SUBSURFACE_COLOR: Vec3 = Vec3::new(1.0, 0.2, 0.1);
/// How far light goes under the surface when not told (meters).
pub const SUBSURFACE_RADIUS: f32 = 0.005;

impl Default for Optics {
    fn default() -> Self {
        Optics {
            clearcoat: 0.0,
            clearcoat_roughness: 0.0,
            sheen_color: Vec3::ZERO,
            sheen_roughness: 0.0,
            transmission: 0.0,
            ior: 1.5,
            thickness: 0.0,
            attenuation_color: Vec3::ONE,
            attenuation_distance: f32::INFINITY,
            specular: 1.0,
            specular_color: Vec3::ONE,
            subsurface: 0.0,
            subsurface_color: SUBSURFACE_COLOR,
            subsurface_radius: SUBSURFACE_RADIUS,
        }
    }
}

impl Optics {
    /// Whether everything is off (a plain glTF PBR material).
    pub fn is_plain(&self) -> bool {
        *self == Optics::default()
    }

    pub fn has_sheen(&self) -> bool {
        self.sheen_color.max_element() > 0.0
    }

    /// Whether the volume settings say anything (KHR_materials_volume).
    pub fn has_volume(&self) -> bool {
        self.thickness > 0.0 || self.attenuation_distance.is_finite()
    }

    pub fn has_specular(&self) -> bool {
        self.specular != 1.0 || self.specular_color != Vec3::ONE
    }

    /// Every number, as bits: materials alike in all of them are alike.
    pub fn bits(&self) -> [u32; 22] {
        let v = [
            self.clearcoat,
            self.clearcoat_roughness,
            self.sheen_color.x,
            self.sheen_color.y,
            self.sheen_color.z,
            self.sheen_roughness,
            self.transmission,
            self.ior,
            self.thickness,
            self.attenuation_color.x,
            self.attenuation_color.y,
            self.attenuation_color.z,
            self.attenuation_distance,
            self.specular,
            self.specular_color.x,
            self.specular_color.y,
            self.specular_color.z,
            self.subsurface,
            self.subsurface_color.x,
            self.subsurface_color.y,
            self.subsurface_color.z,
            self.subsurface_radius,
        ];
        v.map(f32::to_bits)
    }

    /// The color light passing through a surface takes on: the surface's own
    /// color, darkened and tinted by the body's thickness (KHR_materials_volume).
    pub fn through_tint(&self, base: Vec3) -> Vec3 {
        let mut t = base;
        if self.thickness > 0.0 && self.attenuation_distance.is_finite() {
            let k = self.thickness / self.attenuation_distance;
            t *= Vec3::new(self.attenuation_color.x.powf(k), self.attenuation_color.y.powf(k), self.attenuation_color.z.powf(k));
        }
        t
    }
}

impl MaterialInfo {
    /// How far (meters) this material's dirt and crevice masks look around
    /// for other objects; 0 when nothing does.
    pub fn others_reach(&self) -> f32 {
        fn mask(m: &crate::layers::Mask) -> f32 {
            use crate::layers::Mask as M;
            match m {
                M::Crevices(d) => d.width,
                M::Streaks(s) => s.from.as_deref().map_or(0.0, mask),
                M::And(ms) | M::Or(ms) => ms.iter().map(mask).fold(0.0, f32::max),
                M::Not(m) => mask(m),
                _ => 0.0,
            }
        }
        if self.opacity < 1.0 {
            // Glass: what is behind it is not a crevice in it.
            return 0.0;
        }
        let layers = self.layers.iter().filter_map(|l| l.mask.as_ref()).map(mask).fold(0.0, f32::max);
        self.dirt.as_ref().map_or(0.0, |d| d.width).max(layers)
    }

    /// Whether the surface changes from point to point in ways only baked
    /// pictures carry.
    /// Whether its baked look has fine detail: a pattern, wear, dirt or a
    /// layer other than the scene's lights (which change slowly).
    pub fn detailed(&self) -> bool {
        self.pattern.is_some() || self.wear.is_some() || self.dirt.is_some() || self.layers.iter().any(|l| l.light.is_none())
    }

    pub fn textured(&self) -> bool {
        self.pattern.is_some() || self.wear.is_some() || self.dirt.is_some() || !self.layers.is_empty()
    }
}

impl MaterialInfo {
    /// The glow added on top of lighting in previews.
    pub fn glow(&self) -> Vec3 {
        self.emissive * self.emissive_strength
    }
}

#[derive(Clone, Debug)]
pub struct Materials {
    pub list: Vec<MaterialInfo>,
    by_id: HashMap<String, u32>,
    /// Inline object materials, by object path.
    inline: HashMap<String, u32>,
    /// The scene's pictures, decoded, by name.
    pub images: std::collections::BTreeMap<String, std::sync::Arc<crate::picture::Image>>,
    /// The scene's mesh files (`meshShape`), by id.
    pub meshes: std::collections::BTreeMap<String, crate::source::FileBytes>,
}

impl Default for Materials {
    fn default() -> Self {
        Materials {
            list: vec![MaterialInfo {
                name: "default".into(),
                color: None,
                metallic: 0.0,
                roughness: 0.6,
                emissive: Vec3::ZERO,
                emissive_strength: 1.0,
                opacity: 1.0,
                pattern: None,
                wear: None,
                dirt: None,
                layers: Vec::new(),
                optics: Optics::default(),
                hair: HairLook::default(),
            }],
            by_id: HashMap::new(),
            inline: HashMap::new(),
            images: Default::default(),
            meshes: Default::default(),
        }
    }
}

fn info(name: String, def: &MaterialDef, where_: &str) -> Result<MaterialInfo> {
    let color = match &def.color {
        Some(c) => Some(parse_color(c).map_err(|e| Error(format!("{where_}: {e}")))?),
        None => None,
    };
    let emissive = match &def.emissive {
        Some(c) => parse_color(c).map_err(|e| Error(format!("{where_}: emissive: {e}")))?,
        None => Vec3::ZERO,
    };
    for (v, n) in [(def.metallic, "metallic"), (def.roughness, "roughness"), (def.opacity, "opacity")] {
        if !(0.0..=1.0).contains(&v) {
            return Err(Error(format!("{where_}: {n} must be between 0 and 1, got {v}")));
        }
    }
    if !(def.emissive_strength >= 0.0 && def.emissive_strength.is_finite()) {
        return Err(Error(format!("{where_}: emissiveStrength must be 0 or more, got {}", def.emissive_strength)));
    }
    let pattern = match &def.pattern {
        None => None,
        Some(pd) => Some(parse_pattern(&format!("{where_}: pattern"), pd)?),
    };
    let unit = |w: &str, n: &str, v: Option<f32>| -> Result<()> {
        match v {
            Some(v) if !(0.0..=1.0).contains(&v) => Err(Error(format!("{w}: {n} must be between 0 and 1, got {v}"))),
            _ => Ok(()),
        }
    };
    let width = |w: &str, v: Option<f32>, default: f32| -> Result<f32> {
        let v = v.unwrap_or(default);
        if v > 0.0 && v.is_finite() { Ok(v) } else { Err(Error(format!("{w}: width must be more than 0 (meters), got {v}"))) }
    };
    let wear = match &def.wear {
        None => None,
        Some(wd) => {
            let w = format!("{where_}: wear");
            unit(&w, "metallic", wd.metallic)?;
            unit(&w, "roughness", wd.roughness)?;
            unit(&w, "amount", wd.amount)?;
            unit(&w, "chips", wd.chips)?;
            let width = width(&w, wd.width, 0.003)?;
            let chip_size = match wd.chip_size {
                Some(v) if !(v > 0.0 && v.is_finite()) => return Err(Error(format!("{w}: chipSize must be more than 0 (meters), got {v}"))),
                v => v.unwrap_or(width * 1.5),
            };
            let color = match &wd.color {
                Some(c) => Some(parse_color(c).map_err(|e| Error(format!("{w}: color: {e}")))?),
                None => None,
            };
            Some(crate::pattern::Wear {
                color,
                metallic: wd.metallic,
                roughness: wd.roughness,
                width,
                amount: wd.amount.unwrap_or(0.5),
                chips: wd.chips.unwrap_or(1.0),
                chip_size,
                seed: wd.seed.unwrap_or(0),
            })
        }
    };
    let dirt = match &def.dirt {
        None => None,
        Some(dd) => {
            let w = format!("{where_}: dirt");
            unit(&w, "roughness", dd.roughness)?;
            unit(&w, "amount", dd.amount)?;
            let color = parse_color(dd.color.as_deref().unwrap_or("#3b342b")).map_err(|e| Error(format!("{w}: color: {e}")))?;
            Some(crate::pattern::Dirt {
                color,
                roughness: dd.roughness.unwrap_or(0.9),
                width: width(&w, dd.width, 0.01)?,
                amount: dd.amount.unwrap_or(0.5),
                seed: dd.seed.unwrap_or(0),
            })
        }
    };
    let layers = def
        .layers
        .iter()
        .enumerate()
        .map(|(i, l)| parse_layer(&format!("{where_}: layers[{i}]"), i, l))
        .collect::<Result<Vec<_>>>()?;
    for (i, l) in layers.iter().enumerate() {
        if l.alpha.is_some() && def.opacity >= 1.0 {
            return Err(Error(format!(
                "{where_}: layers[{i}]: alpha only works on a see-through material (give the material an opacity below 1, like glass)"
            )));
        }
        if layers[..i].iter().any(|o| o.name == l.name) || l.name == "wear" && def.wear.is_some() || l.name == "dirt" && def.dirt.is_some() {
            return Err(Error(format!("{where_}: two layers are named {:?}", l.name)));
        }
    }
    let optics = parse_optics(def, where_)?;
    let hair = match &def.hair {
        None => HairLook::default(),
        Some(h) => {
            let d = HairLook::default();
            let w = format!("{where_}: hair");
            let unit = |n: &str, v: Option<f32>, or: f32| -> Result<f32> {
                match v {
                    Some(v) if !(0.0..=1.0).contains(&v) => Err(Error(format!("{w}: {n} must be between 0 and 1, got {v}"))),
                    v => Ok(v.unwrap_or(or)),
                }
            };
            let col = |n: &str, c: &Option<String>| -> Result<Option<Vec3>> {
                c.as_ref().map(|c| parse_color(c).map_err(|e| Error(format!("{w}: {n}: {e}")))).transpose()
            };
            HairLook {
                root_color: col("rootColor", &h.root_color)?,
                tip_color: col("tipColor", &h.tip_color)?,
                variation: unit("variation", h.variation, d.variation)?,
                radial_roughness: unit("radialRoughness", h.radial_roughness, d.radial_roughness)?,
                coat: unit("coat", h.coat, d.coat)?,
                set: true,
            }
        }
    };
    Ok(MaterialInfo {
        hair,
        optics,
        layers,
        wear,
        dirt,
        pattern,
        name,
        color,
        metallic: def.metallic,
        roughness: def.roughness,
        emissive,
        emissive_strength: def.emissive_strength,
        opacity: def.opacity,
    })
}

/// The varnish, sheen, see-through, shine and subsurface settings, checked.
fn parse_optics(def: &MaterialDef, w: &str) -> Result<Optics> {
    let d = Optics::default();
    let unit = |n: &str, v: Option<f32>, or: f32| -> Result<f32> {
        match v {
            Some(v) if !(0.0..=1.0).contains(&v) => Err(Error(format!("{w}: {n} must be between 0 and 1, got {v}"))),
            v => Ok(v.unwrap_or(or)),
        }
    };
    let col = |n: &str, c: &Option<String>, or: Vec3| -> Result<Vec3> {
        match c {
            Some(c) => parse_color(c).map_err(|e| Error(format!("{w}: {n}: {e}"))),
            None => Ok(or),
        }
    };
    let meters = |n: &str, v: Option<f32>, or: f32, zero_ok: bool| -> Result<f32> {
        match v {
            Some(v) if !(v.is_finite() && (v > 0.0 || zero_ok && v == 0.0)) => {
                Err(Error(format!("{w}: {n} must be {} (meters), got {v}", if zero_ok { "0 or more" } else { "more than 0" })))
            }
            v => Ok(v.unwrap_or(or)),
        }
    };
    let ior = match def.ior {
        Some(v) if !(v.is_finite() && (1.0..=10.0).contains(&v)) => {
            return Err(Error(format!("{w}: ior must be between 1 and 10 (glass 1.5, water 1.33), got {v}")));
        }
        v => v.unwrap_or(d.ior),
    };
    Ok(Optics {
        clearcoat: unit("clearcoat", def.clearcoat, d.clearcoat)?,
        clearcoat_roughness: unit("clearcoatRoughness", def.clearcoat_roughness, d.clearcoat_roughness)?,
        sheen_color: col("sheenColor", &def.sheen_color, d.sheen_color)?,
        sheen_roughness: unit("sheenRoughness", def.sheen_roughness, d.sheen_roughness)?,
        transmission: unit("transmission", def.transmission, d.transmission)?,
        ior,
        thickness: meters("thickness", def.thickness, d.thickness, true)?,
        attenuation_color: col("attenuationColor", &def.attenuation_color, d.attenuation_color)?,
        attenuation_distance: meters("attenuationDistance", def.attenuation_distance, d.attenuation_distance, false)?,
        specular: unit("specular", def.specular, d.specular)?,
        specular_color: col("specularColor", &def.specular_color, d.specular_color)?,
        subsurface: unit("subsurface", def.subsurface, d.subsurface)?,
        subsurface_color: col("subsurfaceColor", &def.subsurface_color, d.subsurface_color)?,
        subsurface_radius: meters("subsurfaceRadius", def.subsurface_radius, d.subsurface_radius, false)?,
    })
}

impl MaterialInfo {
    /// Settings that do nothing or fight each other (for `inspect`).
    pub fn optics_warnings(&self) -> Vec<String> {
        let o = &self.optics;
        let mut out = Vec::new();
        if o.transmission > 0.0 && self.opacity < 1.0 {
            out.push(format!(
                "transmission {} and opacity {} together: opacity makes the surface fade away (reflections too), transmission lets light through a surface that still shines; glass and eyes want only transmission (opacity 1)",
                o.transmission, self.opacity
            ));
        }
        if o.transmission > 0.0 && self.metallic > 0.5 {
            out.push(format!("transmission {} on a metal (metallic {}): metal lets no light through, so viewers show none", o.transmission, self.metallic));
        }
        if o.has_volume() && o.transmission == 0.0 {
            out.push("thickness and attenuation only tint light passing through: they do nothing without transmission".into());
        }
        if o.thickness == 0.0 && o.attenuation_distance.is_finite() {
            out.push("attenuationColor and attenuationDistance tint light over the body's thickness: give a thickness (meters) too".into());
        }
        if o.clearcoat == 0.0 && o.clearcoat_roughness > 0.0 {
            out.push("clearcoatRoughness does nothing without clearcoat".into());
        }
        if !o.has_sheen() && o.sheen_roughness > 0.0 {
            out.push("sheenRoughness does nothing without a sheenColor".into());
        }
        if o.subsurface == 0.0 && (o.subsurface_color != SUBSURFACE_COLOR || o.subsurface_radius != SUBSURFACE_RADIUS) {
            out.push("subsurfaceColor and subsurfaceRadius do nothing without subsurface (0 to 1)".into());
        }
        if o.subsurface > 0.0 && self.metallic > 0.5 {
            out.push(format!("subsurface {} on a metal (metallic {}): light does not go under a metal's surface", o.subsurface, self.metallic));
        }
        if o.subsurface > 0.0 && o.transmission > 0.0 {
            out.push("subsurface and transmission together: viewers mostly show one; skin wants subsurface, glass transmission".into());
        }
        out
    }
}

fn parse_pattern(w: &str, pd: &crate::ir::PatternDef) -> Result<crate::pattern::Pattern> {
    let kind = crate::pattern::Kind::parse(&pd.kind)
        .ok_or_else(|| Error(format!("{w}: unknown kind {:?} (use {})", pd.kind, crate::pattern::Kind::NAMES)))?;
    let color2 = match &pd.color2 {
        Some(c) => Some(parse_color(c).map_err(|e| Error(format!("{w}: color2: {e}")))?),
        None => None,
    };
    if let Some(r) = pd.roughness2 {
        if !(0.0..=1.0).contains(&r) {
            return Err(Error(format!("{w}: roughness2 must be between 0 and 1, got {r}")));
        }
    }
    let bricks = kind == crate::pattern::Kind::Bricks;
    let brick_only = [("size", pd.size.is_some()), ("mortar", pd.mortar.is_some()), ("offset", pd.offset.is_some()), ("jitter", pd.jitter.is_some()), ("vary", pd.vary.is_some())];
    if let (false, Some((k, _))) = (bricks, brick_only.iter().find(|x| x.1)) {
        return Err(Error(format!("{w}: {k} is for kind \"bricks\" only")));
    }
    if bricks && pd.scale.is_some() {
        return Err(Error(format!("{w}: bricks take size [width, height] (meters), not scale")));
    }
    let size = pd.size.unwrap_or([0.2, 0.065]);
    if bricks && !size.iter().all(|v| *v > 0.0 && v.is_finite()) {
        return Err(Error(format!("{w}: size must be [width, height] in meters, both more than 0, got {size:?}")));
    }
    let scale = if bricks { size[1] } else { pd.scale.unwrap_or(kind.default_scale()) };
    if !(scale > 0.0 && scale.is_finite()) {
        return Err(Error(format!("{w}: scale must be more than 0 (meters), got {scale}")));
    }
    let axis = Vec3::from(pd.axis.unwrap_or([0.0, 1.0, 0.0]));
    if !(axis.length() > 1e-6 && axis.is_finite()) {
        return Err(Error(format!("{w}: axis must be a direction, got {:?}", pd.axis)));
    }
    let bump = pd.bump.unwrap_or(1.0);
    if !(bump >= 0.0 && bump.is_finite()) {
        return Err(Error(format!("{w}: bump must be 0 or more, got {bump}")));
    }
    let amount = pd.amount.unwrap_or(0.5);
    if !(0.0..=1.0).contains(&amount) {
        return Err(Error(format!("{w}: amount must be between 0 and 1, got {amount}")));
    }
    let mut p = crate::pattern::Pattern::new(kind, color2, pd.roughness2, scale, axis.normalize(), bump, pd.seed.unwrap_or(0));
    p.set_amount(amount);
    if bricks {
        let mortar = pd.mortar.unwrap_or((size[1] * 0.15).min(0.01));
        if !(mortar >= 0.0 && mortar < size[0].min(size[1]) * 0.5) {
            return Err(Error(format!("{w}: mortar must be 0 or more and under half a block's height and width ({}), got {mortar}", size[0].min(size[1]) * 0.5)));
        }
        let offset = pd.offset.unwrap_or(0.5);
        if !(0.0..=1.0).contains(&offset) {
            return Err(Error(format!("{w}: offset must be between 0 and 1 (a share of a block), got {offset}")));
        }
        let jitter = pd.jitter.unwrap_or(0.0);
        if !(0.0..=1.0).contains(&jitter) {
            return Err(Error(format!("{w}: jitter must be between 0 and 1, got {jitter}")));
        }
        let vary = pd.vary.unwrap_or(0.3);
        if !(0.0..=1.0).contains(&vary) {
            return Err(Error(format!("{w}: vary must be between 0 and 1, got {vary}")));
        }
        p.set_bricks(crate::pattern::Bricks { width: size[0] / size[1], mortar: mortar / size[1], offset, jitter, vary });
    }
    p.world = match pd.space.as_deref() {
        None | Some("part") => false,
        Some("world") => true,
        Some(other) => return Err(Error(format!("{w}: space must be \"part\" or \"world\", got {other:?}"))),
    };
    Ok(p)
}

fn parse_mask(w: &str, m: &MaskDef) -> Result<crate::layers::Mask> {
    use crate::layers::Mask;
    let unit = |n: &str, v: Option<f32>, d: f32| -> Result<f32> {
        let v = v.unwrap_or(d);
        if (0.0..=1.0).contains(&v) { Ok(v) } else { Err(Error(format!("{w}: {n} must be between 0 and 1, got {v}"))) }
    };
    let meters = |n: &str, v: Option<f32>, d: f32| -> Result<f32> {
        let v = v.unwrap_or(d);
        if v > 0.0 && v.is_finite() { Ok(v) } else { Err(Error(format!("{w}: {n} must be more than 0 (meters), got {v}"))) }
    };
    let dir = |n: &str, v: Option<[f32; 3]>| -> Result<Vec3> {
        let a = Vec3::from(v.unwrap_or([0.0, 1.0, 0.0]));
        if a.is_finite() && a.length() > 1e-6 { Ok(a.normalize()) } else { Err(Error(format!("{w}: {n} must be a direction, got {v:?}"))) }
    };
    let list = |ms: &[MaskDef], kind: &str| -> Result<Vec<Mask>> {
        if ms.is_empty() {
            return Err(Error(format!("{w}: {kind} needs at least one mask")));
        }
        ms.iter().enumerate().map(|(i, m)| parse_mask(&format!("{w}: {kind}[{i}]"), m)).collect()
    };
    Ok(match m {
        MaskDef::Edges { width, amount, chips, chip_size, seed } => {
            let width = meters("width", *width, 0.003)?;
            Mask::Edges(crate::pattern::Wear {
                color: None,
                metallic: None,
                roughness: None,
                width,
                amount: unit("amount", *amount, 0.5)?,
                chips: unit("chips", *chips, 1.0)?,
                chip_size: meters("chipSize", *chip_size, width * 1.5)?,
                seed: seed.unwrap_or(0),
            })
        }
        MaskDef::Crevices { width, amount, seed } => Mask::Crevices(crate::pattern::Dirt {
            color: Vec3::ZERO,
            roughness: 0.0,
            width: meters("width", *width, 0.01)?,
            amount: unit("amount", *amount, 0.5)?,
            seed: seed.unwrap_or(0),
        }),
        MaskDef::Facing { direction, angle } => {
            let a = angle.unwrap_or(60.0);
            if !(a > 0.0 && a <= 180.0) {
                return Err(Error(format!("{w}: angle must be more than 0 and at most 180 degrees, got {a}")));
            }
            Mask::Facing { dir: dir("direction", *direction)?, cos_zero: a.to_radians().cos() }
        }
        MaskDef::Noise { scale, amount, softness, seed } => {
            Mask::Noise(crate::layers::Noise::new(meters("scale", *scale, 0.05)?, unit("amount", *amount, 0.5)?, unit("softness", *softness, 0.5)?, seed.unwrap_or(0)))
        }
        MaskDef::Height { from, to, axis } => {
            if !(from.is_finite() && to.is_finite()) || from == to {
                return Err(Error(format!("{w}: from and to must be two different heights, got {from} and {to}")));
            }
            Mask::Height { axis: dir("axis", *axis)?, from: *from, to: *to }
        }
        MaskDef::Streaks { width, length, amount, softness, direction, seed, from } => {
            let width = meters("width", *width, 0.01)?;
            let length = meters("length", *length, (width * 15.0).max(0.05))?;
            let dir = dir("direction", Some(direction.unwrap_or([0.0, -1.0, 0.0])))?;
            // Starting from a source, most columns should carry a run.
            let st = crate::layers::Streaks::new(dir, width, length, unit("amount", *amount, if from.is_some() { 0.7 } else { 0.4 })?, unit("softness", *softness, 0.5)?, seed.unwrap_or(0));
            Mask::Streaks(match from {
                Some(m) => st.from(parse_mask(&format!("{w}: from"), m)?),
                None => st,
            })
        }
        MaskDef::Within { shape, fade } => {
            let fade = fade.unwrap_or(0.0);
            if !(fade >= 0.0 && fade.is_finite()) {
                return Err(Error(format!("{w}: fade must be 0 or more (meters), got {fade}")));
            }
            let sdf = crate::sdf::compile_standalone(shape, Vec3::ONE).map_err(|e| Error(format!("{w}: shape: {}", e.0)))?;
            Mask::Within { shape: std::sync::Arc::new(sdf), fade }
        }
        MaskDef::Exposed { width, amount } => Mask::Exposed { width: meters("width", *width, 0.03)?, amount: unit("amount", *amount, 0.5)? },
        MaskDef::And { masks } => Mask::And(list(masks, "and")?),
        MaskDef::Or { masks } => Mask::Or(list(masks, "or")?),
        MaskDef::Not { mask } => Mask::Not(Box::new(parse_mask(&format!("{w}: not"), mask)?)),
        MaskDef::Everywhere {} => Mask::Everywhere,
    })
}

fn parse_layer(w: &str, i: usize, l: &LayerDef) -> Result<crate::layers::Layer> {
    let unit = |n: &str, v: Option<f32>| -> Result<Option<f32>> {
        match v {
            Some(v) if !(0.0..=1.0).contains(&v) => Err(Error(format!("{w}: {n} must be between 0 and 1, got {v}"))),
            v => Ok(v),
        }
    };
    let name = l.name.clone().unwrap_or_else(|| format!("layer{}", i + 1));
    if name.is_empty() {
        return Err(Error(format!("{w}: name must not be empty")));
    }
    let bump = l.bump.unwrap_or(0.0);
    if !bump.is_finite() {
        return Err(Error(format!("{w}: bump must be a number of meters, got {bump}")));
    }
    Ok(crate::layers::Layer {
        name,
        color: match &l.color {
            Some(c) => Some(parse_color(c).map_err(|e| Error(format!("{w}: color: {e}")))?),
            None => None,
        },
        metallic: unit("metallic", l.metallic)?,
        roughness: unit("roughness", l.roughness)?,
        pattern: match &l.pattern {
            Some(pd) => {
                let mut p = parse_pattern(&format!("{w}: pattern"), pd)?;
                p.world = true;
                Some(p)
            }
            None => None,
        },
        opacity: unit("opacity", l.opacity)?.unwrap_or(1.0),
        bump,
        mask: match &l.mask {
            Some(m) => Some(parse_mask(&format!("{w}: mask"), m)?),
            None => None,
        },
        multiply: match l.blend.as_deref() {
            None | Some("normal") => false,
            Some("multiply") => true,
            Some(b) => return Err(Error(format!("{w}: blend must be \"normal\" or \"multiply\", got {b:?}"))),
        },
        alpha: unit("alpha", l.alpha)?,
        scene: false,
        light: None,
    })
}

/// The scene's own layers and lights (`settings.layers`, `settings.lights`),
/// ready to stack on every material.
fn scene_layers(scene: &Scene) -> Result<Vec<crate::layers::Layer>> {
    let mut out = Vec::new();
    for (i, l) in scene.settings.layers.iter().flatten().enumerate() {
        let w = format!("settings.layers[{i}]");
        if l.alpha.is_some() {
            return Err(Error(format!("{w}: alpha is for a see-through material's own layers, not the scene's")));
        }
        let mut layer = parse_layer(&w, i, l)?;
        layer.name = l.name.clone().unwrap_or_else(|| format!("scene{}", i + 1));
        layer.scene = true;
        out.push(layer);
    }
    for (i, l) in scene.settings.lights.iter().flatten().enumerate() {
        let w = format!("settings.lights[{i}]");
        let at = Vec3::from(l.at);
        if !at.is_finite() {
            return Err(Error(format!("{w}: at must be a point, got {:?}", l.at)));
        }
        let color = parse_color(l.color.as_deref().unwrap_or("#ffffff")).map_err(|e| Error(format!("{w}: color: {e}")))?;
        let strength = l.strength.unwrap_or(1.0);
        if !(strength >= 0.0 && strength.is_finite()) {
            return Err(Error(format!("{w}: strength must be 0 or more, got {strength}")));
        }
        let range = l.range.unwrap_or(2.0);
        if !(range > 0.0 && range.is_finite()) {
            return Err(Error(format!("{w}: range must be more than 0 (meters), got {range}")));
        }
        let name = l.name.clone().unwrap_or_else(|| format!("light{}", i + 1));
        if name.is_empty() {
            return Err(Error(format!("{w}: name must not be empty")));
        }
        out.push(crate::layers::Layer {
            name,
            color: None,
            metallic: None,
            roughness: None,
            pattern: None,
            opacity: 1.0,
            bump: 0.0,
            mask: None,
            multiply: false,
            alpha: None,
            scene: true,
            light: Some(crate::layers::Light { at, color: color * strength, range }),
        });
    }
    for (i, l) in out.iter().enumerate() {
        if out[..i].iter().any(|o| o.name == l.name) {
            return Err(Error(format!("settings: two scene layers or lights are named {:?}", l.name)));
        }
    }
    Ok(out)
}

impl Materials {
    /// The scene's lights (`settings.lights`, by name) that add next to
    /// nothing anywhere in the world box `b` (see `layers::LIGHT_UNSEEN`).
    pub fn lights_unseen_in(&self, b: &crate::bounds::Aabb) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for l in self.list.iter().flat_map(|m| &m.layers) {
            if let Some(light) = &l.light {
                if light.most_in(b) < crate::layers::LIGHT_UNSEEN && !out.contains(&l.name) {
                    out.push(l.name.clone());
                }
            }
        }
        out
    }

    /// The layers (material, layer) that show nowhere in the box `b`
    /// (world): lights that add next to nothing there (see
    /// `lights_unseen_in`), and layers whose mask is 0 all over it (soot in
    /// a band by height above an object that ends below it). Changing such
    /// a layer bakes nothing again for that object.
    pub fn layers_unseen_in(&self, b: &crate::bounds::Aabb) -> Vec<(u32, u32)> {
        let lights = self.lights_unseen_in(b);
        let mut out = Vec::new();
        for (mi, m) in self.list.iter().enumerate() {
            for (li, l) in m.layers.iter().enumerate() {
                let gone = match &l.light {
                    Some(_) => lights.contains(&l.name),
                    None => l.mask.as_ref().is_some_and(|k| k.zero_in(b)),
                };
                if gone {
                    out.push((mi as u32, li as u32));
                }
            }
        }
        out
    }

    /// These materials without the layers in `off` (see `layers_unseen_in`).
    pub fn without_layers(&self, off: &[(u32, u32)]) -> Materials {
        let mut m = self.clone();
        for (mi, info) in m.list.iter_mut().enumerate() {
            let mut li = 0u32;
            info.layers.retain(|_| {
                let keep = !off.contains(&(mi as u32, li));
                li += 1;
                keep
            });
        }
        m
    }

    /// A digest of how the materials `ids` look (as baked): what baked
    /// pictures are kept by, so only a change to a material an object
    /// shows (and to a layer that shows on it) bakes it again.
    pub fn look_digest(&self, ids: &[u32]) -> String {
        use std::hash::{Hash, Hasher};
        let mut h1 = std::collections::hash_map::DefaultHasher::new();
        let mut h2 = std::collections::hash_map::DefaultHasher::new();
        2u8.hash(&mut h2);
        for &i in ids {
            // Varnish, sheen and the like are material settings in the file,
            // never in the pictures: changing them bakes nothing again.
            let text = self
                .list
                .get(i as usize)
                .map(|m| {
                    let mut m = m.clone();
                    m.optics = Optics::default();
                    format!("{m:?}")
                })
                .unwrap_or_default();
            text.hash(&mut h1);
            text.hash(&mut h2);
        }
        format!("{:016x}{:016x}", h1.finish(), h2.finish())
    }

    /// These materials without the scene's lights named in `off`.
    pub fn without_lights(&self, off: &[String]) -> Materials {
        let mut m = self.clone();
        for i in &mut m.list {
            i.layers.retain(|l| l.light.is_none() || !off.contains(&l.name));
        }
        m
    }

    /// The farthest any of these materials looks for other objects.
    pub fn others_reach(&self, ids: &[u32]) -> f32 {
        ids.iter().filter_map(|&m| self.list.get(m as usize)).map(MaterialInfo::others_reach).fold(0.0, f32::max)
    }

    pub fn from_scene(scene: &Scene) -> Result<Materials> {
        let mut m = Materials::default();
        for (id, data) in &scene.images {
            let img = crate::picture::decode_base64(data).map_err(|e| Error(format!("images.{id}: {e}")))?;
            m.images.insert(id.clone(), img);
        }
        for (id, f) in &scene.meshes {
            let bytes = crate::source::file_bytes(id, &f.data).map_err(|e| Error(format!("meshes.{id}: {e}")))?;
            m.meshes.insert(id.clone(), crate::source::FileBytes { name: f.name.clone().unwrap_or_else(|| id.clone()), bytes });
        }
        for (id, def) in &scene.materials {
            let i = m.list.len() as u32;
            m.list.push(info(id.clone(), def, &format!("materials.{id}"))?);
            m.by_id.insert(id.clone(), i);
        }
        // Inline materials written the same way are one material (named after
        // the first object that has it), so the file does not repeat them.
        fn walk(m: &mut Materials, same: &mut HashMap<String, u32>, obj: &Object, parent: &str) -> Result<()> {
            let path = object_path(parent, &obj.name);
            if let Some(MaterialRef::Inline(def)) = &obj.material {
                let key = serde_json::to_string(def).unwrap_or_default();
                let i = match same.get(&key) {
                    Some(&i) => i,
                    None => {
                        let i = m.list.len() as u32;
                        m.list.push(info(path.clone(), def, &format!("{path}: material"))?);
                        same.insert(key, i);
                        i
                    }
                };
                m.inline.insert(path.clone(), i);
            }
            obj.children.iter().try_for_each(|c| walk(m, same, c, &path))
        }
        let mut same = HashMap::new();
        for obj in &scene.objects {
            walk(&mut m, &mut same, obj, "")?;
        }
        let shared = scene_layers(scene)?;
        if !shared.is_empty() {
            for info in &mut m.list {
                if let Some(l) = shared.iter().find(|l| info.layers.iter().any(|o| o.name == l.name) || (l.name == "wear" && info.wear.is_some()) || (l.name == "dirt" && info.dirt.is_some())) {
                    return Err(Error(format!("settings: the scene's layer {:?} has the same name as a layer of material {:?}: rename one", l.name, info.name)));
                }
                info.layers.extend(shared.iter().cloned());
            }
        }
        Ok(m)
    }

    pub fn id(&self, name: &str) -> std::result::Result<u32, String> {
        self.by_id.get(name).copied().ok_or_else(|| {
            let mut known: Vec<&str> = self.by_id.keys().map(|k| k.as_str()).collect();
            known.sort_unstable();
            format!("unknown material {name:?} (defined: {known:?})")
        })
    }

    pub fn inline_id(&self, object_path: &str) -> Option<u32> {
        self.inline.get(object_path).copied()
    }
}
