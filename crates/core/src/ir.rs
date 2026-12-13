//! The scene IR: plain, serializable data describing a scene.
//!
//! Front ends (the TypeScript API, or anything else) produce this as JSON.
//! The kernel never sees user code, only this document.
//!
//! Version 2 adds scene-level materials, reusable shape definitions (`defs` +
//! `ref` nodes) and optional names on any shape node. Version 1 documents
//! still parse: they are a subset.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const IR_VERSION: u32 = 2;

fn default_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scene {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub settings: Settings,
    /// Named materials, referenced by `material` nodes and objects.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub materials: BTreeMap<String, MaterialDef>,
    /// Reusable shapes, referenced by `ref` nodes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub defs: BTreeMap<String, Node>,
    /// Pictures (PNG or JPEG file bytes, base64), referenced by `picture` nodes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub images: BTreeMap<String, String>,
    /// Mesh files (.glb), referenced by `meshShape` nodes. When the scene is
    /// read, each gets its digest as its id, so what is kept between commands
    /// follows the file's bytes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub meshes: BTreeMap<String, MeshFile>,
    pub objects: Vec<Object>,
    /// What placement did, one sentence per placed object (filled when the scene is read).
    #[serde(skip)]
    pub placed: Vec<String>,
    /// The objects `place` steps moved (paths), for inspect's check that none
    /// ended up buried in another object.
    #[serde(skip)]
    pub moved: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    /// Edge length of one voxel in world units. Smaller means more detail.
    pub voxel_size: Option<f32>,
    /// Used when no voxel size is given: voxels across the largest side of the whole scene.
    pub resolution: Option<u32>,
    /// How far (world units) simplification may move the surface. 0 keeps the full
    /// grid mesh. Default: a quarter of the voxel size.
    pub tolerance: Option<f32>,
    /// Lower-detail versions of every object for far away (see `Object::lods`).
    #[serde(default)]
    pub lods: Option<Vec<f32>>,
    /// Collision shape for every object (see `Object::collision`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collision: Option<String>,
    /// Bake the exact shape's colors and fine bumps into pictures (textures) in
    /// the .glb: `true` picks the picture size from the object's size and detail,
    /// `{"size": n}` sets it (pixels per side). Off by default, on when a material
    /// has a pattern.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub textures: Option<Textures>,
    /// Whether there is a floor at y = 0 (default yes). `false` (a space
    /// station, a scene whose middle is at y = 0): check says nothing floats or
    /// lies below the ground, and drop, settle, ropes and cloth have no floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground: Option<bool>,
    /// The skeleton pose the scene is meant to be seen in (a mech kneeling in
    /// its bay). Placing, ropes, straps, cloth and check then see every skinned
    /// object in this pose, and render and build show it, unless told another
    /// pose ("rest": none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pose: Option<String>,
    /// Layers stacked on every material in the scene, after each material's
    /// own (a night tint over everything, soot near a fire).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<Vec<LayerDef>>,
    /// Lamps whose light is painted onto every surface around them, after
    /// the scene's layers: baked into textures, and seen in renders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lights: Option<Vec<LightDef>>,
}

/// A lamp in `settings.lights`: it brightens the surfaces around it in its
/// color, most where they face it, fading to nothing at `range`. No shadows:
/// it shines through walls.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LightDef {
    /// For `render --layer` and `inspect` (default "light1", "light2", ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where it is (world meters).
    pub at: [f32; 3],
    /// Its color (default white).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// How much it adds next to it, as a share of the surface's own color
    /// (default 1: twice as bright right by it, in its color).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f32>,
    /// How far it reaches, in meters (default 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<f32>,
}

impl Settings {
    /// Whether the scene has a floor at y = 0.
    pub fn has_ground(&self) -> bool {
        self.ground != Some(false)
    }
}

/// The `textures` setting.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Textures {
    On(bool),
    Sized(TextureSize),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextureSize {
    pub size: u32,
}

impl Settings {
    /// None: no textures. Some(None): textures at an automatic size.
    pub fn texture_size(&self) -> Option<Option<u32>> {
        match self.textures {
            None | Some(Textures::On(false)) => None,
            Some(Textures::On(true)) => Some(None),
            Some(Textures::Sized(t)) => Some(Some(t.size)),
        }
    }
}

/// Surface properties. Exported as a glTF PBR material.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct MaterialDef {
    /// Base color "#rrggbb". When absent, the color comes from the surrounding shapes.
    pub color: Option<String>,
    pub metallic: f32,
    pub roughness: f32,
    /// Light the surface gives off "#rrggbb" (screens, lamps, lava). None: no glow.
    pub emissive: Option<String>,
    /// Multiplies the glow; above 1 for very bright lights (needs glTF's
    /// KHR_materials_emissive_strength in viewers).
    pub emissive_strength: f32,
    /// 1 is solid, 0 is invisible (glass, water). Below 1 exports as alpha blending.
    pub opacity: f32,
    /// A surface pattern (wood grain, brushed lines, weave, ...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<PatternDef>,
    /// Worn edges: paint rubbed off where the surface turns sharply outward.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wear: Option<WearDef>,
    /// Dirt gathered in creases and inside corners.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dirt: Option<DirtDef>,
    /// Fills stacked on top (after pattern, wear and dirt), each where its mask says.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<LayerDef>,
    /// A clear varnish over the surface, 0 to 1 (car paint, lacquer, wet
    /// skin): a second, sharper shine. glTF KHR_materials_clearcoat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearcoat: Option<f32>,
    /// How blurry the varnish's shine is, 0 (default) to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearcoat_roughness: Option<f32>,
    /// A soft glow at grazing angles, as on velvet, knit cloth and hair
    /// ("#rrggbb"; black or none: off). glTF KHR_materials_sheen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheen_color: Option<String>,
    /// How wide the sheen spreads, 0 (default) to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheen_roughness: Option<f32>,
    /// How much light passes through, 0 to 1 (glass, water, an eye's cornea),
    /// tinted by the color; the surface still reflects. glTF
    /// KHR_materials_transmission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transmission: Option<f32>,
    /// Index of refraction (default 1.5; water 1.33, a cornea 1.376, diamond
    /// 2.4). glTF KHR_materials_ior.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ior: Option<f32>,
    /// How thick the see-through body is, in meters (0, the default: a thin
    /// sheet). glTF KHR_materials_volume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f32>,
    /// The color light turns inside the body after `attenuation_distance`
    /// meters (default white). glTF KHR_materials_volume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attenuation_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attenuation_distance: Option<f32>,
    /// How strong the plain (not metal) shine is, 0 to 1 (default 1).
    /// glTF KHR_materials_specular.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specular: Option<f32>,
    /// The tint of that shine (default white). glTF KHR_materials_specular.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specular_color: Option<String>,
    /// Light that goes under the surface and comes out nearby, 0 to 1
    /// (skin, wax, marble, leaves). glTF has no extension for it: it is
    /// written to the material's `extras` (see README).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsurface: Option<f32>,
    /// The color that light turns under the surface (red for skin).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsurface_color: Option<String>,
    /// How far the light travels under the surface, in meters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsurface_radius: Option<f32>,
    /// How strands (`strands`) with this material look: hair's own shine.
    /// Written to the material's `extras` (see README).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hair: Option<HairDef>,
}

