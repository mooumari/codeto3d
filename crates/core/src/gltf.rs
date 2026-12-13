//! Binary glTF 2.0 (.glb) writer.

use std::collections::HashMap;

use glam::{Mat4, Quat, Vec3};
use serde_json::{json, Value};

use crate::material::Materials;
use crate::{euler_quat, transform_matrix, BuiltObject, Error, Result};

/// The largest automatic texture size (pixels per side).
/// Bigger pictures make big files that viewers load slowly; ask for a size to
/// go past this.
const AUTO_TEXTURE_MAX: u32 = 1024;
/// Materials smoother than this get 16-bit vertex normals in the file (others 8).
const SHINY_ROUGHNESS: f32 = 0.3;

struct Builder<'a> {
    mats: &'a Materials,
    /// Export every skeleton frozen in this pose: meshes deformed, no skins.
    pose: Option<&'a str>,
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    nodes: Vec<Value>,
    meshes: Vec<Value>,
    materials: Vec<Value>,
    skins: Vec<Value>,
    /// Each written skeleton with clips: its joint nodes and its rig (for animations).
    clip_rigs: Vec<(Vec<usize>, crate::rig::Rig)>,
    /// Nodes that must sit at the scene root: skinned meshes (glTF ignores their
    /// parents' transforms, and the validator warns if they have any).
    extra_roots: Vec<usize>,
    /// (scene material, uniform color as sRGB bytes or None for vertex colors,
    /// baked textures as (color, normal, metal/rough) texture indices) -> glTF material.
    material_index: HashMap<(u32, Option<[u8; 3]>, Option<(usize, usize, usize)>), usize>,
    /// Bake textures: None off, Some(None) automatic size, Some(Some(n)) n pixels.
    textures: Option<Option<u32>>,
    images: Vec<Value>,
    gl_textures: Vec<Value>,
    /// glTF extensions the file uses.
    extensions: std::collections::BTreeSet<&'static str>,
    /// The ones a viewer must know to read the file at all.
    required: std::collections::BTreeSet<&'static str>,
    /// Every object's shape placed in the world, with its world box: wear and
    /// dirt baked on one object see the objects next to it (as `render` does).
    placed: Vec<crate::bake::Placed>,
    /// Half the diagonal of the box around every placed object: how far baked
    /// cracks darken (see `light::ambient_occlusion`), as in the field preview.
    ao_scale: f32,
    /// Pictures laid on surfaces (from `placed`).
    pictures: Option<crate::picture::Pictures>,
    /// Color pictures whose alpha says how solid each pixel is.
    alpha_textures: std::collections::HashSet<usize>,
    /// Meshes already written, by the field they were made from: copies built
    /// once (scattered copies, look-alikes) share one mesh in the file.
    /// (Its mesh, and its lower-detail meshes.)
    /// With textures, only copies whose pictures do not depend on where they
    /// sit (see `bake_depends_on_place`), keyed by their picture size too.
    /// With textures, copies whose pictures look alike where they sit share
    /// too (see `Plan::share`).
    shared_meshes: HashMap<MeshKey, (usize, Vec<usize>)>,
    /// How each textured object bakes where it sits (see `plan_all`).
    plans: HashMap<PrepKey, Plan>,
    /// Accessors already written, by a hash of their bytes and how they are
    /// read: (how they are read, where the bytes start, accessor).
    same_accessors: HashMap<u64, Vec<(String, usize, usize)>>,
    /// Pictures already written (bytes and type) -> texture index.
    same_pictures: HashMap<(Vec<u8>, String), usize>,
    /// Simple collision shapes (KHR_implicit_shapes, listed once for the file).
    implicit_shapes: Vec<Value>,
    /// Collision meshes already written, by the field they were made from
    /// (copies share them), and whether it is the hull or the shape's own.
    collision_meshes: HashMap<(*const crate::mesh::Field, bool), usize>,
    /// Meshes shaded and pictures baked ahead, all objects at once (see
    /// `prepare_all`), taken by `mesh` when it gets to each.
    prepared: HashMap<PrepKey, Prepared>,
    /// Bytes each object added to the file: (path, mesh bytes, picture bytes).
    costs: Vec<(String, usize, usize)>,
    /// Picture bytes written so far (to split an object's bytes into mesh and pictures).
    picture_bytes: usize,
}

/// Which `mesh` call a prepared mesh is for: the object, the field it was made
/// from, its picture size and where it sits.
pub(crate) type PrepKey = (String, usize, Option<u32>, [u32; 16]);

/// Which written mesh a copy can reuse: what it was made from, its picture
/// size, and its share of baked pictures (see `Plan::share`; 0 without).
type MeshKey = (ShareKey, Option<u32>, u32);

/// How one textured object bakes its pictures where it sits.
#[derive(Clone)]
pub(crate) struct Plan {
    /// Its materials without the scene's lights that add next to nothing on
    /// it (None: the scene's materials as they are).
    pub(crate) mats: Option<std::sync::Arc<Materials>>,
    /// What it bakes depends on where it sits (see `bake_depends_on_place`).
    pub(crate) placed: bool,
    /// Copies (made from one field) with the same share bake once and share
    /// their mesh: 0 when their pictures do not depend on where they sit, or
    /// the same number when they look alike where they sit (`bake::Look`).
    /// None: its own pictures.
    pub(crate) share: Option<u32>,
}

pub(crate) fn prep_key(obj: &BuiltObject, world: Mat4) -> PrepKey {
    (obj.path.clone(), std::sync::Arc::as_ptr(&obj.field) as usize, obj.texture_size, world.to_cols_array().map(f32::to_bits))
}

/// An object's mesh with crease-split normals, and (with textures) its patch
/// layout and baked pictures: what `mesh` writes.
struct Prepared {
    shaded: crate::mesh::Mesh,
    source: Vec<u32>,
    t_shade: f64,
    baked: Option<Baking>,
}

struct Baking {
    size: u32,
    u: crate::uv::Unwrapped,
    pictures: Pictures,
    t_unwrap: f64,
    t_bake: f64,
}

/// What preparing an object reads (shared by the threads that prepare objects
/// at once).
struct Ctx<'a> {
    mats: &'a Materials,
    pose: Option<&'a str>,
    textures: Option<Option<u32>>,
    placed: &'a [crate::bake::Placed],
    ao_scale: f32,
    pictures: Option<&'a crate::picture::Pictures>,
    plans: &'a HashMap<PrepKey, Plan>,
}