/// The look of strands: the material's `color` along most of the strand,
/// `roughness` for how wide the shine along it spreads.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HairDef {
    /// The color at the roots ("#rrggbb"; default the material's color).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_color: Option<String>,
    /// The color at the tips (default the material's color).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip_color: Option<String>,
    /// How much each strand's color differs at random, 0 to 1 (default 0.15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variation: Option<f32>,
    /// How rough around the strand, 0 to 1 (default 0.3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radial_roughness: Option<f32>,
    /// A shiny coat, as on animal fur, 0 to 1 (default 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coat: Option<f32>,
}

/// One material layer: what it changes, and where (its mask).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LayerDef {
    /// For `render --layer` and `inspect` (default "layer1", "layer2", ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metallic: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f32>,
    /// A pattern inside the layer (in world space).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<PatternDef>,
    /// 0 to 1 (default 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    /// How high the layer stands, in meters (negative: sunk in). Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bump: Option<f32>,
    /// Where the layer shows (default: everywhere).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<MaskDef>,
    /// How its color meets the color under it: "normal" (default, covers it)
    /// or "multiply" (darkens and tints it, like a stain or a film of dust).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<String>,
    /// On a see-through material: how solid the surface is where the layer
    /// shows, 0 to 1 (like the material's opacity; dirt on glass).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<f32>,
}

/// Where a layer shows.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum MaskDef {
    /// Edges, corners and rims (as `wear`).
    Edges {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        amount: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chips: Option<f32>,
        #[serde(default, rename = "chipSize", skip_serializing_if = "Option::is_none")]
        chip_size: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<u32>,
    },
    /// Creases, seams, inside corners (as `dirt`).
    Crevices {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        amount: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<u32>,
    },
    /// Surfaces facing `direction` (default up), fading out by `angle` degrees (default 60).
    Facing {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<[f32; 3]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        angle: Option<f32>,
    },
    /// Blotches `scale` meters across covering `amount` of the surface.
    Noise {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scale: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        amount: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        softness: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<u32>,
    },
    /// 0 at `from` meters along `axis` (world, default up), 1 at `to`.
    Height {
        from: f32,
        to: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        axis: Option<[f32; 3]>,
    },
    /// Drips `width` meters across and about `length` long, running along
    /// `direction` (default down) on walls and slopes; `amount` how many.
    Streaks {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        amount: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        softness: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<[f32; 3]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<u32>,
        /// Where they start (a mask): each runs from where it shows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Box<MaskDef>>,
    },
    /// Inside a shape (world space), fading out over `fade` meters around it.
    Within {
        shape: Box<Node>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fade: Option<f32>,
    },
    /// Parts that stick out (tips, ears, noses, knobs, rounded edges) or are
    /// thin, at the size `width`: where hands rub and knocks land.
    Exposed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        amount: Option<f32>,
    },
    /// The whole surface (a tint over everything, or to start `and`).
    Everywhere {},
    And { masks: Vec<MaskDef> },
    Or { masks: Vec<MaskDef> },
    Not { mask: Box<MaskDef> },
}

/// Worn edges (all optional).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WearDef {
    /// Color where worn ("#rrggbb"; default a lighter shade of the surface).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metallic: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f32>,
    /// How far from an edge wear reaches, in meters (default 0.003).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// 0 none, 0.5 default, 1 heavy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<f32>,
    /// 1 (default): sharp-edged chips; 0: a soft rubbed fade; between: both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chips: Option<f32>,
    /// Chip size in meters (default 1.5 times `width`).
    #[serde(default, rename = "chipSize", skip_serializing_if = "Option::is_none")]
    pub chip_size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

/// Dirt in creases (all optional).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirtDef {
    /// Dirt color ("#rrggbb"; default a dark gray-brown).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f32>,
    /// How far from a crease dirt reaches, in meters (default 0.01).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// 0 none, 0.5 default, 1 heavy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

/// A material's surface pattern: mixes its color toward `color2` and adds
/// small bumps. Shown by previews of the exact shape and by baked textures.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatternDef {
    /// wood, brushed, spun, fabric, stone, rust, grain or hair.
    pub kind: String,
    /// Second color "#rrggbb" (default: a darker shade of the surface color).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color2: Option<String>,
    /// Roughness where the second color shows (default: the material's; rust 0.95).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness2: Option<f32>,
    /// Feature size in meters (ring, line or thread spacing; speckle size).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
    /// Grain or brushing direction (default up, [0, 1, 0]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<[f32; 3]>,
    /// Bump strength: 0 flat, 1 default, more for deeper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bump: Option<f32>,
    /// How much of the second color shows: 0 none, 0.5 default, 1 nearly all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<f32>,
    /// "part" (default): the pattern sits on each part and turns with it;
    /// "world": one pattern runs through the whole scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
    /// Bricks: a block's [width, height] in meters (default [0.2, 0.065]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f32; 2]>,
    /// Bricks: the mortar's width in meters (default 0.01, or 0.15 of the height when less).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mortar: Option<f32>,
    /// Bricks: how far each other row is shifted, as a share of a block (default 0.5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f32>,
    /// Bricks: how uneven the joints are, 0 (default) to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jitter: Option<f32>,
    /// Bricks: how much the blocks' colors differ, 0 to 1 (default 0.3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vary: Option<f32>,
}

impl Default for MaterialDef {
    fn default() -> Self {
        Self {
            color: None,
            metallic: 0.0,
            roughness: 0.6,
            emissive: None,
            emissive_strength: 1.0,
            opacity: 1.0,
            pattern: None,
            wear: None,
            dirt: None,
            layers: Vec::new(),
            clearcoat: None,
            clearcoat_roughness: None,
            sheen_color: None,
            sheen_roughness: None,
            transmission: None,
            ior: None,
            thickness: None,
            attenuation_color: None,
            attenuation_distance: None,
            specular: None,
            specular_color: None,
            subsurface: None,
            subsurface_color: None,
            subsurface_radius: None,
            hair: None,
        }
    }
}

/// An object's material: the id of a scene material, or an inline definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MaterialRef {
    Id(String),
    Inline(MaterialDef),
}

/// A separate object in the exported file (a glTF node).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Object {
    pub name: String,
    #[serde(default)]
    pub shape: Option<Node>,
    #[serde(default)]
    pub transform: Transform,
    /// Default material for this object's shape (shapes may override it).
    #[serde(default)]
    pub material: Option<MaterialRef>,
    #[serde(default)]
    pub children: Vec<Object>,
    #[serde(default)]
    pub voxel_size: Option<f32>,
    /// Overrides the scene tolerance for this object.
    #[serde(default)]
    pub tolerance: Option<f32>,
    /// Simplify further, past the tolerance, until at most this many triangles remain.
    #[serde(default)]
    pub max_triangles: Option<u32>,
    /// Lower-detail versions for far away, each a share of the full triangle count
    /// (like [0.5, 0.2]); written as glTF MSFT_lod. Default: the scene's `lods`.
    #[serde(default)]
    pub lods: Option<Vec<f32>>,
    /// Collision shape for physics engines: "auto", "box", "sphere", "capsule",
    /// "cylinder", "hull", "mesh" or "none". Written as glTF KHR_physics_rigid_bodies
    /// (a still collider). Default: the scene's `collision`, else none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collision: Option<String>,
    /// Baked picture size (pixels per side) for this object. It also bakes the
    /// object when the scene's textures are automatic (see `textures`).
    #[serde(default)]
    pub texture_size: Option<u32>,
    /// Bake this object (true) or not (false), whatever the scene's `textures`
    /// says, unless the scene sets `textures: false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub textures: Option<bool>,
    /// How many separate pieces the object is meant to have (a pair of eyes: 2).
    /// Inspect warns only when the count differs.
    #[serde(default)]
    pub pieces: Option<u32>,
    /// Objects this one is set into on purpose (frets in a fretboard, a gauge
    /// sunk into a panel), by name or path: check lists those overlaps apart.
    /// On a group, for everything in it; "*": into anything.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub set_into: Vec<String>,
    /// The objects in this group may overlap each other on purpose (layered
    /// armor plates, shingles): check lists those overlaps apart.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub layered: bool,
    /// Set by a chain: `pieces` is the most it may be in (links hang free of each
    /// other where the chain is not pulled tight). Not read from the scene.
    #[serde(skip)]
    pub pieces_up_to: bool,
    /// Bones that deform this object's mesh (rigging spike).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skeleton: Option<Skeleton>,
    /// Name of a bone in the parent object's skeleton. The object then follows that
    /// bone rigidly (a hat on a head) instead of being deformed by the skin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attach: Option<String>,
    /// With `attach`: the object also turns (around `pivot`) to keep pointing at
    /// a point that moves with another bone, like a piston between two bones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aim: Option<Aim>,
    /// Bend with the parent object's skeleton, like clothes on a body. Weights
    /// come from the parent's body under each vertex.
    #[serde(default, skip_serializing_if = "is_false")]
    pub follow_skin: bool,
    /// Where to put the object by what it touches, in order ("on top of the
    /// table", then "against the wall"). The engine works out the position when
    /// it reads the scene; the object moves with its children.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub place: Vec<Place>,
    /// Makes this object a pattern: it is replaced by `count` copies spread at
    /// random over a surface, none overlapping anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scatter: Option<Scatter>,
    /// Makes this object a rope, cable or chain hanging between two points (its
    /// shape is worked out from the placed scene).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rope: Option<Rope>,
    /// Makes this object a flat band wrapped tightly around another object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strap: Option<Strap>,
    /// Makes this object a sheet of cloth that falls onto the scene and lies
    /// over what is under it (a tablecloth, a towel over a rail, a curtain).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloth: Option<Cloth>,
    /// Strands (hair, fur, grass, a brush's bristles, tassels) grown from a
    /// surface, following guide curves. They are drawn as thin curves, not
    /// meshed, and go in the file on a node of their own (see `strands`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strands: Option<StrandsDef>,
    /// Set by a cloth: its worked-out surface in the object's own space, which
    /// its mesh is made from directly. Not read from the scene.
    #[serde(skip)]
    pub cloth_surface: Option<std::sync::Arc<ClothSurface>>,
    /// Set by a rope: the line along its middle as it hangs (world points,
    /// from `from` to `to`), for what is hung on it (`onRope`). Not read from
    /// the scene.
    #[serde(skip)]
    pub rope_line: Option<std::sync::Arc<Vec<[f32; 3]>>>,
    /// Set while the scene is seen in its pose (see `pose`): how this object's
    /// shape is moved by its skeleton (or, for a followSkin object, its
    /// parent's). Not read from the scene.
    #[serde(skip)]
    pub posing: Option<std::sync::Arc<crate::pose::ShapePose>>,
    /// Set while the scene is seen in its pose: the bone's move this attached
    /// object's transform was given, and its transform before. Not read from the scene.
    #[serde(skip)]
    pub posed_from: Option<(glam::Mat4, Transform)>,
}