impl Ctx<'_> {
    /// Where an object's baked pictures are kept: none when its surface is not
    /// kept. Keyed by its whole surface (shape, colors, materials, paint), its
    /// picture size, place and pose, and, when dirt looks around, by the shapes
    /// of the neighbors it can see (`near`): only their distance fields, so a
    /// sticker or a color on a neighbor bakes nothing again here.
    ///
    /// The materials count as they show here (`mats`: without the lights
    /// and layers that show nowhere on it): raising a band of soot on a
    /// locomotive's boiler baked the wheels and buffers below it again.
    fn baked_key(&self, obj: &BuiltObject, mats: &Materials, size: u32, world: Mat4, near: &[usize], boost: &[f32]) -> Option<std::path::PathBuf> {
        let own = obj.kept.as_ref()?;
        let own = match &obj.look_key {
            Some(look) => format!("{look} {}", mats.look_digest(&obj.named_materials)),
            None => own.to_string_lossy().to_string(),
        };
        let mut parts: Vec<Vec<u8>> = vec![
            // (The patch layout: patches with detail laid larger.)
            b"baked pictures 3".to_vec(),
            boost.iter().flat_map(|b| b.to_le_bytes()).collect(),
            own.as_bytes().to_vec(),
            size.to_le_bytes().to_vec(),
            world.to_cols_array().iter().flat_map(|x| x.to_le_bytes()).collect(),
            self.pose.unwrap_or("").as_bytes().to_vec(),
        ];
        for &i in near {
            let p = &self.placed[i];
            parts.push(p.digest().to_le_bytes().to_vec());
            parts.push(p.world.to_cols_array().iter().flat_map(|x| x.to_le_bytes()).collect());
        }
        let refs: Vec<&[u8]> = parts.iter().map(|p| p.as_slice()).collect();
        crate::kept::key(&refs)
    }

    fn prepare(&self, obj: &BuiltObject, world: Mat4) -> Prepared {
        let t_shade = crate::Watch::start();
        let (shaded, source) = obj.shaded();
        let t_shade = t_shade.secs();
        // Baked textures: cut the mesh into flat patches, paint the exact shape
        // onto them, and use the patch layout as UVs.
        // Plain objects (no pattern, layer or picture on them) keep plain
        // material colors even when other objects bake.
        let mut baked = None;
        let plan = self.plans.get(&prep_key(obj, world));
        let mats: &Materials = plan.and_then(|p| p.mats.as_deref()).unwrap_or(self.mats);
        let placed = plan.map_or_else(|| crate::bake_depends_on_place(obj, mats).is_some(), |p| p.placed);
        if let (Some(size), false, true) = (self.textures, shaded.indices.is_empty(), obj.textured) {
            let chosen = obj.texture_size.or(size);
            let tt = crate::Watch::start();
            let texels = crate::bake::texel_plan(&shaded, &obj.field, mats, obj.texel_cell, obj.sticker_cell, chosen, AUTO_TEXTURE_MAX);
            let asked = texels.size;
            let mut u = crate::uv::unwrap_boosted(&shaded, asked, &texels.boost);
            // A size asked for (textureSize) is kept when the patches are many
            // and small (thousands of needle clusters, each its own patch):
            // they lie closer and come out smaller, which costs detail but not
            // a picture four times as big and four times as slow to paint.
            // So are plain ones' (one look, only light and shade on it, which
            // changes slowly): 666 plain steel piano strings took a
            // 2048-pixel picture for their many small patches.
            if u.is_none() && (chosen.is_some() || texels.plain) {
                u = crate::uv::unwrap_tight_boosted(&shaded, asked, &texels.boost);
                if let (Some(t), false) = (&u, chosen.is_none()) {
                    eprintln!(
                        "note: {}: its {} surface patches are small for a {asked}-pixel texture: packed tight, about {:.0} pixels across each (fine detail on them blurs). A bigger .textureSize() gives them more",
                        obj.path, t.charts, t.patch_pixels
                    );
                }
            }
            // Too small a picture for its patches: twice as big, until they fit.
            let mut size = asked;
            while u.is_none() && size < 8192 {
                size = (size * 2).min(8192);
                u = crate::uv::unwrap_boosted(&shaded, size, &texels.boost);
            }
            let fitted = size;
            // Patches are laid whole: one with a few letters on it grows all
            // over, and the rest shrink to fit. While the letters come out
            // much coarser than planned, a picture twice as big (automatic
            // sizes only, up to the cap).
            while let (true, Some(t)) = (texels.auto && size < AUTO_TEXTURE_MAX, &u) {
                match crate::bake::boosted_density(t, size, &texels) {
                    Some((got, planned)) if got < planned * 0.7 => {
                        size *= 2;
                        match crate::uv::unwrap_boosted(&shaded, size, &texels.boost) {
                            Some(t) => u = Some(t),
                            None => break,
                        }
                    }
                    _ => break,
                }
            }
            if let (Some(t), true) = (&u, std::env::var_os("CODETO3D_TEXEL_DEBUG").is_some()) {
                eprintln!("texel layout {}: size {size}, {} patches, {:?} (got, planned px per unit on boosted)", obj.path, t.charts, crate::bake::boosted_density(t, size, &texels));
            }
            match u {
                None => eprintln!("warning: {}: its surface is cut into too many small patches to paint even an 8192-pixel picture; exported without textures", obj.path),
                Some(u) => {
                    if fitted != asked {
                        eprintln!(
                            "note: {}: a {asked}-pixel texture is too small for its {} surface patches (they would blur to flat color); used {fitted} pixels",
                            obj.path, u.charts
                        );
                    }
                    let t_unwrap = tt.secs();
                    // How far dirt looks around for other objects (see pattern::weather),
                    // and which objects it can see from this surface.
                    let reach = mats.others_reach(&obj.surface_materials);
                    // Cracks between this object and its neighbors darken too (as
                    // far as the preview's ambient occlusion looks), when the
                    // pictures are made for this one place anyway: pictures shared
                    // by scattered copies darken only their own cracks.
                    let ao_reach = if placed { self.ao_scale * 0.1 } else { 0.0 };
                    let reach = reach.max(ao_reach);
                    let me = (reach > 0.0 && self.pose.is_none()).then(|| self.placed.iter().find(|p| p.path == obj.path)).flatten();
                    let list = match me {
                        Some(_) => crate::bake::near_list(self.placed, &obj.path, &shaded, world, obj.field.cell_size() * world_scale(world), reach),
                        None => Vec::new(),
                    };
                    // The pictures kept from before: the same surface, size, place
                    // and pose, and (when dirt looks around) the same neighbors.
                    if std::env::var_os("CODETO3D_KEY_DEBUG").is_some() {
                        let names: Vec<String> = list.iter().map(|&i| format!("{} {:08x}", self.placed[i].path, self.placed[i].digest() as u32)).collect();
                        eprintln!("bake {}: reach {reach}, own {:?}, near {names:?}", obj.path, obj.kept.as_ref().map(|k| k.file_name().map(|f| f.to_string_lossy().to_string())));
                    }
                    let kept_at = self.baked_key(obj, mats, size, world, &list, &texels.boost);
                    let pictures = match kept_at.as_deref().and_then(crate::kept::load_bytes).and_then(|b| Pictures::read(&b)) {
                        Some(p) => p,
                        None => {
                            let near = me.and_then(|me| crate::bake::neighbors(self.placed, &list, me.bounds, reach));
                            let baked = crate::bake::bake(&u, &obj.field, mats, size, world, near.as_ref(), self.pictures, self.ao_scale);
                            let p = Pictures {
                                base: match &baked.alpha {
                                    // How solid each pixel is rides in the color picture's alpha.
                                    Some(a) => (crate::bake::png_rgba(&baked.base, a, size), true),
                                    None => (crate::bake::jpeg_rgb(&baked.base, size), false),
                                },
                                normal: crate::bake::normal_picture(&baked.normal, size),
                                metal_rough: crate::bake::png_rgb(&baked.metal_rough, size),
                            };
                            if let Some(at) = &kept_at {
                                crate::kept::save_bytes(at, &p.write());
                            }
                            p
                        }
                    };
                    let t_bake = tt.secs() - t_unwrap;
                    baked = Some(Baking { size, u, pictures, t_unwrap, t_bake });
                }
            }
        }
        Prepared { shaded, source, t_shade, baked }
    }
}

/// How much `world` scales lengths (on average over the axes).
fn world_scale(world: Mat4) -> f32 {
    glam::Mat3::from_mat4(world).determinant().abs().cbrt().max(1e-12)
}