/// Where an attached object aims (all points in the parent object's space, at rest).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Aim {
    /// The point the object turns around (it moves with the attached bone).
    pub pivot: [f32; 3],
    /// The bone whose point it keeps pointing at.
    pub bone: String,
    /// That point, at rest.
    pub at: [f32; 3],
}

/// A cloth's surface: the middle of the sheet, and half its thickness.
#[derive(Debug, Clone, PartialEq)]
pub struct ClothSurface {
    pub points: Vec<glam::Vec3>,
    pub triangles: Vec<[u32; 3]>,
    pub half: f32,
}

/// A flat sheet of cloth, dropped from where it starts onto the placed scene
/// (world space). It lies over what is under it and hangs down its sides.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Cloth {
    /// Width (along x) and depth (along z) of the flat sheet.
    pub size: [f32; 2],
    /// Where the middle of the flat sheet starts; it falls from there.
    pub at: [f32; 3],
    /// The sheet turned around the up axis before it falls (degrees).
    #[serde(default)]
    pub turn: f32,
    /// How thick the cloth is (default 6 mm, thinner for a cloth with points
    /// closer than 1 cm: at most 0.6 of the spacing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f32>,
    /// How much it grips what it lies on (0: slippery silk, 1: rubbery).
    #[serde(default = "cloth_friction")]
    pub friction: f32,
    /// Held still where it starts: an edge, "back", "front", "left" or "right"
    /// (the -z, +z, -x or +x edge before turning: a curtain), or "corners" (the
    /// two back corners). Default: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    /// With an edge `pin`: only this much of the edge's middle is held (a
    /// short strap or a hook, not a whole rod).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_width: Option<f32>,
    /// Points held still (world, on the flat sheet where it starts): the
    /// sheet's point nearest each (a towel on one hook, an apron on two).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_points: Option<Vec<[f32; 3]>>,
    /// The flat sheet starts hanging straight down from `at` (the middle of
    /// its top edge, its back edge before turning) instead of lying flat.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hang: bool,
    /// Distance between the cloth's points (finer folds, slower). Default: the
    /// longer side / 48.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing: Option<f32>,
    /// How long it falls and settles (seconds, default 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f32>,
    /// A curtain gathered on its rod: the top edge held in even folds over a
    /// shorter width (needs `hang`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gather: Option<Gather>,
    /// Paint on the sheet, in its own flat frame (see `ClothPaint`): it
    /// follows the folds. Does not change how it falls.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paint: Vec<ClothPaint>,
}

/// How a curtain is gathered on its rod.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Gather {
    /// How wide the rod holds it (less than the sheet's width), centered on `at`.
    pub width: f32,
    /// How many folds forward (default: one per 10 cm of `width`, at least 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pleats: Option<u32>,
}

/// Paint on a cloth sheet. `region` is placed in the sheet's own flat frame:
/// x across it (0 in the middle, -width/2 to width/2), y down it (0 on the top
/// or back edge, -depth at the bottom or front edge), z out of its front face
/// (the side facing +z when it hangs before turning, up when it lies flat). The
/// region should reach a little past the cloth's thickness both ways in z
/// (`text(...).shape(0.02)`, a box 0.02 deep), so both faces get it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClothPaint {
    pub region: Node,
    #[serde(default)]
    pub blend: f32,
}

fn cloth_friction() -> f32 {
    0.4
}

/// Strands grown from a surface (`on`), following guide curves: hair, fur,
/// grass, bristles. Everything is in the object's own space. See `strands.rs`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StrandsDef {
    /// The surface the strands grow from (their roots lie on it). Strands are
    /// kept out of it too.
    pub on: Node,
    /// Roots only where this shape is (inside it): the scalp, a patch of lawn.
    #[serde(default, rename = "where", skip_serializing_if = "Option::is_none")]
    pub region: Option<Node>,
    /// Roots thin out over this distance (meters) inside `where`'s edge: a
    /// soft hairline instead of a hard one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade: Option<f32>,
    /// More shapes the strands must stay out of (the rest of a body).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avoid: Option<Node>,
    /// How many strands.
    pub count: u32,
    /// Guide curves, each a list of points from root to tip: the strands
    /// near each guide follow it (blended by distance).
    pub guides: Vec<Vec<[f32; 3]>>,
    /// Points along each strand (default 16).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<u32>,
    /// Width at the root and at the tip, meters (default [0.00012, 0.00003]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<[f32; 2]>,
    /// Length as a share of the guides' (default 1; more goes on straight).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f32>,
    /// Each strand up to this share shorter, at random (default 0.15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_random: Option<f32>,
    /// 0 (default): each strand keeps its own offset from the guides all the
    /// way; 1: the tips meet the guides' own tips (hair pulled into a tail).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gather: Option<f32>,
    /// Clumps: strands pulled together toward their tips, one level per entry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clumps: Vec<ClumpDef>,
    /// Curls or waves along the strands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curl: Option<CurlDef>,
    /// Fine random wiggle, meters, growing toward the tips (default 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frizz: Option<f32>,
    /// A few strands that stray from their clumps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flyaways: Option<FlyawaysDef>,
    /// How far the strands keep out of `on` and `avoid`, meters (default:
    /// the root width).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<f32>,
    /// The strands' material (a scene material's id). Default: the object's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// Another seed gives other random strands (default 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
}

/// One level of clumping.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClumpDef {
    /// How many clumps.
    pub count: u32,
    /// How close the strands come at the tip, 0 to 1 (default 0.8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tightness: Option<f32>,
    /// Where along the strand the clump forms: below 1 early, above 1 late
    /// (default 0.7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<f32>,
    /// Each strand's tightness up to this share less, at random (default 0.3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub random: Option<f32>,
}