impl Builder<'_> {
    /// One glTF animation per clip name: every bone of every skeleton that has
    /// the clip gets a rotation and a translation channel (bones a pose leaves
    /// alone at their rest), sampled as the clip's `ease` says.
    fn animations(&mut self) -> Vec<Value> {
        let names: std::collections::BTreeSet<String> = self.clip_rigs.iter().flat_map(|(_, r)| r.clips.keys().cloned()).collect();
        let rigs = std::mem::take(&mut self.clip_rigs);
        let mut out = Vec::new();
        for name in names {
            let mut samplers = Vec::new();
            let mut channels = Vec::new();
            for (joints, rig) in &rigs {
                let Some(clip) = rig.clips.get(&name) else { continue };
                let (times, frames) = clip_frames(rig, clip);
                let tb: Vec<u8> = times.iter().flat_map(|t| t.to_le_bytes()).collect();
                let input = self.raw(&tb, 5126, times.len(), "SCALAR", None);
                self.accessors[input]["min"] = json!([times[0]]);
                self.accessors[input]["max"] = json!([times[times.len() - 1]]);
                let interpolation = "LINEAR";
                for (bi, &node) in joints.iter().enumerate() {
                    let rb: Vec<u8> = frames.iter().flat_map(|f| { let q = f[bi].0; [q.x, q.y, q.z, q.w] }).flat_map(|v| v.to_le_bytes()).collect();
                    let tb: Vec<u8> = frames.iter().flat_map(|f| f[bi].1.to_array()).flat_map(|v| v.to_le_bytes()).collect();
                    let r = self.raw(&rb, 5126, frames.len(), "VEC4", None);
                    let t = self.raw(&tb, 5126, frames.len(), "VEC3", None);
                    samplers.push(json!({ "input": input, "output": r, "interpolation": interpolation }));
                    channels.push(json!({ "sampler": samplers.len() - 1, "target": { "node": node, "path": "rotation" } }));
                    samplers.push(json!({ "input": input, "output": t, "interpolation": interpolation }));
                    channels.push(json!({ "sampler": samplers.len() - 1, "target": { "node": node, "path": "translation" } }));
                }
            }
            out.push(json!({ "name": name, "samplers": samplers, "channels": channels }));
        }
        out
    }

    fn align(&mut self) {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
    }

    fn vec3(&mut self, data: &[[f32; 3]], with_bounds: bool) -> usize {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let mut bytes = Vec::with_capacity(data.len() * 12);
        for v in data {
            for i in 0..3 {
                bytes.extend_from_slice(&v[i].to_le_bytes());
                min[i] = min[i].min(v[i]);
                max[i] = max[i].max(v[i]);
            }
        }
        self.accessor(&bytes, 5126, data.len(), "VEC3", Some(34962), None, false, with_bounds.then_some((min, max)))
    }

    /// A raw accessor: little-endian bytes, glTF component type, element type.
    fn raw(&mut self, bytes: &[u8], component: u32, count: usize, ty: &str, target: Option<u32>) -> usize {
        self.accessor(bytes, component, count, ty, target, None, false, None)
    }

    /// An accessor over `bytes`, with its own view (`stride` set on the view;
    /// `normalized` integers; `bounds` the min and max of 3-vectors). The same
    /// bytes read the same way again give the accessor already written: copies
    /// of an object whose pictures differ (they depend on where each sits)
    /// still share their vertices and triangles in the file.
    #[allow(clippy::too_many_arguments)]
    fn accessor(&mut self, bytes: &[u8], component: u32, count: usize, ty: &str, target: Option<u32>, stride: Option<usize>, normalized: bool, bounds: Option<([f32; 3], [f32; 3])>) -> usize {
        use std::hash::{Hash, Hasher};
        let sig = format!("{component}/{count}/{ty}/{target:?}/{stride:?}/{normalized}/{bounds:?}");
        let mut h = std::collections::hash_map::DefaultHasher::new();
        sig.hash(&mut h);
        bytes.hash(&mut h);
        let key = h.finish();
        if let Some(list) = self.same_accessors.get(&key) {
            for (s, offset, acc) in list {
                if *s == sig && self.bin.get(*offset..*offset + bytes.len()) == Some(bytes) {
                    return *acc;
                }
            }
        }
        self.align();
        let offset = self.bin.len();
        self.bin.extend_from_slice(bytes);
        let mut view = json!({ "buffer": 0, "byteOffset": offset, "byteLength": bytes.len() });
        if let Some(t) = target {
            view["target"] = json!(t);
        }
        if let Some(st) = stride {
            view["byteStride"] = json!(st);
        }
        self.views.push(view);
        let mut acc = json!({
            "bufferView": self.views.len() - 1, "componentType": component, "count": count, "type": ty
        });
        if normalized {
            acc["normalized"] = json!(true);
        }
        if let Some((min, max)) = bounds {
            acc["min"] = json!(min);
            acc["max"] = json!(max);
        }
        self.accessors.push(acc);
        let a = self.accessors.len() - 1;
        self.same_accessors.entry(key).or_default().push((sig, offset, a));
        a
    }

    /// Triangle corners: 2 bytes each when every vertex number fits (65535 itself
    /// is reserved), else 4.
    fn indices(&mut self, data: &[u32]) -> usize {
        if data.iter().all(|&i| i < 65535) {
            let bytes: Vec<u8> = data.iter().flat_map(|&i| (i as u16).to_le_bytes()).collect();
            self.raw(&bytes, 5123, data.len(), "SCALAR", Some(34963))
        } else {
            let bytes: Vec<u8> = data.iter().flat_map(|i| i.to_le_bytes()).collect();
            self.raw(&bytes, 5125, data.len(), "SCALAR", Some(34963))
        }
    }

    /// Vertex vectors as small integers standing for -1..1 (`bits` 8 or 16,
    /// KHR_mesh_quantization): each vector padded to 4 bytes, as glTF requires.
    fn snorm(&mut self, data: &[f32], n: usize, bits: u32) -> usize {
        let (scale, size, comp) = if bits == 8 { (127.0, 1, 5120) } else { (32767.0, 2, 5122) };
        let stride = (n * size).next_multiple_of(4);
        let mut bytes = Vec::with_capacity(data.len() / n * stride);
        for v in data.chunks_exact(n) {
            let start = bytes.len();
            for &x in v {
                let q = (x.clamp(-1.0, 1.0) * scale).round();
                if bits == 8 {
                    bytes.push(q as i8 as u8);
                } else {
                    bytes.extend_from_slice(&(q as i16).to_le_bytes());
                }
            }
            bytes.resize(start + stride, 0);
        }
        self.extensions.insert("KHR_mesh_quantization");
        self.required.insert("KHR_mesh_quantization");
        self.unorm_or_snorm(&bytes, comp, data.len() / n, n, stride)
    }

    /// Values in 0..1 as 16-bit integers (texture coordinates: 1/65535 is under a
    /// tenth of a pixel even on an 8192-pixel picture), each vector padded to 4 bytes.
    /// `quantized`: needs KHR_mesh_quantization (colors do not).
    fn unorm16(&mut self, data: &[f32], n: usize, quantized: bool) -> usize {
        let stride = (n * 2).next_multiple_of(4);
        let mut bytes = Vec::with_capacity(data.len() / n * stride);
        for v in data.chunks_exact(n) {
            let start = bytes.len();
            for &x in v {
                bytes.extend_from_slice(&((x.clamp(0.0, 1.0) * 65535.0).round() as u16).to_le_bytes());
            }
            bytes.resize(start + stride, 0);
        }
        if quantized {
            self.extensions.insert("KHR_mesh_quantization");
            self.required.insert("KHR_mesh_quantization");
        }
        self.unorm_or_snorm(&bytes, 5123, data.len() / n, n, stride)
    }

    /// A normalized integer vertex attribute: `stride` is set on the view when
    /// it is more than the vector itself (padding).
    fn unorm_or_snorm(&mut self, bytes: &[u8], comp: u32, count: usize, n: usize, stride: usize) -> usize {
        let ty = ["SCALAR", "VEC2", "VEC3", "VEC4"][n - 1];
        let size = if comp == 5120 || comp == 5121 { 1 } else { 2 };
        self.accessor(bytes, comp, count, ty, Some(34962), (stride != n * size).then_some(stride), true, None)
    }

    /// glTF material for a scene material, either with one flat color or using vertex colors.
    fn material(&mut self, m: u32, uniform: Option<[u8; 3]>, tex: Option<(usize, usize, usize)>) -> usize {
        if let Some(&i) = self.material_index.get(&(m, uniform, tex)) {
            return i;
        }
        let info = &self.mats.list[m as usize];
        // With an alpha picture, the picture holds the whole opacity.
        let opacity = if tex.is_some_and(|t| self.alpha_textures.contains(&t.0)) { 1.0 } else { info.opacity };
        let base = match uniform {
            Some(c) => {
                let lin = |v: u8| crate::color::srgb_to_linear(v as f32 / 255.0);
                [lin(c[0]), lin(c[1]), lin(c[2]), opacity]
            }
            None => [1.0, 1.0, 1.0, opacity],
        };
        let mut mat = json!({
            "name": info.name,
            "pbrMetallicRoughness": {
                "baseColorFactor": base,
                "metallicFactor": info.metallic,
                "roughnessFactor": info.roughness
            }
        });
        let mut ext: Vec<(&'static str, Value)> = Vec::new();
        if info.emissive != Vec3::ZERO && info.emissive_strength > 0.0 {
            mat["emissiveFactor"] = json!(info.emissive.to_array());
            if info.emissive_strength != 1.0 {
                ext.push(("KHR_materials_emissive_strength", json!({ "emissiveStrength": info.emissive_strength })));
            }
        }
        // Varnish, sheen, see-through, shine: plain numbers on the material,
        // also when the colors are baked into pictures.
        let o = &info.optics;
        if o.clearcoat > 0.0 {
            ext.push(("KHR_materials_clearcoat", json!({ "clearcoatFactor": o.clearcoat, "clearcoatRoughnessFactor": o.clearcoat_roughness })));
        }
        if o.has_sheen() {
            ext.push(("KHR_materials_sheen", json!({ "sheenColorFactor": o.sheen_color.to_array(), "sheenRoughnessFactor": o.sheen_roughness })));
        }
        if o.transmission > 0.0 {
            ext.push(("KHR_materials_transmission", json!({ "transmissionFactor": o.transmission })));
        }
        if o.ior != 1.5 {
            ext.push(("KHR_materials_ior", json!({ "ior": o.ior })));
        }
        if o.has_volume() && o.transmission > 0.0 {
            let mut v = json!({ "thicknessFactor": o.thickness, "attenuationColor": o.attenuation_color.to_array() });
            if o.attenuation_distance.is_finite() {
                v["attenuationDistance"] = json!(o.attenuation_distance);
            }
            ext.push(("KHR_materials_volume", v));
        }
        if o.has_specular() {
            ext.push(("KHR_materials_specular", json!({ "specularFactor": o.specular, "specularColorFactor": o.specular_color.to_array() })));
        }
        if !ext.is_empty() {
            for (name, _) in &ext {
                self.extensions.insert(name);
            }
            mat["extensions"] = Value::Object(ext.into_iter().map(|(k, v)| (k.to_string(), v)).collect());
        }
        // Light under the surface has no glTF extension yet: it goes in the
        // material's extras, which Blender keeps as custom properties
        // (scripts/blender/apply-extras.py turns them into its subsurface).
        let mut ours = serde_json::Map::new();
        if o.subsurface > 0.0 {
            ours.insert("subsurface".into(), json!({
                "weight": o.subsurface,
                "color": o.subsurface_color.to_array(),
                "radius": o.subsurface_radius,
            }));
        }
        // How strands with this material look (hair's own shine): also in
        // the extras, for scripts/blender/apply-extras.py.
        if info.hair.set {
            ours.insert("hair".into(), hair_extras(info));
        }
        if !ours.is_empty() {
            mat["extras"] = json!({ "codeto3d": ours });
        }
        // Baked: color, metal and roughness come from the pictures, per pixel
        // (a painted gold line is shiny even where the mesh's piece is porcelain).
        if let Some((base, normal, mr)) = tex {
            let pbr = &mut mat["pbrMetallicRoughness"];
            pbr["baseColorTexture"] = json!({ "index": base });
            pbr["metallicRoughnessTexture"] = json!({ "index": mr });
            pbr["metallicFactor"] = json!(1.0);
            pbr["roughnessFactor"] = json!(1.0);
            mat["normalTexture"] = json!({ "index": normal });
            // Cracks darkened as the field preview does (red of the same picture).
            mat["occlusionTexture"] = json!({ "index": mr });
        }
        if info.opacity < 1.0 {
            mat["alphaMode"] = json!("BLEND");
        }
        self.materials.push(mat);
        let i = self.materials.len() - 1;
        self.material_index.insert((m, uniform, tex), i);
        i
    }

    /// One glTF mesh per object, one primitive per material. Primitives share the vertex
    /// buffers. Vertex colors are attached only where colors actually vary, so viewers that
    /// ignore vertex colors still show the right flat color.
    /// `flip` reverses triangle winding (a skinned mesh whose rig is mirrored: the
    /// mirror lives in the joints, which viewers do not use to pick front faces).
    ///
    /// `follow`: the object bends with its parent's rig (`followSkin`); its vertices
    /// are written in the parent's space.
    /// A picture (PNG or JPEG) as a glTF texture (sampled smoothly, not repeated).
    fn texture(&mut self, png: &[u8], mime: &str) -> usize {
        // The same picture twice (copies that bake alike) is stored once.
        let key = (png.to_vec(), mime.to_string());
        if let Some(&i) = self.same_pictures.get(&key) {
            return i;
        }
        let i = self.new_texture(png, mime);
        self.same_pictures.insert(key, i);
        i
    }

    fn new_texture(&mut self, png: &[u8], mime: &str) -> usize {
        self.align();
        let offset = self.bin.len();
        self.bin.extend_from_slice(png);
        self.picture_bytes += png.len();
        self.views.push(json!({ "buffer": 0, "byteOffset": offset, "byteLength": png.len() }));
        self.images.push(json!({ "bufferView": self.views.len() - 1, "mimeType": mime }));
        // Sampler 0: linear, mipmapped, clamped at the edges.
        self.gl_textures.push(json!({ "sampler": 0, "source": self.images.len() - 1 }));
        self.gl_textures.len() - 1
    }

    fn ctx(&self) -> Ctx<'_> {
        Ctx { mats: self.mats, pose: self.pose, textures: self.textures, placed: &self.placed, ao_scale: self.ao_scale, pictures: self.pictures.as_ref(), plans: &self.plans }
    }

    /// The written mesh a copy of `obj` at `world` can reuse (see `MeshKey`):
    /// none when it bakes its own pictures. Plain copies built apart (under
    /// different parents) match by their mesh; baked or rigged ones by the
    /// field they were made from.
    fn mesh_key(&self, obj: &BuiltObject, world: Mat4) -> Option<MeshKey> {
        if (self.textures.is_none() || !obj.textured) && obj.rig.is_none() {
            return Some((ShareKey::Content(content_hash(obj)), None, 0));
        }
        let share = if self.textures.is_none() || !obj.textured {
            Some(0)
        } else {
            match self.plans.get(&prep_key(obj, world)) {
                Some(p) => p.share,
                None => crate::bake_depends_on_place(obj, self.mats).is_none().then_some(0),
            }
        };
        share.map(|s| (ShareKey::Field(std::sync::Arc::as_ptr(&obj.field)), obj.texture_size, s))
    }

    /// Works out how each textured object bakes where it sits (`Plan`). The
    /// scene's lights that add next to nothing on it are left out of its
    /// materials: a lamp in one room makes nothing bake again in the next.
    /// Copies whose pictures depend on where they sit share one set when
    /// they look alike there (`bake::Look`: within a few levels of 255 in
    /// every part of them), and each bakes its own only when they differ.
    fn plan_all(&mut self, objects: &[BuiltObject]) {
        if self.textures.is_none() {
            return;
        }
        self.plans = bake_plans(objects, self.mats, &self.placed, self.ao_scale, self.pictures.as_ref(), self.pose);
    }

    /// Shades every object's mesh and bakes its pictures before the file is
    /// written, all objects at once (one object's bake leaves cores idle: its
    /// unwrap, neighbor boxes and picture encoding run on one thread). Copies
    /// that will share a mesh are prepared once; lower-detail levels are left to
    /// `mesh`.
    fn prepare_all(&mut self, objects: &[BuiltObject]) {
        fn jobs<'o>(b: &Builder, objects: &'o [BuiltObject], parent: Mat4, seen: &mut std::collections::HashSet<MeshKey>, out: &mut Vec<(&'o BuiltObject, Mat4)>) {
            for obj in objects {
                let world = parent * transform_matrix(&obj.transform);
                if !obj.mesh.is_empty() {
                    // Skinned meshes and clothes are never shared.
                    let skinned = obj.rig.is_some() || obj.follow.is_some();
                    match b.mesh_key(obj, world) {
                        Some(key) if !skinned => {
                            if seen.insert(key) {
                                out.push((obj, world));
                            }
                        }
                        _ => out.push((obj, world)),
                    }
                }
                jobs(b, &obj.children, world, seen, out);
            }
        }
        self.plan_all(objects);
        let mut list = Vec::new();
        jobs(self, objects, Mat4::IDENTITY, &mut std::collections::HashSet::new(), &mut list);
        if list.len() < 2 {
            return;
        }
        let ctx = self.ctx();
        let done = crate::par::par_map(&list, |&(obj, world)| (prep_key(obj, world), ctx.prepare(obj, world)));
        self.prepared.extend(done);
    }

    /// `world`: where the object sits in the scene (patterns are baked in world space).
    fn mesh(&mut self, obj: &BuiltObject, flip: bool, follow: Option<(&crate::rig::SharedSkin, &crate::rig::Rig)>, world: Mat4) -> usize {
        let (bin, pics) = (self.bin.len(), self.picture_bytes);
        let m = self.mesh_written(obj, flip, follow, world);
        let pics = self.picture_bytes - pics;
        let all = self.bin.len() - bin;
        if all > 0 {
            match self.costs.iter_mut().find(|c| c.0 == obj.path) {
                Some(c) => (c.1, c.2) = (c.1 + all.saturating_sub(pics), c.2 + pics),
                None => self.costs.push((obj.path.clone(), all.saturating_sub(pics), pics)),
            }
        }
        m
    }

    fn mesh_written(&mut self, obj: &BuiltObject, flip: bool, follow: Option<(&crate::rig::SharedSkin, &crate::rig::Rig)>, world: Mat4) -> usize {
        let times = std::env::var_os("CODETO3D_TIMES").is_some();
        let prepared = match self.prepared.remove(&prep_key(obj, world)) {
            Some(p) => p,
            None => self.ctx().prepare(obj, world),
        };
        let Prepared { mut shaded, mut source, t_shade, baked } = prepared;
        if times {
            eprintln!("  shade   {t_shade:>6.2} s  {}", obj.path);
        }
        let mut uvs: Option<Vec<[f32; 2]>> = None;
        let mut tex: Option<(usize, usize, usize)> = None;
        if let Some(Baking { size, u, pictures, t_unwrap, t_bake }) = baked {
            let base = if pictures.base.1 {
                let t = self.texture(&pictures.base.0, "image/png");
                self.alpha_textures.insert(t);
                t
            } else {
                self.texture(&pictures.base.0, "image/jpeg")
            };
            let normal = self.texture(&pictures.normal, crate::bake::mime_of(&pictures.normal));
            let mr = self.texture(&pictures.metal_rough, "image/png");
            tex = Some((base, normal, mr));
            if times {
                eprintln!("  texture {size:>5}  unwrap {t_unwrap:>6.2} s  bake {t_bake:>6.2} s  {}", obj.path);
            }
            source = u.source.iter().map(|&i| source[i as usize]).collect();
            shaded = u.mesh;
            uvs = Some(u.uvs);
        }
        if flip {
            for t in shaded.indices.chunks_exact_mut(3) {
                t.swap(1, 2);
            }
        }
        if let Some((f, _)) = follow {
            let nm = f.to_parent.inverse().transpose();
            for p in &mut shaded.positions {
                *p = f.to_parent.transform_point3((*p).into()).to_array();
            }
            for n in &mut shaded.normals {
                *n = nm.transform_vector3((*n).into()).normalize_or_zero().to_array();
            }
        }
        // The rig moving this mesh, and the mesh's weights.
        let t_pose = crate::Watch::start();
        let skinning = match follow {
            Some((f, rig)) => Some((rig, f.remap(&source))),
            None => obj.rig.as_ref().map(|r| (r, r.remap(&source))),
        };
        // A frozen pose: deform after splitting, so vertices keep the order (and
        // splits) of the rigged export.
        if let (Some(pose), Some((rig, (j, w)))) = (self.pose, &skinning) {
            let (p, n) = crate::rig::skin(&shaded.positions, &shaded.normals, j, w, &rig.skin_matrices(Some(pose)));
            shaded.positions = p.iter().map(|v| v.to_array()).collect();
            shaded.normals = n.iter().map(|v| v.to_array()).collect();
            // Frozen clothes go back to their own space, on their own node.
            if let Some((f, _)) = follow {
                let back = f.to_parent.inverse();
                let nm = f.to_parent.transpose();
                for p in &mut shaded.positions {
                    *p = back.transform_point3((*p).into()).to_array();
                }
                for n in &mut shaded.normals {
                    *n = nm.transform_vector3((*n).into()).normalize_or_zero().to_array();
                }
            }
            if times {
                eprintln!("  pose    {:>6.2} s  {}", t_pose.secs(), obj.path);
            }
        }
        let m = &shaded;
        let pos = self.vec3(&m.positions, true);
        let tri_mats = m.triangle_materials();
        // 8-bit normals are off by up to 0.4 degrees: unseen on most surfaces, but
        // a mirror-like one shows faint rings in its reflections. Those get 16 bits.
        let shiny = tri_mats.iter().any(|&t| self.mats.list.get(t as usize).is_some_and(|i| i.roughness < SHINY_ROUGHNESS));
        let nrm = self.snorm(m.normals.as_flattened(), 3, if shiny { 16 } else { 8 });
        // UVs, and tangents made after any move or pose so they match the normals.
        let uv_attrs = uvs.map(|uvs| {
            let tangents = crate::uv::tangents(m, &uvs);
            let flat = uvs.as_flattened();
            let uv = if flat.iter().all(|v| (0.0..=1.0).contains(v)) {
                self.unorm16(flat, 2, true)
            } else {
                let ub: Vec<u8> = flat.iter().flat_map(|v| v.to_le_bytes()).collect();
                self.raw(&ub, 5126, uvs.len(), "VEC2", Some(34962))
            };
            (uv, self.snorm(tangents.as_flattened(), 4, 8))
        });
        let skin_attrs = skinning.filter(|_| self.pose.is_none()).map(|(_, (j, w))| {
            let jb: Vec<u8> = j.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
            let wb: Vec<u8> = w.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
            // UNSIGNED_SHORT joints, FLOAT weights.
            (self.raw(&jb, 5123, j.len(), "VEC4", Some(34962)), self.raw(&wb, 5126, w.len(), "VEC4", Some(34962)))
        });
        let mut col: Option<usize> = None;
        let mut groups: Vec<(u32, Vec<u32>)> = Vec::new();
        for (t, mat) in tri_mats.iter().enumerate() {
            let idx = &m.indices[t * 3..t * 3 + 3];
            match groups.iter_mut().find(|(g, _)| g == mat) {
                Some((_, list)) => list.extend_from_slice(idx),
                None => groups.push((*mat, idx.to_vec())),
            }
        }
        groups.sort_by_key(|(g, _)| *g);

        // Vertices on a seam between materials carry one side's color; they must not
        // stop the other side from being flat.
        const NONE: u32 = u32::MAX;
        const SEAM: u32 = u32::MAX - 1;
        let mut owner = vec![NONE; m.positions.len()];
        for (g, (_, list)) in groups.iter().enumerate() {
            for &i in list {
                let o = &mut owner[i as usize];
                *o = if *o == NONE || *o == g as u32 { g as u32 } else { SEAM };
            }
        }

        let mut primitives = Vec::new();
        for (g, (mat, indices)) in groups.into_iter().enumerate() {
            let srgb = |i: u32| {
                let c = m.colors[i as usize];
                let q = |v: f32| (crate::color::linear_to_srgb(v) * 255.0).round() as u8;
                [q(c[0]), q(c[1]), q(c[2])]
            };
            let mut inner = indices.iter().copied().filter(|&i| owner[i as usize] == g as u32);
            // With textures the color comes from the picture.
            let uniform = inner.next().and_then(|first| {
                let c = srgb(first);
                inner.all(|i| srgb(i) == c).then_some(c)
            });
            let uniform = if tex.is_some() { None } else { uniform };
            let mut attributes = json!({ "POSITION": pos, "NORMAL": nrm });
            if let Some((uv, tangent)) = uv_attrs {
                attributes["TEXCOORD_0"] = json!(uv);
                attributes["TANGENT"] = json!(tangent);
            }
            if let Some((j, w)) = skin_attrs {
                attributes["JOINTS_0"] = json!(j);
                attributes["WEIGHTS_0"] = json!(w);
            }
            if uniform.is_none() && tex.is_none() {
                let c = *col.get_or_insert_with(|| self.unorm16(m.colors.as_flattened(), 3, false));
                attributes["COLOR_0"] = json!(c);
            }
            let ind = self.indices(&indices);
            primitives.push(json!({
                "attributes": attributes,
                "indices": ind,
                "material": self.material(mat, uniform, tex),
                "mode": 4
            }));
        }
        self.meshes.push(json!({ "name": obj.name, "primitives": primitives }));
        self.meshes.len() - 1
    }

    /// `pre` (rotation, translation) is applied before the object's own transform:
    /// the inverse of a joint's rest frame when the node is re-parented under it.
    /// `parent_world` is the parent's world matrix (re-parenting under a joint does
    /// not change it).
    /// `skip_mesh`: the parent already wrote this object's mesh (`followSkin`).
    fn node(&mut self, obj: &BuiltObject, pre: (Quat, Vec3), parent_world: Mat4, skip_mesh: bool) -> usize {
        let world = parent_world * transform_matrix(&obj.transform);
        let idx = self.nodes.len();
        self.nodes.push(json!({ "name": obj.name }));
        let mut node = json!({ "name": obj.name });

        let t = &obj.transform;
        let translate = pre.0 * Vec3::from(t.translate) + pre.1;
        if !translate.abs_diff_eq(Vec3::ZERO, 1e-7) {
            node["translation"] = json!(translate.to_array());
        }
        let q = (pre.0 * euler_quat(t.rotate)).normalize();
        if !q.abs_diff_eq(Quat::IDENTITY, 1e-7) {
            node["rotation"] = json!([q.x, q.y, q.z, q.w]);
        }
        if t.scale != [1.0; 3] {
            node["scale"] = json!(t.scale);
        }

        let mut children: Vec<usize> = Vec::new();
        let mut joint_nodes: Vec<usize> = Vec::new();
        let skinned = obj.rig.as_ref().filter(|_| self.pose.is_none());
        let mut skin_index = None;
        match (skinned, obj.mesh.is_empty() || skip_mesh) {
            // Joints are written even without a mesh: attached objects hang on them.
            (Some(rig), empty) => {
                // Joints are children of the object's node, so the object's
                // transform (and its parents') moves the whole rig.
                for (i, b) in rig.bones.iter().enumerate() {
                    let (rq, rt) = rig.rest_local(i);
                    let mut jn = json!({ "name": b.name });
                    if rt != Vec3::ZERO {
                        jn["translation"] = json!(rt.to_array());
                    }
                    if !rq.abs_diff_eq(Quat::IDENTITY, 1e-7) {
                        jn["rotation"] = json!([rq.x, rq.y, rq.z, rq.w]);
                    }
                    self.nodes.push(jn);
                    let ji = self.nodes.len() - 1;
                    joint_nodes.push(ji);
                    match b.parent {
                        Some(p) => push_child(&mut self.nodes[joint_nodes[p]], ji),
                        None => children.push(ji),
                    }
                }
                if !rig.clips.is_empty() {
                    let mut kept = rig.clone();
                    kept.joints = Vec::new();
                    kept.weights = Vec::new();
                    self.clip_rigs.push((joint_nodes.clone(), kept));
                }
                // Inverse bind matrices: mesh vertices are in the object's space, so
                // each one is the inverse of the joint's rest frame in that space
                // (a move by -head when the bone is not turned).
                let ibm: Vec<u8> = rig
                    .bones
                    .iter()
                    .flat_map(|b| b.inverse_rest_frame().to_cols_array())
                    .flat_map(|v| v.to_le_bytes())
                    .collect();
                let followers = obj.children.iter().any(|c| c.follow.is_some() && !c.mesh.is_empty());
                if !empty || followers {
                    let ibm = self.raw(&ibm, 5126, rig.bones.len(), "MAT4", None);
                    self.skins.push(json!({
                        "name": obj.name, "joints": joint_nodes, "inverseBindMatrices": ibm, "skeleton": idx
                    }));
                    skin_index = Some(self.skins.len() - 1);
                }
                if let (false, Some(skin)) = (empty, skin_index) {
                    let mesh = self.mesh(obj, world.determinant() < 0.0, None, world);
                    self.nodes.push(json!({ "name": format!("{}_mesh", obj.name), "mesh": mesh, "skin": skin }));
                    self.extra_roots.push(self.nodes.len() - 1);
                }
            }
            (_, false) => {
                // Without baked pictures (or with pictures that do not depend on
                // where it sits) a mesh is the same wherever the object is, so a
                // copy reuses the mesh of the object it was built from.
                // Plain copies built apart (under different parents) match by
                // their mesh; baked or rigged ones by the field they were made from.
                let key = self.mesh_key(obj, world);
                let lods = if self.pose.is_none() { obj.lods.as_slice() } else { &[] };
                let (mesh, lod_meshes) = match key.as_ref().and_then(|k| self.shared_meshes.get(k)) {
                    Some(m) => m.clone(),
                    _ => {
                        let m = self.mesh(obj, false, None, world);
                        // Far levels get smaller pictures: half the size per level.
                        let l: Vec<usize> = lods
                            .iter()
                            .zip(&obj.lod_levels)
                            .map(|(lod, &level)| {
                                let mut o = obj.with_mesh(lod.clone());
                                if self.textures.is_some() && obj.textured {
                                    let full = obj.texture_size.or(self.textures.flatten()).unwrap_or_else(|| {
                                        crate::bake::texel_plan(&obj.shaded().0, &obj.field, self.mats, obj.texel_cell, obj.sticker_cell, None, AUTO_TEXTURE_MAX).size
                                    });
                                    o.texture_size = Some((full >> (level + 1)).max(64));
                                }
                                self.mesh(&o, false, None, world)
                            })
                            .collect();
                        if let Some(key) = key {
                            self.shared_meshes.insert(key, (m, l.clone()));
                        }
                        (m, l)
                    }
                };
                if lod_meshes.is_empty() {
                    node["mesh"] = json!(mesh);
                } else {
                    // Lower detail for far away (MSFT_lod): extra nodes, outside the
                    // scene tree, that a reader swaps in by how much of the screen the
                    // object covers. Readers without it show the full mesh. An object
                    // with children keeps its mesh on a child node, so they stay.
                    self.extensions.insert("MSFT_lod");
                    let own = obj.children.is_empty();
                    let trs = |n: &Value| {
                        let mut v = json!({});
                        for k in ["translation", "rotation", "scale"] {
                            if own && n.get(k).is_some() {
                                v[k] = n[k].clone();
                            }
                        }
                        v
                    };
                    let ids: Vec<usize> = lod_meshes
                        .iter()
                        .enumerate()
                        .map(|(i, &m)| {
                            let mut n = trs(&node);
                            n["name"] = json!(format!("{}_LOD{}", obj.name, i + 1));
                            n["mesh"] = json!(m);
                            self.nodes.push(n);
                            self.nodes.len() - 1
                        })
                        .collect();
                    // Entry i: the screen share below which level i gives way to the next.
                    // (Written as short decimals: 0.1, not 0.10000000149.)
                    let coverage: Vec<f64> = (0..=ids.len())
                        .map(|i| if i == ids.len() { 0.0 } else { (crate::LOD_COVERAGE[obj.lod_levels[i]] as f64 * 1e4).round() / 1e4 })
                        .collect();
                    let holder = if own {
                        &mut node
                    } else {
                        self.nodes.push(json!({ "name": format!("{}_LOD0", obj.name) }));
                        children.push(self.nodes.len() - 1);
                        let h = self.nodes.len() - 1;
                        &mut self.nodes[h]
                    };
                    holder["mesh"] = json!(mesh);
                    holder["extensions"] = json!({ "MSFT_lod": { "ids": ids } });
                    holder["extras"] = json!({ "MSFT_screencoverage": coverage });
                }
            }
            _ => {}
        }

        if let Some(c) = &obj.collider {
            let n = self.collider_node(obj, c, world);
            children.push(n);
        }
        if let Some(st) = obj.strands.as_ref().filter(|s| s.count() > 0) {
            let n = self.strands_node(obj, st);
            children.push(n);
        }

        for c in &obj.children {
            // Clothes: the mesh lives in this object's space and uses its skin (or,
            // frozen, is deformed by the pose under this node).
            if let (Some(f), Some(rig)) = (&c.follow, &obj.rig) {
                let ci = self.node(c, (Quat::IDENTITY, Vec3::ZERO), world, true);
                children.push(ci);
                if !c.mesh.is_empty() {
                    match skin_index {
                        Some(skin) => {
                            let mirrored = f.to_parent.determinant() < 0.0;
                            let mesh = self.mesh(c, mirrored != (world.determinant() < 0.0), Some((f, rig)), world * transform_matrix(&c.transform));
                            self.nodes.push(json!({ "name": format!("{}_mesh", c.name), "mesh": mesh, "skin": skin }));
                            self.extra_roots.push(self.nodes.len() - 1);
                        }
                        // Frozen: the deformed mesh sits on the object's own node.
                        None => self.nodes[ci]["mesh"] = json!(self.mesh(c, false, Some((f, rig)), world * transform_matrix(&c.transform))),
                    }
                }
                continue;
            }
            let bone = c.attach.as_ref().and_then(|b| obj.rig.as_ref()?.bone_index(b));
            match bone {
                Some(bi) if !joint_nodes.is_empty() => {
                    let b = &obj.rig.as_ref().unwrap().bones[bi];
                    let inv = b.rest.inverse();
                    let ci = self.node(c, (inv, -(inv * b.head)), world, false);
                    push_child(&mut self.nodes[joint_nodes[bi]], ci);
                }
                // Frozen pose: the attached object takes its bone's pose matrix.
                Some(bi) if self.pose.is_some() => {
                    let rig = obj.rig.as_ref().unwrap();
                    let mats = rig.skin_matrices(self.pose);
                    let m = rig.follow_matrix(&mats, &rig.bones[bi].name, c.aim.as_ref()).unwrap_or(mats[bi]);
                    let (_, q, t) = m.to_scale_rotation_translation();
                    children.push(self.node(c, (q, t), world, false));
                }
                _ => children.push(self.node(c, (Quat::IDENTITY, Vec3::ZERO), world, false)),
            }
        }
        if !children.is_empty() {
            node["children"] = json!(children);
        }
        self.nodes[idx] = node;
        idx
    }
}

impl Builder<'_> {
    /// A child node `{name}_strands` holding the object's strands as glTF
    /// lines (mode 1, LINES): each strand's points one after another, a line
    /// between each point and the next, and each point's width in the
    /// `_WIDTH` attribute. glTF has no curves: plain viewers draw thin lines
    /// (or nothing); `extras.codeto3d.hair` marks the node, and
    /// scripts/blender/apply-extras.py turns it into real hair curves.
    fn strands_node(&mut self, obj: &BuiltObject, st: &crate::strands::Strands) -> usize {
        let n = st.count();
        let per = st.per;
        let pos: Vec<[f32; 3]> = st.points.iter().map(|p| p.to_array()).collect();
        let pa = self.vec3(&pos, true);
        let wbytes: Vec<u8> = st.widths.iter().flat_map(|w| w.to_le_bytes()).collect();
        let wa = self.raw(&wbytes, 5126, st.widths.len(), "SCALAR", Some(34962));
        let mut lines = Vec::with_capacity(n * (per - 1) * 2);
        for i in 0..n {
            for j in 0..per - 1 {
                let a = (i * per + j) as u32;
                lines.extend_from_slice(&[a, a + 1]);
            }
        }
        let ia = self.indices(&lines);
        let info = &self.mats.list[st.material as usize];
        let color = info.color.unwrap_or(Vec3::splat(0.5));
        let srgb = |v: f32| (crate::color::linear_to_srgb(v) * 255.0).round().clamp(0.0, 255.0) as u8;
        let mat = self.material(st.material, Some([srgb(color.x), srgb(color.y), srgb(color.z)]), None);
        self.meshes.push(json!({
            "name": format!("{}_strands", obj.name),
            "primitives": [{ "attributes": { "POSITION": pa, "_WIDTH": wa }, "indices": ia, "material": mat, "mode": 1 }]
        }));
        let mesh = self.meshes.len() - 1;
        self.costs.push((format!("{} {STRANDS_COST}", obj.path), pos.len() * 16 + lines.len() * 4, 0));
        let lengths = st.lengths();
        let mean = if lengths.is_empty() { 0.0 } else { lengths.iter().sum::<f32>() / lengths.len() as f32 };
        self.nodes.push(json!({
            "name": format!("{}_strands", obj.name),
            "mesh": mesh,
            "extras": { "codeto3d": { "hair": {
                "strands": n,
                "points": per,
                "material": info.name,
                "meanLength": (mean as f64 * 1e5).round() / 1e5,
            } } }
        }));
        self.nodes.len() - 1
    }

    /// A child node holding the object's collision shape (KHR_physics_rigid_bodies:
    /// a collider without motion, so it stays still). Under a stretch that is not
    /// the same along every axis, round shapes and boxes become the hull.
    fn collider_node(&mut self, obj: &BuiltObject, c: &crate::collide::Collider, world: Mat4) -> usize {
        use crate::collide::Shape;
        let shape = crate::collide::written(c, world);
        let mut node = json!({ "name": format!("{}_collider", obj.name) });
        // Equal shapes (copies) are listed once.
        fn implicit(list: &mut Vec<Value>, kind: &str, body: Value) -> Value {
            let v = json!({ "type": kind, kind: body });
            let i = match list.iter().position(|s| *s == v) {
                Some(i) => i,
                None => {
                    list.push(v);
                    list.len() - 1
                }
            };
            json!({ "shape": i })
        }
        let placed = |node: &mut Value, center: Vec3, rotation: Quat| {
            if center != Vec3::ZERO {
                node["translation"] = json!(center.to_array());
            }
            if rotation.angle_between(Quat::IDENTITY) > 1e-6 {
                node["rotation"] = json!(rotation.normalize().to_array());
            }
        };
        let geometry = match shape {
            Shape::Box { center, rotation, size } => {
                placed(&mut node, *center, *rotation);
                implicit(&mut self.implicit_shapes, "box", json!({ "size": size.to_array() }))
            }
            Shape::Sphere { center, radius } => {
                placed(&mut node, *center, Quat::IDENTITY);
                implicit(&mut self.implicit_shapes, "sphere", json!({ "radius": radius }))
            }
            Shape::Capsule { center, rotation, radius, height } => {
                placed(&mut node, *center, *rotation);
                implicit(&mut self.implicit_shapes, "capsule", json!({ "height": height, "radiusTop": radius, "radiusBottom": radius }))
            }
            Shape::Cylinder { center, rotation, radius, height } => {
                placed(&mut node, *center, *rotation);
                implicit(&mut self.implicit_shapes, "cylinder", json!({ "height": height, "radiusTop": radius, "radiusBottom": radius }))
            }
            Shape::Hull { points, triangles } | Shape::Mesh { points, triangles } => {
                let hull = matches!(shape, Shape::Hull { .. });
                let key = (std::sync::Arc::as_ptr(&obj.field), hull);
                let mesh = match self.collision_meshes.get(&key) {
                    Some(&m) => m,
                    None => {
                        let pos: Vec<[f32; 3]> = points.iter().map(|p| p.to_array()).collect();
                        let idx: Vec<u32> = triangles.iter().flatten().copied().collect();
                        let pa = self.vec3(&pos, true);
                        let ia = self.indices(&idx);
                        self.meshes.push(json!({
                            "name": format!("{}_collider", obj.name),
                            "primitives": [{ "attributes": { "POSITION": pa }, "indices": ia, "mode": 4 }]
                        }));
                        let m = self.meshes.len() - 1;
                        self.collision_meshes.insert(key, m);
                        m
                    }
                };
                json!({ "mesh": mesh, "convexHull": hull })
            }
        };
        if !self.implicit_shapes.is_empty() {
            self.extensions.insert("KHR_implicit_shapes");
        }
        self.extensions.insert("KHR_physics_rigid_bodies");
        node["extensions"] = json!({ "KHR_physics_rigid_bodies": { "collider": { "geometry": geometry } } });
        self.nodes.push(node);
        self.nodes.len() - 1
    }
}