/// Curls (round, like a spring) or waves (side to side, `flat`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CurlDef {
    /// How far from its path the strand swings, meters.
    pub radius: f32,
    /// Length of strand per full turn or wave, meters.
    pub every: f32,
    /// 0 (default): a clump curls together; 1: each strand on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub random: Option<f32>,
    /// Waves side to side, along the surface, instead of round curls.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flat: bool,
}

/// Strands that stray from their clumps.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FlyawaysDef {
    /// Share of the strands, 0 to 1.
    pub share: f32,
    /// How far their tips stray, meters.
    pub amount: f32,
}

/// A rope hanging between two points (world space), lying over what is under it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rope {
    pub from: [f32; 3],
    pub to: [f32; 3],
    /// Its length: at least the distance between the ends; more sags more.
    pub length: f32,
    /// The rope's thickness (radius); for a chain, the wire's.
    pub radius: f32,
    /// A chain: each link this long (outside). Default: a smooth rope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<f32>,
    /// For a rope in a skinned object, in a posed scene: the bone each end moves
    /// with. Default: the bone under it when it is on the body, else it stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_bone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_bone: Option<String>,
}

/// A flat band wrapped tightly around an object or part, in a plane.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Strap {
    /// An object, or a part ("barrel#body").
    pub around: String,
    /// A point the band's middle passes through (world space).
    pub at: [f32; 3],
    /// The way the band's plane faces (default up: a level band).
    #[serde(default = "up")]
    pub normal: [f32; 3],
    /// Band width (across), and thickness (out from the object).
    pub width: f32,
    pub thickness: f32,
    /// Space between band and object (default 0: tight).
    #[serde(default)]
    pub gap: f32,
}

fn up() -> [f32; 3] {
    [0.0, 1.0, 0.0]
}

/// Copies of an object spread at random over a surface (`on`, or the ground),
/// each resting on it and none overlapping anything. The same seed always gives
/// the same copies.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scatter {
    pub count: u32,
    /// What they rest on: an object, a group, or a part ("table#top"). Default:
    /// the ground (y = 0), which needs an `area`.
    #[serde(default)]
    pub on: Option<String>,
    /// Where (world x and z): [x0, z0, x1, z1]. Default: all of `on`.
    #[serde(default)]
    pub area: Option<[f32; 4]>,
    /// Least space between copies, and between a copy and anything else.
    #[serde(default)]
    pub gap: f32,
    #[serde(default = "one")]
    pub seed: u32,
    /// Turn each copy a random amount around up (default true).
    #[serde(default = "yes")]
    pub turn: bool,
    /// Place as many as fit instead of failing when not all do.
    #[serde(default)]
    pub fill: bool,
}

fn one() -> u32 {
    1
}
fn yes() -> bool {
    true
}

/// One placement step. Targets are object names or paths ("shop/shelf"), or a
/// named part ("shelf#board_2"). `gap` leaves that much space (default 0: touching).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Place {
    /// Straight down onto the target (lifted above it first when needed).
    OnTop {
        target: String,
        #[serde(default)]
        gap: f32,
        /// What of the object rests on the target: "self" (its own shape, not
        /// its children), a child ("stirrups", or a path below it) or a named
        /// part ("#seat"). Default: all of it. The whole object moves.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<String>,
    },
    /// Along `dir` until it touches the target (backs up when it starts inside it).
    Against {
        target: String,
        dir: [f32; 3],
        #[serde(default)]
        gap: f32,
    },
    /// Out of every target it overlaps: the shortest way, or along `dir`.
    Apart {
        targets: Vec<String>,
        #[serde(default)]
        dir: Option<[f32; 3]>,
        #[serde(default)]
        gap: f32,
    },
    /// Straight down onto whatever is first below it: another object or the ground (y = 0).
    Drop {
        #[serde(default)]
        gap: f32,
    },
    /// Hung under a rope (an object with `rope`), once it hangs: the top
    /// middle of the object's box goes to the rope's underside at `at` (0 at
    /// its `from` end, 1 at its `to` end, by length along it), `gap` lower.
    OnRope {
        rope: String,
        at: f32,
        #[serde(default)]
        gap: f32,
    },
    /// Falls like `drop`, then tips over until it rests steadily (its middle over
    /// what holds it up): a box on its corner falls onto a face, a plank leans on a
    /// wall. Turns the object as well as moving it. Must be the last step.
    Settle {},
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// A tree of bones in the object's local space (rigging spike).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Skeleton {
    /// Parents come before their children.
    pub bones: Vec<Bone>,
    /// How far (in the object's units) a bone's influence reaches past its bound
    /// parts. Default: 8 voxels. Bones may override it.
    pub blend: Option<f32>,
    /// Rounds of weight smoothing along the mesh after weights are computed
    /// (0 = none). Softens bends where parts meet.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub smooth: u32,
    /// Default rest orientation of every bone (bones may override it).
    pub orient: Orient,
    /// Named poses, for previews now and animation keys later.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub poses: BTreeMap<String, BTreeMap<String, BonePose>>,
    /// Softer bends along chains of bones (tentacles, tails, necks): each
    /// bone's blend is at least this share of its length (0 to 1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chain_blend: Option<f32>,
    /// Named animations made of the poses: each key a time (seconds) and a pose
    /// name ("rest" for the rest pose). Exported as glTF animations.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub clips: BTreeMap<String, Clip>,
}

/// An animation: poses at times, played in between (see [`Ease`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Clip {
    pub keys: Vec<ClipKey>,
    /// The clip repeats: its last key leads back into its first, so the motion
    /// runs on through the seam (give the last key the first key's pose).
    #[serde(default, rename = "loop", skip_serializing_if = "is_false")]
    pub looped: bool,
    #[serde(default)]
    pub ease: Ease,
}

/// A clip's key: (time in seconds, pose name).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipKey(pub f32, pub String);