/// A material's hair look for the file's extras (colors in linear RGB).
fn hair_extras(info: &crate::material::MaterialInfo) -> Value {
    let h = &info.hair;
    let base = info.color.unwrap_or(Vec3::splat(0.5));
    json!({
        "color": base.to_array(),
        "rootColor": h.root_color.unwrap_or(base).to_array(),
        "tipColor": h.tip_color.unwrap_or(base).to_array(),
        "roughness": info.roughness,
        "radialRoughness": h.radial_roughness,
        "coat": h.coat,
        "variation": h.variation,
        "ior": if info.optics.ior != 1.5 { info.optics.ior } else { 1.55 },
    })
}

fn push_child(node: &mut Value, child: usize) {
    match node.get_mut("children").and_then(|c| c.as_array_mut()) {
        Some(list) => list.push(json!(child)),
        None => node["children"] = json!([child]),
    }
}

pub fn write_glb(objects: &[BuiltObject], mats: &Materials) -> Result<Vec<u8>> {
    write_glb_posed(objects, mats, None)
}

/// Like [`write_glb`]; with a pose, every skeleton is frozen in it (deformed meshes,
/// attached objects moved with their bones, no skins).
pub fn write_glb_posed(objects: &[BuiltObject], mats: &Materials, pose: Option<&str>) -> Result<Vec<u8>> {
    write_glb_textured(objects, mats, pose, None)
}

/// Like [`write_glb_posed`]; `textures` (None: off, Some(None): automatic size,
/// Some(Some(n)): n x n pixels) bakes each object's colors and fine bumps into
/// pictures.
pub fn write_glb_textured(objects: &[BuiltObject], mats: &Materials, pose: Option<&str>, textures: Option<Option<u32>>) -> Result<Vec<u8>> {
    let mut b = Builder {
        textures,
        images: Vec::new(),
        gl_textures: Vec::new(),
        mats,
        pose,
        bin: Vec::new(),
        views: Vec::new(),
        accessors: Vec::new(),
        nodes: Vec::new(),
        meshes: Vec::new(),
        materials: Vec::new(),
        skins: Vec::new(),
        clip_rigs: Vec::new(),
        extra_roots: Vec::new(),
        material_index: HashMap::new(),
        extensions: std::collections::BTreeSet::new(),
        required: std::collections::BTreeSet::new(),
        placed: Vec::new(),
        ao_scale: 0.0,
        pictures: None,
        alpha_textures: std::collections::HashSet::new(),
        shared_meshes: HashMap::new(),
        plans: HashMap::new(),
        same_accessors: HashMap::new(),
        same_pictures: HashMap::new(),
        implicit_shapes: Vec::new(),
        collision_meshes: HashMap::new(),
        prepared: HashMap::new(),
        costs: Vec::new(),
        picture_bytes: 0,
    };
    if textures.is_some() {
        crate::bake::place_all(objects, Mat4::IDENTITY, &mut b.placed);
        let all = b.placed.iter().filter(|p| !p.bounds.is_empty()).fold(crate::bounds::Aabb::EMPTY, |a, p| a.union(&p.bounds));
        b.ao_scale = if all.is_empty() { 0.0 } else { all.size().length() * 0.5 };
        // At rest: a posed export bakes the same pictures as an unposed one.
        b.pictures = crate::picture::Pictures::collect(b.placed.iter().map(|p| (p.world, &*p.shape)));
    }
    let tw = crate::Watch::start();
    b.prepare_all(objects);
    let tprep = tw.secs();
    let mut roots: Vec<usize> =
        objects.iter().map(|o| b.node(o, (Quat::IDENTITY, Vec3::ZERO), Mat4::IDENTITY, false)).collect();
    if std::env::var_os("CODETO3D_TIMES").is_some() {
        eprintln!("  file: objects prepared (shading, unwrap, baking) in {tprep:.2} s, written in {:.2} s", tw.secs() - tprep);
    }
    roots.extend(b.extra_roots.iter().copied());
    let animations = b.animations();
    b.align();

    let mut doc = json!({
        "asset": { "version": "2.0", "generator": concat!("codeto3d ", env!("CARGO_PKG_VERSION")) },
        "scene": 0,
        // glTF forbids an empty node list.
        "scenes": [if roots.is_empty() { json!({}) } else { json!({ "nodes": roots }) }],
    });
    if !b.extensions.is_empty() {
        doc["extensionsUsed"] = json!(b.extensions.iter().collect::<Vec<_>>());
    }
    if !b.required.is_empty() {
        doc["extensionsRequired"] = json!(b.required.iter().collect::<Vec<_>>());
    }
    // glTF forbids empty arrays, so only add what exists.
    if !b.implicit_shapes.is_empty() {
        doc["extensions"] = json!({ "KHR_implicit_shapes": { "shapes": b.implicit_shapes } });
    }
    for (key, arr) in [
        ("nodes", &b.nodes),
        ("meshes", &b.meshes),
        ("materials", &b.materials),
        ("skins", &b.skins),
        ("accessors", &b.accessors),
        ("bufferViews", &b.views),
        ("images", &b.images),
        ("textures", &b.gl_textures),
    ] {
        if !arr.is_empty() {
            doc[key] = json!(arr);
        }
    }
    if !animations.is_empty() {
        doc["animations"] = json!(animations);
    }
    if !b.gl_textures.is_empty() {
        doc["samplers"] = json!([{ "magFilter": 9729, "minFilter": 9987, "wrapS": 33071, "wrapT": 33071 }]);
    }
    if !b.bin.is_empty() {
        doc["buffers"] = json!([{ "byteLength": b.bin.len() }]);
    }

    let mut json_bytes = serde_json::to_vec(&doc).unwrap();
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    let mut total = 12 + 8 + json_bytes.len();
    if !b.bin.is_empty() {
        total += 8 + b.bin.len();
    }
    if let Some(note) = big_export_note(total, &b.costs) {
        eprintln!("{note}");
    }
    if total > u32::MAX as usize {
        return Err(Error(format!("the .glb would be {} MB; the format's limit is 4096 MB", total >> 20)));
    }
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&0x4654_6C67u32.to_le_bytes()); // "glTF"
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes()); // "JSON"
    out.extend_from_slice(&json_bytes);
    if !b.bin.is_empty() {
        out.extend_from_slice(&(b.bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E_4942u32.to_le_bytes()); // "BIN\0"
        out.extend_from_slice(&b.bin);
    }
    Ok(out)
}