/// How a clip moves between its keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ease {
    /// A smooth curve through the keys (no stop at each one), sampled 30 times a second.
    #[default]
    Smooth,
    /// Straight from key to key.
    Linear,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Bone {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// The joint: the point the bone rotates around.
    pub head: [f32; 3],
    /// The far end. Only used to measure distances for skin weights and to draw the bone.
    pub tail: [f32; 3],
    /// Named shape parts this bone moves. Empty: the bone's influence is decided by
    /// distance to the bone alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
    /// Overrides the skeleton's `orient` for this bone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orient: Option<Orient>,
    /// Degrees of twist around the bone's length, turning its X and Z axes.
    /// Only for `orient: "bone"`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub roll: f32,
    /// Overrides the skeleton's `blend` for this bone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<f32>,
    /// How strongly this bone pulls where its influence overlaps other bones'
    /// (default 1). 2 pulls twice as hard; 0.5 half as hard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f32>,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// How a bone's rest frame is turned. It decides the axes that pose rotations use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Orient {
    /// Same axes as the object: "rotate Z" turns around the object's Z axis.
    #[default]
    Object,
    /// Y points from head to tail (as in Blender). X and Z follow, turned by `roll`.
    Bone,
}

/// A bone's change from its rest pose, relative to its parent.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct BonePose {
    /// Degrees around X then Y then Z, around the bone's head, in the bone's own
    /// axes (the object's axes unless the bone uses `orient: "bone"`).
    pub rotate: [f32; 3],
    pub translate: [f32; 3],
    /// Degrees around the bone's own length (head to tail, right-hand rule), done
    /// before `rotate`: a wing lowered with `rotate` and turned along itself.
    #[serde(skip_serializing_if = "is_zero")]
    pub twist: f32,
    /// Where this bone's tail goes (reaching): a point in the object's space, or
    /// "rest" to stay where it is without the pose (a foot planted while the hips
    /// move). The bones up its chain turn to get it there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reach: Option<Reach>,
    /// How many bones bend for the reach, counting this one (default 2).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chain: Option<u32>,
    /// A point (object space) the middle joints (elbow, knee) bend toward.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pole: Option<[f32; 3]>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum Reach {
    Point([f32; 3]),
    Keep(ReachWord),
}

// Read by hand for a clear message ("Rest" or a typo would otherwise give a bare
// "did not match any variant").
impl<'de> Deserialize<'de> for Reach {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        if let Some(a) = v.as_array() {
            let n: Vec<f32> = a.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect();
            if n.len() == 3 && a.len() == 3 && n.iter().all(|x| x.is_finite()) {
                return Ok(Reach::Point([n[0], n[1], n[2]]));
            }
        }
        if v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("rest")) {
            return Ok(Reach::Keep(ReachWord::Rest));
        }
        Err(serde::de::Error::custom(format!("reach must be a point [x, y, z] or \"rest\", got {v}")))
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReachWord {
    /// Where the bone's tail is at rest.
    Rest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Transform {
    pub translate: [f32; 3],
    /// Euler angles in degrees, applied around X, then Y, then Z (world axes).
    pub rotate: [f32; 3],
    pub scale: [f32; 3],
}

impl Default for Transform {
    fn default() -> Self {
        Self { translate: [0.0; 3], rotate: [0.0; 3], scale: [1.0; 3] }
    }
}

/// One picture of a `picture` node and where it is thrown from.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PictureView {
    /// Key in the scene's `images`.
    pub image: String,
    /// Where the projector stands and the point it aims at.
    pub from: [f32; 3],
    pub toward: [f32; 3],
    /// Which way is up in the picture (default +Y, or -Z when aiming straight down).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<[f32; 3]>,
    /// The picture's width in meters (at `toward`'s distance when `perspective`).
    pub width: f32,
    /// Its height (default: from the picture's own proportions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    /// Spread from `from` like a real projector (default: straight, parallel).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub perspective: bool,
}

/// A mesh file in the scene's `meshes`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MeshFile {
    /// What it is called, for messages and `inspect` (its file name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The file's bytes, base64.
    pub data: String,
}

/// One node of a shape tree: an operation plus an optional name.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    /// A label for this part ("hand_l"). Shown in errors and inspect reports.
    /// Names need not be unique: a reused shape appears once per use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(flatten)]
    pub kind: NodeKind,
}

impl From<NodeKind> for Node {
    fn from(kind: NodeKind) -> Self {
        Node { name: None, kind }
    }
}

/// A band's edge angle (degrees): one angle, or [along the axis (meters
/// from the center), degrees] points the edge follows (held past the ends).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BandAngle {
    One(f32),
    Along(Vec<[f32; 2]>),
}

/// A size or amount given as one number or one per axis.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OneOrThree {
    One(f32),
    Three([f32; 3]),
}

/// What a warp brush does (see `warp.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BrushKind {
    /// Moves points by `by` (a vector) where the weight is 1.
    Move,
    /// Scales away from `at` by `by` (one factor or one per brush axis).
    Scale,
    /// Moves the surface out along its normal by `by` meters (in, if negative).
    Swell,
}

/// One brush of a `warp`: it acts inside a soft ball (an egg shape with one
/// radius per axis) around `at`, fully in the middle, fading to nothing at
/// the edge.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WarpBrush {
    pub kind: BrushKind,
    pub at: [f32; 3],
    pub radius: OneOrThree,
    pub by: OneOrThree,
    /// Degrees (around X, then Y, then Z): turns the brush's axes (its
    /// radii and a scale's factors).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<[f32; 3]>,
}

/// All primitives are centered at the origin.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum NodeKind {
    // ---- primitives ----
    Sphere { radius: f32 },
    /// Full size (not half size). `round` rounds the edges without growing the box.
    Box {
        size: [f32; 3],
        #[serde(default)]
        round: f32,
    },
    /// Along the Y axis.
    Cylinder {
        radius: f32,
        height: f32,
        #[serde(default)]
        round: f32,
    },
    /// A rounded segment. With `radius_end`, the radius changes linearly from
    /// `radius` at `from` to `radius_end` at `to` (a "round cone").
    Capsule {
        from: [f32; 3],
        to: [f32; 3],
        radius: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        radius_end: Option<f32>,
    },
    /// Capped cone along the Y axis.
    Cone { bottom_radius: f32, top_radius: f32, height: f32 },
    /// Lies in the XZ plane. With `arc_degrees` < 360, only an arc of the ring,
    /// centered on the +Z direction, with round end caps.
    Torus {
        major_radius: f32,
        minor_radius: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        arc_degrees: Option<f32>,
    },
    Ellipsoid { radii: [f32; 3] },
    /// A closed polygon in the XY plane (`[x, y]` corners, either winding), extruded
    /// along Z from -depth/2 to depth/2. `round` rounds the top and bottom rims.
    Extrude {
        points: Vec<[f32; 2]>,
        depth: f32,
        #[serde(default)]
        round: f32,
    },
    /// A flat drawing in the XY plane, pushed from -depth/2 to depth/2 along Z:
    /// `lines` are runs of `[x, y, radius]` points (one point is a dot), `fills`
    /// filled areas, each a list of closed outlines (a hole runs the other way
    /// round; inside is where they wind around a nonzero number of times, as in
    /// fonts). For painting lines, scrolls, patterns and lettering on a face.
    Drawing {
        #[serde(default)]
        lines: Vec<Vec<[f32; 3]>>,
        #[serde(default)]
        fills: Vec<Vec<Vec<[f32; 2]>>>,
        /// Shared fills (a font's letters), each stored once and placed by `placed`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        glyphs: Vec<Vec<Vec<[f32; 2]>>>,
        /// `[glyph, [a, b, c, d, e, f]]`: one more fill, `glyphs[glyph]` with each
        /// point `[x, y]` moved to `[a x + c y + e, b x + d y + f]`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        placed: Vec<(u32, [f32; 6])>,
        depth: f32,
    },
    /// A drawing thrown onto the painted shape like a slide projector: only on
    /// the first surface it meets and only where that faces it (a paint region
    /// only: `paint`'s region, maybe under `color` or `material`). The drawing's
    /// x runs right and y up as seen from `from`; its origin lands on `toward`.
    Sticker {
        #[serde(default)]
        lines: Vec<Vec<[f32; 3]>>,
        #[serde(default)]
        fills: Vec<Vec<Vec<[f32; 2]>>>,
        /// Shared fills, as in `Drawing`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        glyphs: Vec<Vec<Vec<[f32; 2]>>>,
        /// Placed shared fills, as in `Drawing`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        placed: Vec<(u32, [f32; 6])>,
        from: [f32; 3],
        toward: [f32; 3],
        /// Up in the drawing (default +Y, or -Z when aiming straight down).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        up: Option<[f32; 3]>,
        /// Angle (degrees) between the surface and the projector's direction
        /// past which the sticker stops (default 80).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fade: Option<f32>,
    },
    /// A closed profile of `[radius, height]` corners, spun around the Y axis.
    Revolve { points: Vec<[f32; 2]> },
    /// Triangles (`[a, b, c]` indices into `points`) made `thickness` thick: every
    /// point within half the thickness of one. A cloth's shape.
    Sheet {
        points: Vec<[f32; 3]>,
        triangles: Vec<[u32; 3]>,
        thickness: f32,
        /// When the points are a grid over the flat sheet (a cloth's):
        /// [columns, rows, width, depth]. Needed for `paint`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flat: Option<[f32; 4]>,
        /// Paint in the sheet's own flat frame (see `ClothPaint`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        paint: Vec<ClothPaint>,
    },

    /// The triangles of a mesh file (a key in the scene's `meshes`) as a
    /// solid: inside where the surface winds around a point (see
    /// `source.rs`). `node`: only that node of the file (a name or path) and
    /// what hangs under it. `look` (default true): the file's own colors,
    /// roughness and bumps go onto the surface where it lies on the file's.
    MeshShape {
        file: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        look: Option<bool>,
        /// Meters: where another shape joins or cuts the file's surface, the
        /// file's look hands over to the other shape's over this width
        /// (default 0.002).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        look_blend: Option<f32>,
        /// No file's look inside this shape (in the file's own frame): the
        /// surface shows its own material there.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        look_off: Option<Box<Node>>,
        /// Meters: the look comes back over this width outside `lookOff`
        /// (default 0.005).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        look_off_fade: Option<f32>,
    },

    // ---- combinations ----
    Union {
        children: Vec<Node>,
        #[serde(default)]
        smooth: f32,
    },
    Intersect {
        children: Vec<Node>,
        #[serde(default)]
        smooth: f32,
    },
    Subtract {
        base: Box<Node>,
        cuts: Vec<Node>,
        #[serde(default)]
        smooth: f32,
    },

    // ---- space operations ----
    Transform {
        child: Box<Node>,
        #[serde(default)]
        translate: Option<[f32; 3]>,
        /// Degrees, around X then Y then Z.
        #[serde(default)]
        rotate: Option<[f32; 3]>,
        #[serde(default)]
        scale: Option<[f32; 3]>,
    },
    /// Folds space so the child appears on both sides of each listed axis plane ("x", "xz", ...).
    Mirror { child: Box<Node>, axes: String },
    /// Finite grid repetition, centered on the origin.
    Repeat { child: Box<Node>, spacing: [f32; 3], count: [u32; 3] },
    /// `count` copies around the Y axis, evenly spaced; copy 0 is the child itself.
    RadialRepeat { child: Box<Node>, count: u32 },
    /// Cuts away the part of the child where dot(p, normal) > offset (`normal` is
    /// normalized first, so `offset` is a distance).
    Slice {
        child: Box<Node>,
        normal: [f32; 3],
        #[serde(default)]
        offset: f32,
    },
    /// Twist around the Y axis.
    Twist { child: Box<Node>, degrees_per_unit: f32 },
    /// Bend in the XY plane, along X.
    Bend { child: Box<Node>, degrees_per_unit: f32 },
    /// Soft push and pull: brushes that move, scale or swell the child's
    /// surface inside soft balls, one after the other (see `warp.rs`).
    Warp { child: Box<Node>, brushes: Vec<WarpBrush> },

    // ---- surface operations ----
    /// Grows the surface outward by `radius`, rounding all edges.
    Round { child: Box<Node>, radius: f32 },
    /// Hollows the shape, keeping a wall of `thickness` inside the original surface.
    Shell { child: Box<Node>, thickness: f32 },
    /// Pushes the surface in and out with smooth noise.
    Displace {
        child: Box<Node>,
        amplitude: f32,
        frequency: f32,
        #[serde(default)]
        seed: u32,
    },
    /// A thin shell lying on the child's surface (from `gap` to `gap +
    /// thickness` off it), only over a range of angles around an axis through
    /// `center`: eyelids, visors, shells, straps. Angles in degrees, measured
    /// from `zero` the way a rotation about `axis` turns (right hand).
    Band {
        child: Box<Node>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        center: Option<[f32; 3]>,
        axis: [f32; 3],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zero: Option<[f32; 3]>,
        from: BandAngle,
        to: BandAngle,
        thickness: f32,
        #[serde(default)]
        gap: f32,
        #[serde(default)]
        round: f32,
        /// Only between these positions along the axis (meters from `center`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        span: Option<[f32; 2]>,
    },

    // ---- appearance ----
    /// Colors the subtree. Inner colors take precedence over outer ones.
    Color { child: Box<Node>, color: String },
    /// Assigns a scene material to the subtree. Inner materials take precedence.
    Material { child: Box<Node>, material: String },
    /// Colors the child's surface where it is inside `region` (with the region's
    /// own color and material) without changing the shape. `blend` fades the
    /// border over that distance (0: a sharp line).
    Paint {
        child: Box<Node>,
        region: Box<Node>,
        #[serde(default)]
        blend: f32,
        /// Meters: a soft edge. The region's whole look (color, material,
        /// pattern, and a mesh file's look under it) fades out over this
        /// width beyond the region, not only its color. Not with `blend`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        feather: Option<f32>,
        /// Meant to cover the faces it lies on (tape, a decal): inspect does
        /// not warn that a thin slab of it lies flat along a face.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cover: bool,
    },
    /// Lays pictures on the child's surface, each thrown from a point like a
    /// slide projector: only on surfaces facing it (fading with the angle) and
    /// not on what something else hides from it. With several views, each spot
    /// takes its color mostly from the view that sees it most squarely.
    Picture {
        child: Box<Node>,
        views: Vec<PictureView>,
        /// Only inside this shape (in the child's frame).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        region: Option<Box<Node>>,
        /// Only on surfaces of this material.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        material: Option<String>,
        /// Angle (degrees) between the surface and the projector's direction at
        /// which the picture is gone (default 80).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fade: Option<f32>,
        /// 0 to 1 (default 1).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opacity: Option<f32>,
        /// Where the picture covers the surface, this roughness (default: the surface's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        roughness: Option<f32>,
        /// Where the picture covers the surface, this metalness (default: the surface's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        metallic: Option<f32>,
        /// "world": the views are placed in the world (cameras from `guides`),
        /// not in the painted shape's frame (default "shape").
        #[serde(default, skip_serializing_if = "Option::is_none")]
        space: Option<String>,
    },

    // ---- sitting on a surface (inside one object) ----
    /// The child built on a flat floor (height 0 along `-dir`), laid on
    /// `target`'s top surface: each point raised by the surface's height under it.
    /// `target` is only measured, not drawn.
    OnSurface {
        child: Box<Node>,
        target: Box<Node>,
        /// The way down (default [0, -1, 0]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dir: Option<[f32; 3]>,
    },
    /// The child moved along `dir` (default down) until it touches `target`,
    /// `gap` away; with `align`, first turned so its up stands square on the
    /// surface under its middle. `target` is only measured, not drawn.
    DropOnto {
        child: Box<Node>,
        target: Box<Node>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dir: Option<[f32; 3]>,
        #[serde(default)]
        gap: f32,
        #[serde(default)]
        align: bool,
    },

    // ---- reuse ----
    /// Uses the shape defined in `defs` under this id.
    Ref { def: String },
}