/// A file this big (bytes) gets a note saying which objects cost the most.
pub const BIG_EXPORT: usize = 20 << 20;

/// How a strands set's line is marked in the export costs.
const STRANDS_COST: &str = "(strands)";

/// The note for a big export: its size and the objects that cost the most
/// (`costs`: path, mesh bytes, picture bytes), or None when it is small.
pub fn big_export_note(total: usize, costs: &[(String, usize, usize)]) -> Option<String> {
    if total < BIG_EXPORT {
        return None;
    }
    let mb = |n: usize| n as f64 / (1 << 20) as f64;
    let mut top: Vec<&(String, usize, usize)> = costs.iter().collect();
    top.sort_by(|a, b| (b.1 + b.2).cmp(&(a.1 + a.2)).then_with(|| a.0.cmp(&b.0)));
    let (mesh, pics): (usize, usize) = costs.iter().fold((0, 0), |s, c| (s.0 + c.1, s.1 + c.2));
    let mut note = format!(
        "note: the file is {:.1} MB ({:.1} MB of meshes, {:.1} MB of pictures, from {} objects). The costliest:",
        mb(total),
        mb(mesh),
        mb(pics),
        costs.len()
    );
    for c in top.iter().take(8) {
        note += &format!("
  {:>6.2} MB  {} ({:.2} MB mesh, {:.2} MB pictures)", mb(c.1 + c.2), c.0, mb(c.1), mb(c.2));
    }
    let strands: usize = costs.iter().filter(|c| c.0.ends_with(STRANDS_COST)).map(|c| c.1).sum();
    if strands * 2 > mesh + pics {
        note += "
  Most of it is strands: a smaller count or fewer points a strand makes it smaller.";
    } else if pics > mesh {
        note += "
  Most of it is baked pictures: a smaller .textureSize(...) on the big ones, or fewer objects with their own pictures, makes it smaller.";
    } else {
        note += "
  Most of it is meshes: .maxTriangles(...) or a coarser .tolerance(...) on the big ones makes it smaller.";
    }
    Some(note)
}

/// What copies sharing one mesh in the file are matched by.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ShareKey {
    /// Built once (the same field).
    Field(*const crate::mesh::Field),
    /// The same surface and lower-detail levels.
    Content(u64),
}

/// A fingerprint of everything an unbaked mesh is written from.
fn content_hash(obj: &BuiltObject) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut mesh = |m: &crate::mesh::Mesh| {
        for v in m.positions.iter().chain(&m.normals).chain(&m.colors) {
            v.map(f32::to_bits).hash(&mut h);
        }
        (&m.materials, &m.indices, &m.face_materials, &m.face_regions).hash(&mut h);
    };
    mesh(&obj.mesh);
    obj.lods.iter().for_each(&mut mesh);
    (&obj.lod_levels, obj.exact, obj.field.cell_size().to_bits()).hash(&mut h);
    h.finish()
}

/// An object's three baked pictures, encoded: color (PNG with alpha, or
/// JPEG), normal and metal/roughness.
struct Pictures {
    base: (Vec<u8>, bool),
    normal: Vec<u8>,
    metal_rough: Vec<u8>,
}

impl Pictures {
    fn write(&self) -> Vec<u8> {
        let mut w = vec![self.base.1 as u8];
        for b in [&self.base.0, &self.normal, &self.metal_rough] {
            w.extend_from_slice(&(b.len() as u64).to_le_bytes());
            w.extend_from_slice(b);
        }
        w
    }
    fn read(b: &[u8]) -> Option<Pictures> {
        let (&alpha, mut rest) = b.split_first()?;
        let mut next = || -> Option<Vec<u8>> {
            let n = u64::from_le_bytes(rest.get(..8)?.try_into().ok()?) as usize;
            let v = rest.get(8..8usize.checked_add(n)?)?.to_vec();
            rest = &rest[8 + n..];
            Some(v)
        };
        let base = next()?;
        let normal = next()?;
        let metal_rough = next()?;
        Some(Pictures { base: (base, alpha != 0), normal, metal_rough })
    }
}