impl NodeKind {
    pub fn op_name(&self) -> &'static str {
        match self {
            NodeKind::Sphere { .. } => "sphere",
            NodeKind::Box { .. } => "box",
            NodeKind::Cylinder { .. } => "cylinder",
            NodeKind::Capsule { .. } => "capsule",
            NodeKind::Cone { .. } => "cone",
            NodeKind::Torus { .. } => "torus",
            NodeKind::Ellipsoid { .. } => "ellipsoid",
            NodeKind::Extrude { .. } => "extrude",
            NodeKind::Drawing { .. } => "drawing",
            NodeKind::Sticker { .. } => "sticker",
            NodeKind::OnSurface { .. } => "onSurface",
            NodeKind::DropOnto { .. } => "dropOnto",
            NodeKind::Revolve { .. } => "revolve",
            NodeKind::Sheet { .. } => "sheet",
            NodeKind::MeshShape { .. } => "meshShape",
            NodeKind::RadialRepeat { .. } => "radialRepeat",
            NodeKind::Slice { .. } => "slice",
            NodeKind::Union { .. } => "union",
            NodeKind::Intersect { .. } => "intersect",
            NodeKind::Subtract { .. } => "subtract",
            NodeKind::Transform { .. } => "transform",
            NodeKind::Mirror { .. } => "mirror",
            NodeKind::Repeat { .. } => "repeat",
            NodeKind::Twist { .. } => "twist",
            NodeKind::Bend { .. } => "bend",
            NodeKind::Warp { .. } => "warp",
            NodeKind::Round { .. } => "round",
            NodeKind::Shell { .. } => "shell",
            NodeKind::Displace { .. } => "displace",
            NodeKind::Band { .. } => "band",
            NodeKind::Color { .. } => "color",
            NodeKind::Material { .. } => "material",
            NodeKind::Paint { .. } => "paint",
            NodeKind::Picture { .. } => "picture",
            NodeKind::Ref { .. } => "ref",
        }
    }
}