pub(crate) fn bake_plans(objects: &[BuiltObject], all: &Materials, placed: &[crate::bake::Placed], ao_scale: f32, pictures: Option<&crate::picture::Pictures>, pose: Option<&str>) -> HashMap<PrepKey, Plan> {
    fn walk<'o>(objects: &'o [BuiltObject], parent: Mat4, out: &mut Vec<(&'o BuiltObject, Mat4)>) {
        for obj in objects {
            let world = parent * transform_matrix(&obj.transform);
            if obj.textured && !obj.mesh.is_empty() && obj.rig.is_none() && obj.follow.is_none() {
                out.push((obj, world));
            }
            walk(&obj.children, world, out);
        }
    }
    let mut list = Vec::new();
    walk(objects, Mat4::IDENTITY, &mut list);
    let lit = all.list.iter().any(|m| m.layers.iter().any(|l| l.light.is_some() || l.mask.is_some()));
    // Materials without the lights each object does not see and the layers
    // that show nowhere on it, one copy for each set left out.
    let mut without: HashMap<Vec<(u32, u32)>, std::sync::Arc<Materials>> = HashMap::new();
    let mut plans: Vec<(PrepKey, Plan)> = Vec::with_capacity(list.len());
    for &(obj, world) in &list {
        let mats = if lit {
            let local = crate::bounds::Aabb::from_points(obj.mesh.positions.iter().map(|&p| Vec3::from(p)));
            // (Spots are painted on the exact surface, up to a few cells off the mesh.)
            let b = crate::bounds::Aabb::from_points(local.corners().map(|c| world.transform_point3(c))).expand(3.0 * obj.field.cell_size() * world_scale(world));
            let off = all.layers_unseen_in(&b);
            (!off.is_empty()).then(|| without.entry(off.clone()).or_insert_with(|| std::sync::Arc::new(all.without_layers(&off))).clone())
        } else {
            None
        };
        let placed = crate::bake_depends_on_place(obj, mats.as_deref().unwrap_or(all)).is_some();
        plans.push((prep_key(obj, world), Plan { mats, placed, share: (!placed).then_some(0) }));
    }
    // Copies that depend on where they sit: by the field they were made
    // from (and picture size). Pictures laid on them stay their own.
    let mut copies: HashMap<(usize, Option<u32>), Vec<usize>> = HashMap::new();
    for (i, &(obj, _)) in list.iter().enumerate() {
        if plans[i].1.placed && !crate::picture::has_pictures(&obj.shape) {
            copies.entry((std::sync::Arc::as_ptr(&obj.field) as usize, obj.texture_size)).or_default().push(i);
        }
    }
    let mut groups: Vec<Vec<usize>> = copies.into_values().filter(|g| g.len() > 1).collect();
    groups.sort();
    let jobs: Vec<usize> = groups.iter().flatten().copied().collect();
    let looks: HashMap<usize, crate::bake::Look> = crate::par::par_map(&jobs, |&i| {
        let (obj, world) = list[i];
        let mats = plans[i].1.mats.as_deref().unwrap_or(all);
        let reach = mats.others_reach(&obj.surface_materials).max(ao_scale * 0.1);
        let near = (reach > 0.0 && pose.is_none()).then(|| placed.iter().find(|p| p.path == obj.path)).flatten().and_then(|me| {
            let list = crate::bake::near_list(placed, &obj.path, &obj.mesh, world, obj.field.cell_size() * world_scale(world), reach);
            crate::bake::neighbors(placed, &list, me.bounds, reach)
        });
        (i, crate::bake::look(&obj.mesh, &obj.field, mats, world, near.as_ref(), pictures, ao_scale))
    })
    .into_iter()
    .collect();
    let mut next = 1u32;
    for g in &groups {
        if std::env::var_os("CODETO3D_SHARE_DEBUG").is_some() {
            let first = &looks[&g[0]];
            let d: Vec<String> = g.iter().map(|i| format!("{} {:.3} {:?}", list[*i].0.path, first.difference(&looks[i]), first.channels(&looks[i]))).collect();
            eprintln!("share group: {}", d.join(", "));
        }
        // Each copy joins the first set it looks like (compared with
        // the copy that started the set), or starts its own.
        let mut sets: Vec<(usize, u32, usize)> = Vec::new();
        for &i in g {
            match sets.iter_mut().find(|(first, _, _)| looks[first].alike(&looks[&i])) {
                Some(set) => {
                    set.2 += 1;
                    plans[i].1.share = Some(set.1);
                }
                None => {
                    sets.push((i, next, 1));
                    plans[i].1.share = Some(next);
                    next += 1;
                }
            }
        }
        // One alone keeps its own pictures.
        for (first, _, n) in sets {
            if n == 1 {
                plans[first].1.share = None;
            }
        }
        if std::env::var_os("CODETO3D_SHARE_DEBUG").is_some() {
            let d: Vec<String> = g.iter().map(|i| format!("{} {:?}", list[*i].0.path, plans[*i].1.share)).collect();
            eprintln!("  shares: {}", d.join(", "));
        }
    }
    if std::env::var_os("CODETO3D_TIMES").is_some() {
        let lights_off = plans.iter().filter(|p| p.1.mats.is_some()).count();
        let shared = plans.iter().filter(|p| p.1.placed && p.1.share.is_some()).count();
        eprintln!("  file: {lights_off} of {} baked objects left out lights that do not reach them; {shared} copies that depend on where they sit share pictures", plans.len());
    }
    plans.into_iter().collect()
}

/// A clip's sample times and, at each, every bone's local (rotation, translation)
/// as its glTF joint node takes it. `Linear`: the keys alone. `Smooth`: 30
/// samples a second (and each key) along a curve through the keys (a cubic whose
/// slope at each key points from the key before to the key after; a looped clip
/// wraps around, an open one starts and ends at rest speed).
pub(crate) fn clip_frames(rig: &crate::rig::Rig, clip: &crate::ir::Clip) -> (Vec<f32>, Vec<Vec<(Quat, Vec3)>>) {
    let n = rig.bones.len();
    let empty = std::collections::BTreeMap::new();
    let keys: Vec<(f32, Vec<(Quat, Vec3)>)> = clip
        .keys
        .iter()
        .map(|crate::ir::ClipKey(t, pose)| {
            let p = if pose == "rest" { &empty } else { rig.poses.get(pose).unwrap_or(&empty) };
            let local = (0..n)
                .map(|i| {
                    let (rq, rt) = rig.rest_local(i);
                    let bp = p.get(&rig.bones[i].name).cloned().unwrap_or_default();
                    ((rq * euler_quat(bp.rotate)).normalize(), rt + rq * Vec3::from(bp.translate))
                })
                .collect();
            (*t, local)
        })
        .collect();
    // Each bone's rotations on one side of the sphere, key to key, so the
    // curve and the reader's blend take the short way round.
    let mut keys = keys;
    for k in 1..keys.len() {
        for i in 0..n {
            if keys[k].1[i].0.dot(keys[k - 1].1[i].0) < 0.0 {
                keys[k].1[i].0 = -keys[k].1[i].0;
            }
        }
    }
    if clip.ease == crate::ir::Ease::Linear || keys.len() == 1 {
        return (keys.iter().map(|k| k.0).collect(), keys.into_iter().map(|k| k.1).collect());
    }
    let last = keys.len() - 1;
    let span = keys[last].0 - keys[0].0;
    // The key before and after k (time, index), wrapping round a loop.
    let before = |k: usize| -> (f32, usize) {
        if k > 0 { (keys[k - 1].0, k - 1) } else if clip.looped && last >= 2 { (keys[last - 1].0 - span, last - 1) } else { (keys[0].0, 0) }
    };
    let after = |k: usize| -> (f32, usize) {
        if k < last { (keys[k + 1].0, k + 1) } else if clip.looped && last >= 2 { (keys[1].0 + span, 1) } else { (keys[last].0, last) }
    };
    let v4 = |q: Quat| glam::Vec4::new(q.x, q.y, q.z, q.w);
    // Slope at key k for bone i: (rotation as 4 numbers, translation).
    let slope = |k: usize, i: usize| -> (glam::Vec4, Vec3) {
        let (ta, a) = before(k);
        let (tb, b) = after(k);
        if tb - ta <= 0.0 || a == b {
            return (glam::Vec4::ZERO, Vec3::ZERO);
        }
        let here = v4(keys[k].1[i].0);
        let mut qa = v4(keys[a].1[i].0);
        let mut qb = v4(keys[b].1[i].0);
        if qa.dot(here) < 0.0 { qa = -qa; }
        if qb.dot(here) < 0.0 { qb = -qb; }
        ((qb - qa) / (tb - ta), (keys[b].1[i].1 - keys[a].1[i].1) / (tb - ta))
    };
    let mut times = Vec::new();
    let mut frames = Vec::new();
    for k in 0..last {
        let (t0, t1) = (keys[k].0, keys[k + 1].0);
        let h = t1 - t0;
        let steps = ((h * 30.0).ceil() as usize).max(1);
        for s in 0..steps {
            let u = s as f32 / steps as f32;
            let (h00, h10, h01, h11) = (2.0 * u * u * u - 3.0 * u * u + 1.0, u * u * u - 2.0 * u * u + u, -2.0 * u * u * u + 3.0 * u * u, u * u * u - u * u);
            let frame = (0..n)
                .map(|i| {
                    let (m0q, m0t) = slope(k, i);
                    let (m1q, m1t) = slope(k + 1, i);
                    let q = v4(keys[k].1[i].0) * h00 + m0q * (h10 * h) + v4(keys[k + 1].1[i].0) * h01 + m1q * (h11 * h);
                    let q = Quat::from_xyzw(q.x, q.y, q.z, q.w).normalize();
                    let t = keys[k].1[i].1 * h00 + m0t * (h10 * h) + keys[k + 1].1[i].1 * h01 + m1t * (h11 * h);
                    (q, t)
                })
                .collect::<Vec<_>>();
            times.push(t0 + u * h);
            frames.push(frame);
        }
    }
    times.push(keys[last].0);
    frames.push(keys[last].1.clone());
    // Neighbouring samples on one side of the sphere, as readers blend them.
    for f in 1..frames.len() {
        for i in 0..n {
            if frames[f][i].0.dot(frames[f - 1][i].0) < 0.0 {
                frames[f][i].0 = -frames[f][i].0;
            }
        }
    }
    (times, frames)
}
