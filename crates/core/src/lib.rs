//! codeto3d core: a signed-distance-field modeling kernel.
//!
//! Pipeline: scene IR (JSON) -> compiled SDF tree -> mesh -> glTF / PNG preview / report.

pub mod band;
pub mod bounds;
pub mod color;
pub mod compare;
pub mod flip;
mod rounded;
pub mod look;
mod font;
pub mod gltf;
pub mod inspect;
mod kept;
mod kept_steps;
pub mod interval;
pub mod ir;
pub mod light;
pub mod material;
pub mod obj;
pub mod mesh;
mod merge_cells;
pub mod noise;
mod par;
mod planar;
mod polycsg;
pub mod prim;
pub mod qef;
pub mod quality;
pub mod quadmesh;
pub mod borders;
pub mod render;
pub mod repair;
pub mod rig;
pub mod pose;
pub mod sdf;
pub mod shading;
pub mod simplify;
pub mod spatial;
pub mod check;
pub mod coplanar;
pub mod collide;
pub mod crossing;
pub mod ik;
pub mod place;
pub mod cloth;
pub mod rope;
pub mod sanity;
pub mod scatter;
pub mod strands;
mod strand_draw;
mod settle;
pub mod sticker;
pub mod surface;
pub mod tape;
pub mod uv;
pub mod warp;
pub mod bake;
pub mod pattern;
pub mod picture;
pub mod layers;
mod tubes;
mod slabs;
mod glb_read;
pub mod source;

use glam::{Mat4, Quat, Vec2, Vec3};

pub use ir::Scene;
pub use material::Materials;
pub use mesh::Mesh;
pub use render::{RenderOptions, Source, View};

#[derive(Debug, Clone)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub const DEFAULT_RESOLUTION: u32 = 160;
/// Precision of tight bounds: 1/2^7 = 1/128 of the safe box.
pub const TIGHT_BOUNDS_DEPTH: u32 = 7;
/// Default simplification tolerance, in voxels.
pub const DEFAULT_TOLERANCE: f32 = 0.25;
/// The default tolerance is never coarser than this many of an object's own
/// cells (its largest side over the scene's resolution): a small part in a
/// big scene is simplified about as an object three times its size would be
/// alone. (One: 3.5 times the triangles on a gallery of small shapes, with
/// no difference to see at its size.)
pub const OWN_TOLERANCE: f32 = 0.75;

pub fn parse_scene(json: &str) -> Result<Scene> {
    parse_scene_for(json, None, true)
}

/// `parse_scene` for a command that looks only at the object `only` (a name
/// or path, as `--object` takes it) and its children: placing runs only the
/// steps that move them (theirs, what they rest on, and for a drop or settle
/// everything placed before it), and leaves out the scatters, ropes, straps
/// and cloth they do not touch. Those objects come out exactly as in the
/// whole scene; the others may not be placed (so draw or check nothing else).
///
/// When the voxel size comes from the scene's size (the scene sets none), or
/// with `pictures` (the command sizes baked pictures: inspect, or a .glb or
/// mesh view) the picture sizes do, every place step runs (the size is the
/// placed scene's), still without the ropes, straps and cloth (the size counts
/// them as they start: see `scene_size`); and the whole scene is made when it
/// has scatters or things that wait for a cloth.
/// A group's material (an object with no shape of its own, given
/// `.material()`) goes to its children that have none of their own, and on
/// through groups inside it, as `voxelSize` does. (It was silently ignored:
/// a greenhouse frame grouped under cast iron came out white.)
fn group_materials(objs: &mut [ir::Object], from_group: Option<&ir::MaterialRef>) {
    for o in objs {
        if o.material.is_none() {
            o.material = from_group.cloned();
        }
        let pass = if o.shape.is_none() { o.material.clone() } else { None };
        group_materials(&mut o.children, pass.as_ref());
    }
}

pub fn parse_scene_for(json: &str, only: Option<&str>, pictures: bool) -> Result<Scene> {
    let mut scene: Scene =
        serde_json::from_str(json).map_err(|e| Error(format!("invalid scene: {e}")))?;
    if scene.version > ir::IR_VERSION {
        return Err(Error(format!(
            "scene uses IR version {}, this engine supports up to {}",
            scene.version,
            ir::IR_VERSION
        )));
    }
    mesh_ids(&mut scene)?;
    fn check_names(objs: &[ir::Object], parent: &str, rig: Option<&ir::Skeleton>) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        for o in objs {
            let path = object_path(parent, &o.name);
            // A bone to move with is the parent's: said now, not after the
            // parent is meshed (a dragon's saddle on "chest" with the
            // skeleton left off: 17 s, then this).
            if let Some(bone) = &o.attach {
                match rig {
                    None => return Err(Error(format!("{path}: attach {bone:?} needs a parent object with a skeleton"))),
                    Some(sk) if !sk.bones.iter().any(|b| &b.name == bone) => {
                        let names: Vec<&str> = sk.bones.iter().map(|b| b.name.as_str()).collect();
                        return Err(Error(format!("{path}: attach: the parent has no bone {bone:?} (bones: {names:?})")));
                    }
                    _ => {}
                }
            }
            if o.follow_skin && rig.is_none() {
                return Err(Error(format!("{path}: followSkin needs a parent object with a skeleton")));
            }
            if o.name.is_empty() || o.name.contains('/') {
                return Err(Error(format!("{path:?}: object names must be non-empty and contain no '/'")));
            }
            if !seen.insert(o.name.as_str()) {
                return Err(Error(format!("{path}: two sibling objects share this name")));
            }
            let t = &o.transform;
            sdf::finite3(&path, "position", t.translate)?;
            sdf::finite3(&path, "rotation", t.rotate)?;
            let s = sdf::finite3(&path, "scale", t.scale)?;
            if s.abs().min_element() < 1e-6 {
                return Err(Error(format!("{path}: scale components must not be 0, got {:?}", t.scale)));
            }
            check_length(&path, "voxelSize", o.voxel_size, false)?;
            check_length(&path, "tolerance", o.tolerance, true)?;
            if let Some(l) = &o.lods {
                check_lods(l, &path)?;
            }
            if let Some(c) = &o.collision {
                check_collision(c, &path)?;
            }
            if let Some(n) = o.texture_size {
                if !(64..=8192).contains(&n) {
                    return Err(Error(format!("{path}: textureSize must be between 64 and 8192 pixels, got {n}")));
                }
            }
            check_names(&o.children, &path, o.skeleton.as_ref())?;
        }
        Ok(())
    }
    let st = &scene.settings;
    check_length("settings", "voxelSize", st.voxel_size, false)?;
    check_length("settings", "tolerance", st.tolerance, true)?;
    if let Some(r) = st.resolution {
        if !(8..=4096).contains(&r) {
            return Err(Error(format!("settings: resolution must be between 8 and 4096, got {r}")));
        }
    }
    if let Some(Some(n)) = st.texture_size() {
        if !(64..=8192).contains(&n) {
            return Err(Error(format!("settings: textures size must be between 64 and 8192 pixels, got {n}")));
        }
    }
    if let Some(l) = &st.lods {
        check_lods(l, "settings")?;
    }
    if let Some(c) = &st.collision {
        check_collision(c, "settings")?;
    }
    check_names(&scene.objects, "", None)?;
    group_materials(&mut scene.objects, None);
    if let Some(p) = &scene.settings.pose {
        pose::check_pose_name(&scene, p).map_err(|e| Error(format!("settings: {e}")))?;
    }
    let t = crate::Watch::start();
    // Placing builds a body for every object, so the placed scene is kept on
    // disk under the scene's own text: the next command reading the same scene
    // loads it (fallen cloths with it).
    let keep = needs_placing(&scene.objects);
    // Without the named materials: a color never moves anything, so changing
    // one keeps the placing (the scene's own materials go back in after).
    let kept_at = if keep {
        let mut bare = scene.clone();
        bare.materials.clear();
        serde_json::to_vec(&bare).ok().and_then(|b| kept::key(&[b"placed scene", &b]))
    } else {
        None
    };
    if let Some(mut k) = kept_at.as_deref().and_then(load_placed) {
        k.materials = scene.materials.clone();
        k.meshes = scene.meshes.clone();
        if std::env::var_os("CODETO3D_TIMES").is_some() {
            eprintln!("scene read and placed (kept from before) in {:.2} s", t.secs());
        }
        return Ok(k);
    }
    // Only what `only` needs (see above), kept under its own key.
    let (only, all_steps) = match only {
        Some(f) if keep => place::only_for(&scene, f, pictures)?.map_or((None, false), |(a, all)| (Some(a), all)),
        _ => (None, false),
    };
    let kept_at = match &only {
        Some(asked) => kept_at.and_then(|_| {
            let mut bare = scene.clone();
            bare.materials.clear();
            let b = serde_json::to_vec(&bare).ok()?;
            kept::key(&[b"placed scene for", asked.join("\n").as_bytes(), &b])
        }),
        None => kept_at,
    };
    if let (Some(mut k), Some(_)) = (kept_at.as_deref().and_then(load_placed), &only) {
        k.materials = scene.materials.clone();
        k.meshes = scene.meshes.clone();
        if std::env::var_os("CODETO3D_TIMES").is_some() {
            eprintln!("scene read and placed for {} (kept from before) in {:.2} s", only.as_deref().unwrap_or_default().join(", "), t.secs());
        }
        return Ok(k);
    }
    let times = std::env::var_os("CODETO3D_TIMES").is_some();
    let step = |what: &str, since: &crate::Watch| {
        if times {
            eprintln!("  placing: {what} in {:.2} s", since.secs());
        }
    };
    let ts = crate::Watch::start();
    let mats = Materials::from_scene(&scene)?;
    // A scene meant to be seen in a pose is placed in it: steps, scatters,
    // ropes and cloth meet the posed shapes (taken back out before it is kept).
    if let Some(p) = scene.settings.pose.clone() {
        pose::pose_scene(&mut scene, &mats, &p)?;
    }
    // What is placed on a cloth (or a rope or strap) waits for it: kept out of
    // the scene (its steps and shapes put aside) until the cloth has fallen.
    let later = place::after_cloth(&scene);
    // Mistakes that cost nothing to find are found now, not after minutes of
    // placing, cloth and ropes: names that point at nothing, and the shapes of
    // what waits for the cloth (an outline crossing itself).
    place::precheck(&scene, &mats, &later)?;
    step("first checks", &ts);
    let mut aside = Vec::new();
    for chain in &later {
        let o = place::get_mut(&mut scene.objects, chain);
        aside.push((std::mem::take(&mut o.place), o.shape.take(), o.scatter.take(), o.strap.take()));
    }
    // Scatter patterns are left out while the rest is placed (the spatial world
    // skips them); then their copies land on the placed scene. Each step and
    // each scatter is kept on its own (see `kept_steps`), with cloth too: keyed
    // by what it is placed against and what is near, a cloth by its worked-out
    // sheet (written into its shape).
    let ts = crate::Watch::start();
    scene.placed = place::resolve_only(&mut scene, &mats, true, if all_steps { None } else { only.as_deref() })?;
    step("place steps (onTop, against, drop, settle)", &ts);
    if let Some(asked) = &only {
        // Nothing asked is scattered, a rope, strap or cloth, or waits for one.
        for (chain, (steps, shape, scatter, strap)) in later.iter().zip(aside) {
            let o = place::get_mut(&mut scene.objects, chain);
            o.place = steps;
            o.shape = shape;
            o.scatter = scatter;
            o.strap = strap;
        }
        if times {
            eprintln!("scene read and placed for {} (the rest left out) in {:.2} s", asked.join(", "), t.secs());
        }
        pose::unpose_scene(&mut scene);
        if let Some(at) = &kept_at {
            save_placed(at, &scene);
        }
        return Ok(scene);
    }
    let ts = crate::Watch::start();
    let scattered = scatter::resolve(&mut scene, &mats, true)?;
    step("scatter", &ts);
    scene.placed.extend(scattered);
    // Ropes, straps and cloth last: they hang over, wrap and lie on the placed scene.
    let ts = crate::Watch::start();
    let mats = Materials::from_scene(&scene)?;
    // Each rope and strap is kept on its own even with cloth: keyed by the
    // objects near it as they are now (a cloth worked out above, or kept).
    let roped = rope::resolve(&mut scene, &mats, None, true)?;
    step("ropes, straps and cloth", &ts);
    scene.placed.extend(roped);
    // Then what waited for them: placed, then scattered on, then strapped.
    if !later.is_empty() {
        let ts = crate::Watch::start();
        let mut straps = Vec::new();
        for (chain, (steps, shape, scatter, strap)) in later.iter().zip(aside) {
            let o = place::get_mut(&mut scene.objects, chain);
            o.place = steps;
            o.shape = shape;
            o.scatter = scatter;
            o.strap = strap;
        }
        // By path: scattering adds objects, so places in the lists move.
        let mut entries = Vec::new();
        place::flatten(&scene.objects, "", &mut Vec::new(), &mut entries);
        for e in &entries {
            if later.contains(&e.chain) && place::get(&scene.objects, &e.chain).strap.is_some() {
                straps.push(e.path.clone());
            }
        }
        let mats = Materials::from_scene(&scene)?;
        let placed = place::resolve(&mut scene, &mats, keep)?;
        step("place steps waiting for cloth, ropes and straps", &ts);
        scene.placed.extend(placed);
        let ts = crate::Watch::start();
        let scattered = scatter::resolve(&mut scene, &mats, keep)?;
        step("scatter waiting for cloth, ropes and straps", &ts);
        scene.placed.extend(scattered);
        if !straps.is_empty() {
            let ts = crate::Watch::start();
            let mats = Materials::from_scene(&scene)?;
            let roped = rope::resolve(&mut scene, &mats, Some(&straps), true)?;
            step("straps waiting for cloth and ropes", &ts);
            scene.placed.extend(roped);
        }
    }
    if std::env::var_os("CODETO3D_TIMES").is_some() {
        eprintln!("scene read and placed in {:.2} s", t.secs());
    }
    pose::unpose_scene(&mut scene);
    if let Some(at) = &kept_at {
        save_placed(at, &scene);
    }
    Ok(scene)
}

/// What an object's kept surface depends on (see `kept`), as two byte strings:
/// the object itself and what it draws from the scene. Only what changes the
/// surface: not its name, place or children, nor what only checks and inspect
/// read (`pieces`, `setInto`, lods, collision, picture size), and from the scene
/// only the materials, shared shapes and pictures it uses. Shared shapes and
/// pictures stand in by what they hold, not their ids (the TS side numbers them
/// in the order it meets them: a shape shared in one object shifted every other
/// object's ids). None when a shared shape is missing or refers to itself.
///
/// `mesh_only`: only what the mesh itself reads, for an object whose surface
/// goes into baked pictures. Its mesh is all white and its materials are merged
/// by kind (see `merge_painted_materials`), so the materials stand in by their
/// kind (see/through and glow), not their colors, patterns, wear and layers;
/// color nodes by none of their color; and paint that only colors (its region
/// sets no material of its own) is left out. The pictures (and what else reads
/// colors) are keyed by the full key.
/// The edges of a skinned mesh too coarse for `sk`'s weights: longer than
/// the grid's own (which simplifying made), with weights at their ends more
/// apart than simplifying lets through. As places in the index list
/// (triangle * 3 + side). (Some even in a mesh made for these weights: where
/// the weights jump, at a hard joint or between a wing membrane's bones, the
/// grid cannot follow them.)
fn skin_coarse(sk: &ir::Skeleton, shape: &sdf::Sdf, mesh: &Mesh, cell: f32, path: &str) -> Option<Vec<u32>> {
    let keys = rig::skin_keys(sk, shape, mesh, cell, path).ok()?;
    let long = (cell * 2.0) * (cell * 2.0);
    let p = |i: u32| Vec3::from(mesh.positions[i as usize]);
    let mut out = Vec::new();
    for (t, tri) in mesh.indices.chunks_exact(3).enumerate() {
        for e in 0..3 {
            let (a, b) = (tri[e], tri[(e + 1) % 3]);
            if p(a).distance_squared(p(b)) > long && simplify::skin_diff(&keys[a as usize], &keys[b as usize]) > simplify::SKIN_STEP {
                out.push((t * 3 + e) as u32);
            }
        }
    }
    Some(out)
}

/// Whether a skinned mesh kept from other weights (see `object_key`) bends
/// as smoothly with `sk`'s: next to no edge too coarse for them that was not
/// too coarse for those it was made for (a softer joint needs more rings
/// across it than a hard one had).
fn skin_fits(sk: &ir::Skeleton, shape: &sdf::Sdf, k: &kept::Kept, path: &str) -> bool {
    let Some(now) = skin_coarse(sk, shape, &k.mesh, k.cell, path) else { return false };
    let was: std::collections::HashSet<u32> = k.skin_coarse.iter().copied().collect();
    let new = now.iter().filter(|e| !was.contains(e)).count();
    if std::env::var_os("CODETO3D_SKIN_DEBUG").is_some() {
        eprintln!("skin fits {path}: {new} edges newly too coarse (of {}; {} before)", k.mesh.indices.len(), was.len());
    }
    // Edges at the edge of "too coarse" flip either way with any change of
    // weights (smoothing alone flipped 4 to 8 on a 330-triangle arm, past the
    // old limit of 2, so a small rig was meshed again about one time in seven);
    // a joint really too hard for the mesh adds about as many as there were.
    new <= 2 + k.mesh.indices.len() / 2000 + was.len() / 8
}

fn object_key(scene: &Scene, obj: &ir::Object, textured: bool, inline_material: Option<&str>, mesh_only: bool) -> Option<(Vec<u8>, Vec<u8>)> {
    use serde_json::Value;
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    fn digest(b: &[u8]) -> String {
        use std::hash::{Hash, Hasher};
        let h = |salt: u8| {
            let mut s = std::collections::hash_map::DefaultHasher::new();
            salt.hash(&mut s);
            b.hash(&mut s);
            s.finish()
        };
        format!("{:016x}{:016x}", h(1), h(2))
    }
    struct Walk<'a> {
        scene: &'a Scene,
        defs: HashMap<String, Option<String>>,
        images: HashMap<String, String>,
        mats: BTreeSet<String>,
        mesh_only: bool,
    }
    /// Whether a paint region only colors: it names no material (nor a shared
    /// shape or picture, which could).
    fn colors_only(v: &Value) -> bool {
        match v {
            Value::Object(m) => {
                !m.contains_key("material") && !m.contains_key("views") && !matches!(m.get("op").and_then(Value::as_str), Some("ref" | "picture")) && m.values().all(colors_only)
            }
            Value::Array(a) => a.iter().all(colors_only),
            _ => true,
        }
    }
    impl Walk<'_> {
        /// `v` with each shared shape's and picture's id put as what it holds.
        fn walk(&mut self, v: &mut Value) -> Option<()> {
            if self.mesh_only {
                // Paint that only colors: the mesh is the same without it.
                while let Value::Object(m) = v {
                    if m.get("op").and_then(Value::as_str) != Some("paint") || !m.get("region").is_some_and(colors_only) {
                        break;
                    }
                    let child = m.remove("child")?;
                    *v = child;
                }
                if let Value::Object(m) = v {
                    if m.get("op").and_then(Value::as_str) == Some("color") {
                        m.insert("color".into(), Value::Null);
                    }
                }
            }
            match v {
                Value::Object(m) => {
                    if m.get("op").and_then(Value::as_str) == Some("ref") {
                        if let Some(Value::String(d)) = m.get_mut("def") {
                            *d = self.def(d)?;
                        }
                    }
                    for (k, c) in m.iter_mut() {
                        match (k.as_str(), c) {
                            ("material", Value::String(n)) => {
                                self.mats.insert(n.clone());
                            }
                            ("views", Value::Array(views)) => {
                                for view in views.iter_mut() {
                                    if let Some(Value::String(id)) = view.get_mut("image") {
                                        *id = self.image(id);
                                    }
                                }
                            }
                            (_, c) => self.walk(c)?,
                        }
                    }
                }
                Value::Array(a) => a.iter_mut().try_for_each(|c| self.walk(c))?,
                _ => {}
            }
            Some(())
        }
        fn def(&mut self, name: &str) -> Option<String> {
            match self.defs.get(name) {
                Some(Some(d)) => return Some(d.clone()),
                // Being worked out: it refers to itself.
                Some(None) => return None,
                None => {}
            }
            self.defs.insert(name.to_string(), None);
            let mut v = serde_json::to_value(self.scene.defs.get(name)?).ok()?;
            self.walk(&mut v)?;
            let d = format!("def:{}", digest(&serde_json::to_vec(&v).ok()?));
            self.defs.insert(name.to_string(), Some(d.clone()));
            Some(d)
        }
        fn image(&mut self, id: &str) -> String {
            let scene = self.scene;
            self.images
                .entry(id.to_string())
                .or_insert_with(|| match scene.images.get(id) {
                    Some(data) => format!("image:{}", digest(data.as_bytes())),
                    None => format!("missing image:{id}"),
                })
                .clone()
        }
    }
    let mut own = obj.clone();
    own.name.clear();
    own.children.clear();
    own.transform = ir::Transform::default();
    own.pieces = None;
    own.set_into.clear();
    own.layered = false;
    own.lods = None;
    own.collision = None;
    own.texture_size = None;
    // Whether it bakes is in `textured`.
    own.textures = None;
    own.place.clear();
    // Which bone carries it moves it, not its surface.
    own.attach = None;
    own.aim = None;
    // Of a skeleton, only where its bones are and which parts each moves:
    // poses, smoothing, blends, strengths and axes change the weights, not
    // the surface (worked out again from the kept mesh; one whose skin would
    // bend too coarsely with the new weights is made again, see
    // `skin_fits`). Adding .smooth(6) to a dragon re-meshed all of it (24 s)
    // for 0.3 s of weights.
    if let Some(sk) = &mut own.skeleton {
        sk.poses.clear();
        sk.smooth = 0;
        sk.blend = None;
        sk.chain_blend = None;
        sk.orient = ir::Orient::default();
        for b in &mut sk.bones {
            b.blend = None;
            b.strength = None;
            b.orient = None;
            b.roll = 0.0;
        }
    }
    // A material as the mesh reads it (see `mesh_only`): its kind.
    let kind = |d: &ir::MaterialDef| ir::MaterialDef {
        opacity: d.opacity,
        emissive: d.emissive.clone(),
        emissive_strength: d.emissive_strength,
        clearcoat: d.clearcoat,
        clearcoat_roughness: d.clearcoat_roughness,
        sheen_color: d.sheen_color.clone(),
        sheen_roughness: d.sheen_roughness,
        transmission: d.transmission,
        ior: d.ior,
        thickness: d.thickness,
        attenuation_color: d.attenuation_color.clone(),
        attenuation_distance: d.attenuation_distance,
        specular: d.specular,
        specular_color: d.specular_color.clone(),
        subsurface: d.subsurface,
        subsurface_color: d.subsurface_color.clone(),
        subsurface_radius: d.subsurface_radius,
        ..Default::default()
    };
    if mesh_only {
        if let Some(ir::MaterialRef::Inline(d)) = &own.material {
            own.material = Some(ir::MaterialRef::Inline(kind(d)));
        }
    }
    let mut own = serde_json::to_value(&own).ok()?;
    let mut w = Walk { scene, defs: HashMap::new(), images: HashMap::new(), mats: BTreeSet::new(), mesh_only };
    w.walk(&mut own)?;
    // Only the materials it names: a color changed on another object makes
    // nothing again. By name: kept material numbers are turned into this
    // scene's by name (see `kept::Kept::renumber`).
    let used: BTreeMap<&String, ir::MaterialDef> =
        scene.materials.iter().filter(|(n, _)| w.mats.contains(n.as_str())).map(|(n, d)| (n, if mesh_only { kind(d) } else { d.clone() })).collect();
    // An inline material is in the table under the path of the first object
    // that has it: that name, for the same reason.
    // The scene's own layers and lights paint every material (not the mesh).
    let lit = (!mesh_only).then_some((&scene.settings.layers, &scene.settings.lights));
    let shared = serde_json::to_vec(&(scene.version, textured, used, inline_material, lit)).ok()?;
    Some((serde_json::to_vec(&own).ok()?, shared))
}

/// The materials an object's shape names (through shared shapes too), and
/// its own when named.
fn material_names(scene: &Scene, obj: &ir::Object) -> std::collections::BTreeSet<String> {
    fn walk(scene: &Scene, v: &serde_json::Value, seen: &mut std::collections::HashSet<String>, out: &mut std::collections::BTreeSet<String>) {
        match v {
            serde_json::Value::Object(m) => {
                if let Some(serde_json::Value::String(n)) = m.get("material") {
                    out.insert(n.clone());
                }
                if m.get("op").and_then(|o| o.as_str()) == Some("ref") {
                    if let Some(d) = m.get("def").and_then(|d| d.as_str()) {
                        if seen.insert(d.to_string()) {
                            if let Some(node) = scene.defs.get(d).and_then(|n| serde_json::to_value(n).ok()) {
                                walk(scene, &node, seen, out);
                            }
                        }
                    }
                }
                m.values().for_each(|c| walk(scene, c, seen, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|c| walk(scene, c, seen, out)),
            _ => {}
        }
    }
    let mut out = std::collections::BTreeSet::new();
    if let Some(ir::MaterialRef::Id(n)) = &obj.material {
        out.insert(n.clone());
    }
    if let Some(s) = obj.shape.as_ref().and_then(|s| serde_json::to_value(s).ok()) {
        walk(scene, &s, &mut Default::default(), &mut out);
    }
    out
}

fn needs_placing(objs: &[ir::Object]) -> bool {
    objs.iter().any(|o| !o.place.is_empty() || o.scatter.is_some() || o.rope.is_some() || o.strap.is_some() || o.cloth.is_some() || needs_placing(&o.children))
}

/// A placed scene as kept on disk: the scene, what placement said, and what
/// is not part of the scene's own text: the objects a chain marked, and each
/// fallen cloth's surface (by object path).
#[derive(serde::Serialize, serde::Deserialize)]
struct Placed {
    scene: Scene,
    placed: Vec<String>,
    up_to: Vec<String>,
    cloths: Vec<KeptCloth>,
    moved: Vec<String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct KeptCloth {
    path: String,
    points: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
    half: f32,
}

/// The object at `path` (names joined by '/').
fn object_at<'a>(objs: &'a mut [ir::Object], path: &str) -> Option<&'a mut ir::Object> {
    let (first, rest) = match path.split_once('/') {
        Some((a, b)) => (a, Some(b)),
        None => (path, None),
    };
    let o = objs.iter_mut().find(|o| o.name == first)?;
    match rest {
        Some(r) => object_at(&mut o.children, r),
        None => Some(o),
    }
}

fn save_placed(at: &std::path::Path, scene: &Scene) {
    fn up_to(objs: &[ir::Object], parent: &str, out: &mut Vec<String>) {
        for o in objs {
            let path = object_path(parent, &o.name);
            if o.pieces_up_to {
                out.push(path.clone());
            }
            up_to(&o.children, &path, out);
        }
    }
    fn cloths(objs: &[ir::Object], parent: &str, out: &mut Vec<KeptCloth>) {
        for o in objs {
            let path = object_path(parent, &o.name);
            if let Some(c) = &o.cloth_surface {
                out.push(KeptCloth { path: path.clone(), points: c.points.iter().map(|p| p.to_array()).collect(), triangles: c.triangles.clone(), half: c.half });
            }
            cloths(&o.children, &path, out);
        }
    }
    let mut marked = Vec::new();
    up_to(&scene.objects, "", &mut marked);
    let mut fallen = Vec::new();
    cloths(&scene.objects, "", &mut fallen);
    // Without the mesh files' bytes (tens of megabytes): the scene read gives them back.
    let mut bare = scene.clone();
    bare.meshes.clear();
    let p = Placed { scene: bare, placed: scene.placed.clone(), up_to: marked, cloths: fallen, moved: scene.moved.clone() };
    if let Ok(text) = serde_json::to_vec(&p) {
        kept::save_bytes(at, &text);
    }
}

fn load_placed(at: &std::path::Path) -> Option<Scene> {
    let p: Placed = serde_json::from_slice(&kept::load_bytes(at)?).ok()?;
    let mut scene = p.scene;
    scene.placed = p.placed;
    scene.moved = p.moved;
    for path in &p.up_to {
        object_at(&mut scene.objects, path)?.pieces_up_to = true;
    }
    for c in p.cloths {
        object_at(&mut scene.objects, &c.path)?.cloth_surface =
            Some(std::sync::Arc::new(ir::ClothSurface { points: c.points.into_iter().map(Vec3::from).collect(), triangles: c.triangles, half: c.half }));
    }
    Some(scene)
}

/// Gives each mesh file of the scene its digest as its id (and the
/// `meshShape` nodes naming it too): everything kept between commands is
/// keyed by the text of the shapes, so it then follows the file's bytes, not
/// the name the front end gave it.
fn mesh_ids(scene: &mut Scene) -> Result<()> {
    use serde_json::Value;
    if scene.meshes.is_empty() {
        return Ok(());
    }
    let files = std::mem::take(&mut scene.meshes);
    let mut to = std::collections::HashMap::new();
    let mut renamed = std::collections::BTreeMap::new();
    for (id, f) in files {
        let d = source::digest(&f.data);
        to.insert(id, d.clone());
        renamed.entry(d).or_insert(f);
    }
    if to.iter().any(|(a, b)| a != b) {
        fn rewrite(v: &mut Value, to: &std::collections::HashMap<String, String>) {
            match v {
                Value::Object(m) => {
                    if m.get("op").and_then(Value::as_str) == Some("meshShape") {
                        if let Some(Value::String(f)) = m.get_mut("file") {
                            if let Some(d) = to.get(f.as_str()) {
                                *f = d.clone();
                            }
                        }
                    }
                    m.values_mut().for_each(|c| rewrite(c, to));
                }
                Value::Array(a) => a.iter_mut().for_each(|c| rewrite(c, to)),
                _ => {}
            }
        }
        let mut v = serde_json::to_value(&*scene).map_err(|e| Error(format!("invalid scene: {e}")))?;
        rewrite(&mut v, &to);
        *scene = serde_json::from_value(v).map_err(|e| Error(format!("invalid scene: {e}")))?;
    }
    scene.meshes = renamed;
    Ok(())
}

/// An optional length in meters: finite, positive (or zero when `zero_ok`), at most MAX_COORD.
fn check_length(path: &str, name: &str, v: Option<f32>, zero_ok: bool) -> Result<()> {
    match v {
        Some(v) if !(v.is_finite() && v <= sdf::MAX_COORD && (v > 0.0 || (zero_ok && v == 0.0))) => {
            let what = if zero_ok { ">= 0" } else { "> 0" };
            Err(Error(format!("{path}: {name} must be a number {what} and at most {}, got {v}", sdf::MAX_COORD)))
        }
        _ => Ok(()),
    }
}

/// "parent/name", or "name" at the top level.
pub fn object_path(parent: &str, name: &str) -> String {
    if parent.is_empty() { name.to_string() } else { format!("{parent}/{name}") }
}

/// An object after meshing, still in its own local space.
/// Displacements whose bumps (every 1/frequency) are under 4 cells across and
/// deeper than a quarter cell: (amplitude, bump size). And roundings between a
/// third of a cell and a cell (thinner ones the simplifier takes out; these it
/// cannot): their radii. Scaling inside the shape is not followed.
fn fine_bumps(s: &sdf::Sdf, voxel: f32, out: &mut Vec<(f32, f32)>, rounds: &mut Vec<f32>) {
    use sdf::Sdf;
    let mut round = |r: f32| {
        if r > 0.0 && r < voxel * 1.1 {
            rounds.push(r);
        }
    };
    match s {
        Sdf::Displace { amp, freq, child, .. } => {
            let across = 1.0 / freq;
            if across < voxel * 4.0 && amp.abs() > voxel * 0.25 {
                out.push((*amp, across));
            }
            fine_bumps(child, voxel, out, rounds);
        }
        Sdf::Prim { prim, .. } => match prim {
            prim::Prim::Box { round: r, .. } | prim::Prim::Cylinder { round: r, .. } | prim::Prim::Extrude { round: r, .. } => round(*r),
            _ => {}
        },
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().for_each(|c| fine_bumps(c, voxel, out, rounds)),
        Sdf::Subtract { base, cut, .. } => {
            fine_bumps(base, voxel, out, rounds);
            fine_bumps(cut, voxel, out, rounds);
        }
        other => {
            if let Some(c) = bounds::single_child(other) {
                fine_bumps(c, voxel, out, rounds);
            }
        }
    }
}

/// The length of the edges rounded by less than a cell (as `fine_bumps`
/// finds them), copies and stretches followed: each such edge costs a strip
/// of small triangles all along it.
fn thin_round_length(s: &sdf::Sdf, voxel: f32) -> f32 {
    use sdf::Sdf;
    let thin = |r: f32| r > 0.0 && r < voxel * 1.1;
    match s {
        Sdf::Prim { prim, .. } => match prim {
            prim::Prim::Box { half, round } if thin(*round) => 8.0 * (*half - Vec3::splat(*round)).max(Vec3::ZERO).element_sum(),
            prim::Prim::Cylinder { r, half_h: _, round } if thin(*round) => 2.0 * std::f32::consts::TAU * r,
            prim::Prim::Extrude { poly, half_d, round } if thin(*round) => match poly.corners() {
                Some(c) => {
                    let around: f32 = (0..c.len()).map(|i| c[i].distance(c[(i + 1) % c.len()])).sum();
                    // Both caps' edges, and the corners down the sides.
                    2.0 * around + c.len().min(64) as f32 * 2.0 * half_d
                }
                None => 0.0,
            },
            _ => 0.0,
        },
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().map(|c| thin_round_length(c, voxel)).sum(),
        Sdf::Subtract { base, cut, .. } => thin_round_length(base, voxel) + thin_round_length(cut, voxel),
        Sdf::Transform { s: st, child, .. } => thin_round_length(child, voxel / st.min_element().max(1e-9)) * st.max_element(),
        Sdf::Repeat { count, child, .. } => thin_round_length(child, voxel) * count.x.max(1.0) * count.y.max(1.0) * count.z.max(1.0),
        Sdf::Mirror { axes, child } => thin_round_length(child, voxel) * (1 << axes.iter().filter(|&&a| a).count()) as f32,
        Sdf::RadialRepeat { count, child, .. } => thin_round_length(child, voxel) * count.max(1.0),
        other => bounds::single_child(other).map_or(0.0, |c| thin_round_length(c, voxel)),
    }
}

/// The smallest displacement amplitude in the shape (its own units; scaling
/// inside the shape is not followed), or None without one.
fn least_displace(s: &sdf::Sdf) -> Option<f32> {
    use sdf::Sdf;
    let min = |a: Option<f32>, b: Option<f32>| match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (x, None) => x,
        (None, y) => y,
    };
    match s {
        Sdf::Displace { amp, child, .. } => min(Some(amp.abs()), least_displace(child)),
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().map(least_displace).fold(None, min),
        Sdf::Subtract { base, cut, .. } => min(least_displace(base), least_displace(cut)),
        Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => least_displace(base),
        other => bounds::single_child(other).and_then(least_displace),
    }
}

/// The shape with its displacements taken out (what a mesh that lost its
/// bumps is close to).
fn without_displace(s: &sdf::Sdf) -> sdf::Sdf {
    use sdf::Sdf;
    match s {
        Sdf::Displace { child, .. } => without_displace(child),
        Sdf::Union { children, k } => Sdf::Union { children: children.iter().map(without_displace).collect(), k: *k },
        Sdf::Intersect { children, k } => Sdf::Intersect { children: children.iter().map(without_displace).collect(), k: *k },
        Sdf::Subtract { base, cut, k } => Sdf::Subtract { base: Box::new(without_displace(base)), cut: Box::new(without_displace(cut)), k: *k },
        Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => without_displace(base),
        other => match bounds::single_child(other) {
            Some(c) => other.with_child(without_displace(c)),
            None => other.clone(),
        },
    }
}

/// How far the mesh may lie off the bumpy surface, on average, against the
/// bumps' own average height, before they count as flattened.
const FLAT_BUMPS: f64 = 0.3;

/// Whether simplifying flattened the shape's displace bumps: they are not
/// much deeper than the tolerance, and the mesh lies off the bumpy surface
/// by more than `FLAT_BUMPS` of the bumps' own height, on average (rippled water 7 cm deep at a 5 cm tolerance: 1,292 nearly
/// flat triangles, off by 56%; at 1.75 cm, 28%, the ripples show). The
/// smallest amplitude and that share, when so.
/// Rounded down to two figures (a setting suggested as at most or at least
/// so much must not land on the wrong side).
fn down2(v: f32) -> f64 {
    let v = v as f64;
    if !(v > 0.0 && v.is_finite()) {
        return v;
    }
    let scale = 10f64.powi(1 - v.log10().floor() as i32);
    let d = (v * scale).floor() / scale;
    (d * 1e9).round() / 1e9
}

/// Bumps deeper than this many tolerances are kept by simplifying (both bump
/// warnings use it, so the fix one gives never brings on the other).
const BUMPS_KEPT_OVER_TOLERANCE: f32 = 4.5;

fn bumps_flattened(shape: &sdf::Sdf, mesh: &Mesh, tolerance: f32) -> Option<(f32, f32)> {
    let amp = least_displace(shape)?;
    if !(amp < tolerance * BUMPS_KEPT_OVER_TOLERANCE) || mesh.indices.is_empty() {
        return None;
    }
    let plain = without_displace(shape);
    let tris = mesh.indices.len() / 3;
    let stride = tris.div_ceil(3000).max(1);
    let p = |i: u32| Vec3::from(mesh.positions[i as usize]);
    let (mut off, mut bump) = (0.0f64, 0.0f64);
    for t in mesh.indices.chunks_exact(3).step_by(stride) {
        // The middle of each triangle and of its corners: where a flat
        // triangle over a bump strays most, and where it is pinned.
        let c = (p(t[0]) + p(t[1]) + p(t[2])) / 3.0;
        for q in [c, (c + p(t[0])) * 0.5, (c + p(t[1])) * 0.5, (c + p(t[2])) * 0.5] {
            let (d, d0) = (shape.sample(q).d, plain.sample(q).d);
            off += d.abs() as f64;
            bump += (d - d0).abs() as f64;
        }
    }
    (off > bump * FLAT_BUMPS).then_some((amp, (off / bump) as f32))
}

/// Triangles a strip along a thin rounded edge costs per cell of its length
/// (a 6.3 x 0.6 x 10.6 m slab rounded 3 cm on 6 cm cells: 4,268 triangles
/// alone, about 5,000 joined to more; sharp, 12).
const THIN_ROUND_TRIANGLES_PER_CELL: f32 = 4.0;

#[derive(Clone)]
pub struct BuiltObject {
    pub name: String,
    pub path: String,
    /// A look-alike of the object at this path (the same object, only moved
    /// or turned): built once, its mesh shared.
    pub copy_of: Option<String>,
    pub mesh: Mesh,
    pub transform: ir::Transform,
    /// Cell size used for meshing, in the object's own space.
    pub voxel_size: f32,
    /// The cell size that was asked for (local space); larger `voxel_size` means
    /// the grid hit its cell cap.
    pub requested_voxel: f32,
    /// Set when thin walls made the object mesh again with smaller cells: the cell
    /// size it would have had.
    pub auto_detail: Option<f32>,
    /// Walls too thin even for automatic detail: (their thickness, the cell size
    /// they would need).
    pub too_thin: Option<(f32, f32, bool)>,
    /// How far the mesh may stray from the exact shape (object space).
    pub tolerance: f32,
    /// The object's triangle budget, if any.
    pub max_triangles: Option<u32>,
    /// Lower-detail meshes for far away, most detailed first (none unless asked).
    pub lods: Vec<Mesh>,
    /// Which asked level each of `lods` is (a level that could not get simpler
    /// within its error is left out).
    pub lod_levels: Vec<usize>,
    /// How many levels were asked for (by the object or the scene).
    pub lods_asked: usize,
    /// Collision shape for physics engines, in the object's own space (none unless asked).
    pub collider: Option<collide::Collider>,
    /// Why a collision asked on this object itself was not made (shown by inspect).
    pub collision_skipped: Option<&'static str>,
    /// Baked picture size asked for this object.
    pub texture_size: Option<u32>,
    /// The cell (object space) an automatic picture size is made for: about two
    /// pixels per cell (see `bake::auto_size`). The object's own cell, but no finer
    /// than the scene's texture cell (`scene_texel_cell`), so small objects with
    /// fine voxels do not get big pictures, and a material pattern keeps about
    /// three pixels across (finer than the object's cell if need be).
    pub texel_cell: f32,
    /// The cell a sticker on the object (lettering, a label) needs, when it
    /// has one: only the patches it lies on get pixels that fine (see
    /// `bake::texel_plan`).
    pub sticker_cell: Option<f32>,
    /// The scene bakes pictures: colors live there, not in the mesh's corners.
    pub textured: bool,
    pub expected_pieces: Option<u32>,
    /// `expected_pieces` is the most, not the exact number (a chain's links).
    pub pieces_up_to: bool,
    /// A cloth: where it folds onto itself it seals pockets and leaves crumbs,
    /// which say nothing about a mistake.
    pub cloth: bool,
    /// Named shape parts and their bounds in the object's local space.
    pub parts: Vec<(String, bounds::Aabb)>,
    /// Bones and skin weights for `mesh`'s vertices, if the object has a skeleton.
    pub rig: Option<rig::Rig>,
    /// The parent's bone this object follows rigidly.
    pub attach: Option<String>,
    /// With `attach`: the point it keeps pointing at (see `ir::Aim`).
    pub aim: Option<ir::Aim>,
    /// Weights for bending with the parent's skeleton (`followSkin`).
    pub follow: Option<rig::SharedSkin>,
    /// The field the mesh was made from (for exact normals at sharp edges).
    pub field: std::sync::Arc<mesh::Field>,
    /// Parts too thin for the voxel grid (inspect warnings).
    pub thin: Vec<String>,
    /// Centers of the loose crumbs removed after meshing (object space).
    pub crumbs: Vec<Vec3>,
    pub children: Vec<BuiltObject>,
    /// Where its surface is kept on disk (see `kept`), if it is: what it was
    /// made from, so its baked pictures can be kept too.
    pub kept: Option<std::path::PathBuf>,
    /// Its surface's own key without the materials' settings (shape, paint,
    /// colors, which materials by name): with the materials' looks where it
    /// sits, what its baked pictures are kept by (see `gltf`).
    pub look_key: Option<String>,
    /// Every material it can show (named in its shape, its own, the default).
    pub named_materials: Vec<u32>,
    /// The object's shape (local space), to tell which part a point is on.
    pub shape: std::sync::Arc<sdf::Sdf>,
    /// Every material on the full-detail surface, by material index. With
    /// textures, paints live in the pictures and may own no triangles.
    pub surface_materials: Vec<u32>,
    /// Vertex pairs of shells that overlap without sharing an edge (thin parts
    /// made on their own, sunk into the rest): one piece, not two.
    pub joined: Vec<[u32; 2]>,
    /// The cells of the thin parts, when they were made on their own.
    pub fine_voxel: Option<f32>,
    /// Made exactly from its flat sides (see `polycsg`, `exact_prism`): each
    /// triangle's own direction is the side's.
    pub exact: bool,
    /// What makes it mesh as it does (`alike_key`; none when it is made on
    /// its own whatever: a skeleton, a follower): to say why two objects of
    /// one shape were meshed apart.
    pub alike: Option<std::sync::Arc<String>>,
    /// Strands grown on the object (hair, fur, grass), in its own space.
    pub strands: Option<std::sync::Arc<strands::Strands>>,
}

impl BuiltObject {
    /// This object alone (no children, no skeleton) with another mesh: a level of
    /// detail to write.
    pub fn with_mesh(&self, mesh: Mesh) -> BuiltObject {
        BuiltObject {
            name: self.name.clone(),
            path: self.path.clone(),
            copy_of: self.copy_of.clone(),
            mesh,
            transform: self.transform.clone(),
            voxel_size: self.voxel_size,
            requested_voxel: self.requested_voxel,
            auto_detail: self.auto_detail,
            too_thin: self.too_thin,
            tolerance: self.tolerance,
            max_triangles: self.max_triangles,
            lods: Vec::new(),
            lod_levels: Vec::new(),
            lods_asked: 0,
            collider: None,
            collision_skipped: None,
            texture_size: self.texture_size,
            texel_cell: self.texel_cell,
            sticker_cell: self.sticker_cell,
            kept: None,
            textured: self.textured,
            expected_pieces: self.expected_pieces,
            pieces_up_to: self.pieces_up_to,
            cloth: self.cloth,
            parts: self.parts.clone(),
            rig: None,
            attach: self.attach.clone(),
            aim: self.aim.clone(),
            follow: None,
            thin: Vec::new(),
            crumbs: Vec::new(),
            field: self.field.clone(),
            children: Vec::new(),
            shape: self.shape.clone(),
            surface_materials: self.surface_materials.clone(),
            look_key: self.look_key.clone(),
            named_materials: self.named_materials.clone(),
            joined: Vec::new(),
            fine_voxel: self.fine_voxel,
            exact: self.exact,
            alike: self.alike.clone(),
            strands: None,
        }
    }

    /// The export mesh: sharp edges split, normals per side, and for every vertex the
    /// `mesh` vertex it came from.
    pub fn shaded(&self) -> (Mesh, Vec<u32>) {
        shading::split_creases_map(&self.mesh, Some(&self.field), self.exact)
    }
}

pub fn euler_quat(deg: [f32; 3]) -> Quat {
    let r = Vec3::from(deg) * (std::f32::consts::PI / 180.0);
    Quat::from_rotation_z(r.z) * Quat::from_rotation_y(r.y) * Quat::from_rotation_x(r.x)
}

pub fn transform_matrix(t: &ir::Transform) -> Mat4 {
    Mat4::from_scale_rotation_translation(t.scale.into(), euler_quat(t.rotate), t.translate.into())
}

/// Voxel size used when an object sets none: the scene's largest side / resolution,
/// so detail is uniform across all objects.
pub fn scene_voxel_size(scene: &Scene, mats: &Materials) -> Result<f32> {
    if let Some(v) = scene.settings.voxel_size {
        return Ok(v);
    }
    // The whole scene's tight box takes seconds in a big scene, and placing
    // asks for it again and again (each scatter pattern a few times): kept by
    // the scene's text, for this command and on disk for the next.
    thread_local! {
        static FOUND: std::cell::RefCell<std::collections::HashMap<kept_steps::Sig, f32>> = Default::default();
    }
    let text = serde_json::to_vec(scene).unwrap_or_default();
    let sig = kept_steps::sig(&[b"scene voxel", &text]);
    if let Some(v) = FOUND.with(|f| f.borrow().get(&sig).copied()) {
        return Ok(v);
    }
    let at = kept::key(&[b"scene voxel", &text]);
    let v = match at.as_deref().and_then(kept::load_bytes).and_then(|b| <[u8; 4]>::try_from(b.as_slice()).ok()) {
        Some(b) => f32::from_le_bytes(b),
        None => {
            let b = scene_size(scene, mats)?;
            let res = scene.settings.resolution.unwrap_or(DEFAULT_RESOLUTION).max(8) as f32;
            let v = if b.is_empty() { 1.0 } else { b.size().max_element() / res };
            if let Some(at) = &at {
                kept::save_bytes(at, &v.to_le_bytes());
            }
            v
        }
    };
    FOUND.with(|f| f.borrow_mut().insert(sig, v));
    Ok(v)
}

pub fn build_objects(scene: &Scene, mats: &Materials) -> Result<Vec<BuiltObject>> {
    build_some(scene, mats, None, false)
}

/// Builds the objects, or with `focus` only the ones a focused render needs: the
/// focused objects, their children, and the parents above them (a child may follow
/// its parent's skeleton). The voxel size still comes from the whole scene, so the
/// focused object looks just like it does in the full build.
/// `posed`: a pose will be shown, so children attached to a bone need their
/// parent's skeleton (at rest they sit where they are).
fn build_some(scene: &Scene, mats: &Materials, focus: Option<&str>, posed: bool) -> Result<Vec<BuiltObject>> {
    let t = crate::Watch::start();
    let voxel = scene_voxel_size(scene, mats)?;
    if std::env::var_os("CODETO3D_TIMES").is_some() {
        eprintln!("scene voxel size found in {:.2} s", t.secs());
    }
    build_some_at(scene, mats, focus, posed, voxel)
}

/// `build_some` with the scene's voxel size given (`scene` may be a part of
/// the scene, whose own size would give another).
fn build_some_at(scene: &Scene, mats: &Materials, focus: Option<&str>, posed: bool, voxel: f32) -> Result<Vec<BuiltObject>> {
    /// The object cut down to what leads to `focus`, or None when nothing does.
    fn prune(o: &ir::Object, parent: &str, focus: &str, posed: bool) -> Option<ir::Object> {
        let path = object_path(parent, &o.name);
        if focus_matches(focus, &o.name, &path) {
            return Some(o.clone());
        }
        let mut children: Vec<ir::Object> = o.children.iter().filter_map(|c| prune(c, &path, focus, posed)).collect();
        if children.is_empty() {
            return None;
        }
        let mut kept = o.clone();
        // A parent that is only passed through is not drawn, so skip meshing it,
        // unless a kept child rides on its skeleton.
        if !children.iter().any(|c| (posed && c.attach.is_some()) || c.follow_skin) {
            kept.shape = None;
            kept.skeleton = None;
            // At rest a bone moves nothing: an attached child sits where it is.
            children.iter_mut().for_each(|c| c.attach = None);
        }
        kept.children = children;
        Some(kept)
    }
    let objects: Vec<ir::Object> = match focus {
        Some(f) => scene.objects.iter().filter_map(|o| prune(o, "", f, posed)).collect(),
        None => scene.objects.clone(),
    };
    let alike = Alike::default();
    let top = format!("1|{voxel}|false|{:?}", scene.settings.tolerance);
    // The scene's texture cell (its tight box: 10 s for 14 pines) is
    // measured while the objects are made.
    let (built, texel) = par::join(
        || {
            build_alike(
                &objects,
                |o| build_object(scene, mats, o, "", None, 1.0, voxel, false, scene.settings.tolerance, &alike),
                |o| build_children(scene, mats, o, "", 1.0, voxel, false, scene.settings.tolerance, &alike),
                |o| check_attach(o, None, &o.name),
                "",
                Some((&alike, top.clone())),
            )
        },
        || {
            (texture_size(scene, mats) == Some(None)).then(|| {
                let t = crate::Watch::start();
                let cell = scene_texel_cell(scene, mats, voxel);
                if std::env::var_os("CODETO3D_TIMES").is_some() {
                    eprintln!("scene texture cell found in {:.2} s", t.secs());
                }
                cell
            })
        },
    );
    let mut built = built?;
    // Which one a copy is of: the first in the scene's order to use that mesh
    // (the builds run at once, in any order).
    {
        fn mark(objs: &mut [BuiltObject], first: &mut std::collections::HashMap<*const mesh::Field, String>) {
            for o in objs {
                o.copy_of = match first.get(&std::sync::Arc::as_ptr(&o.field)) {
                    Some(p) => Some(p.clone()),
                    None => {
                        first.insert(std::sync::Arc::as_ptr(&o.field), o.path.clone());
                        None
                    }
                };
                mark(&mut o.children, first);
            }
        }
        mark(&mut built, &mut std::collections::HashMap::new());
    }
    if let Some(cell) = texel {
        let cell = cell?;
        fn set(objs: &mut [BuiltObject], parent_scale: f32, cell: f32, mats: &Materials) {
            for o in objs {
                let scale = parent_scale * Vec3::from(o.transform.scale).abs().max_element();
                if scale > 0.0 {
                    // (A material pattern finer than this asks for its own
                    // pixels, on its own parts: see `bake::texel_plan`. 3 cm
                    // wood grain on a 7 m hull made with 7 cm cells keeps 3
                    // pixels across, up to the size cap.)
                    o.texel_cell = o.texel_cell.max(cell / scale);
                }
                set(&mut o.children, scale, cell, mats);
            }
        }
        set(&mut built, 1.0, cell, mats);
    }
    Ok(built)
}

/// The box the scene's size is measured by (the voxel size and picture sizes
/// when the scene sets none): its shapes, with a cloth counted as its flat
/// sheet where it starts, a rope as the straight line between its ends and a
/// strap not at all (it hugs what it wraps). So the size is the same before
/// and after they are made: one object is made (`inspect --object`) without
/// dropping every cloth first.
fn scene_size(scene: &Scene, mats: &Materials) -> Result<bounds::Aabb> {
    // Seconds in a big scene (14 pines: about 10 s of every inspect, even
    // with every object kept): kept by the scene's text, for this command
    // and on disk for the next.
    thread_local! {
        static FOUND: std::cell::RefCell<std::collections::HashMap<kept_steps::Sig, bounds::Aabb>> = Default::default();
    }
    let text = serde_json::to_vec(scene).unwrap_or_default();
    let sig = kept_steps::sig(&[b"scene size", &text]);
    if let Some(b) = FOUND.with(|f| f.borrow().get(&sig).copied()) {
        return Ok(b);
    }
    let at = kept::key(&[b"scene size", &text]);
    let kept_box = at.as_deref().and_then(kept::load_bytes).and_then(|b| {
        let v: Vec<f32> = b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        (v.len() == 6).then(|| bounds::Aabb { min: Vec3::new(v[0], v[1], v[2]), max: Vec3::new(v[3], v[4], v[5]) })
    });
    let b = match kept_box {
        Some(b) => b,
        None => {
            let b = measure_scene(scene, mats)?;
            if let Some(at) = &at {
                kept::save_bytes(at, &[b.min.to_array(), b.max.to_array()].iter().flatten().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>());
            }
            b
        }
    };
    FOUND.with(|f| f.borrow_mut().insert(sig, b));
    Ok(b)
}

/// `scene_size` worked out.
fn measure_scene(scene: &Scene, mats: &Materials) -> Result<bounds::Aabb> {
    fn walk(objs: &mut [ir::Object], extra: &mut bounds::Aabb) {
        for o in objs {
            if let Some(c) = &o.cloth {
                *extra = extra.union(&cloth::flat_box(c));
            }
            if let Some(r) = &o.rope {
                *extra = extra.union(&bounds::Aabb::from_points([glam::Vec3::from(r.from), glam::Vec3::from(r.to)]).expand(r.radius));
            }
            if o.cloth.is_some() || o.rope.is_some() || o.strap.is_some() {
                o.shape = None;
            }
            walk(&mut o.children, extra);
        }
    }
    let mut bare = scene.clone();
    let mut extra = bounds::Aabb::EMPTY;
    walk(&mut bare.objects, &mut extra);
    let b = bounds::tight_bounds(&sdf::compile_world(&bare, mats, None)?, TIGHT_BOUNDS_DEPTH);
    Ok(b.union(&extra))
}

/// The texture cell for automatic picture sizes (world space): the scene's
/// longest side over 2048, so about 4096 pixels span the scene (two per cell).
/// Every object then gets about the same pixels per meter: a small thing with a
/// fine voxel size a small picture, a big one up to the cap (1024).
fn scene_texel_cell(scene: &Scene, mats: &Materials, voxel: f32) -> Result<f32> {
    let res = scene.settings.resolution.unwrap_or(DEFAULT_RESOLUTION).max(8) as f32;
    let side = if scene.settings.voxel_size.is_none() {
        // The scene's voxel size came from its longest side.
        voxel * res
    } else {
        let b = scene_size(scene, mats)?;
        if b.is_empty() { voxel * res } else { b.size().max_element() }
    };
    Ok(side / 2048.0)
}

/// What makes two objects mesh the same: everything but their name, where they
/// sit (scale changes the mesh, so it counts), what only the placing and the
/// checks read (`setInto`, `layered`, `pieces`) and their children (made on
/// their own: a fence panel with a sign on it shares the panel's mesh). None
/// when the mesh can depend on where it sits or on a parent (skeletons,
/// followers, attached parts).
pub(crate) fn alike_key(o: &ir::Object) -> Option<String> {
    fn plain(o: &ir::Object) -> bool {
        o.skeleton.is_none() && o.attach.is_none() && !o.follow_skin && o.children.iter().all(plain)
    }
    // The object itself may follow a bone (`attach`): its mesh is the same
    // whichever bone carries it (a left and a right wing).
    if o.skeleton.is_some() || o.follow_skin || !o.children.iter().all(plain) {
        return None;
    }
    let mut k = o.clone();
    k.name.clear();
    k.attach = None;
    k.aim = None;
    k.transform.translate = [0.0; 3];
    k.transform.rotate = [0.0; 3];
    // A mirrored copy (`scale([-1, 1, 1])`) has the same mesh in its own space:
    // the mirror is in its node, and a reader turns its triangles the right way
    // out (glTF flips the front side when a node's scale mirrors).
    k.transform.scale = k.transform.scale.map(f32::abs);
    // (Fish on three lines, each set into its own line, were meshed once per
    // line.)
    k.set_into.clear();
    k.layered = false;
    k.pieces = None;
    k.pieces_up_to = false;
    k.place.clear();
    k.children.clear();
    serde_json::to_string(&k).ok()
}

/// The children as text, to tell whether two look-alikes have the same ones.
fn children_text(o: &ir::Object) -> String {
    serde_json::to_string(&o.children).unwrap_or_default()
}

/// Least copies a repeat needs to be made from one copy (`repeat_tiling`).
const TILE_MIN_COPIES: usize = 4;

/// For an object whose shape is a repeat (under moves and turns only) of a
/// part that stays a cell or more inside its own cell: the object with only
/// one copy (the repeat taken out), and where each copy goes (in the
/// object's space). The part is made once and placed (108 brass pulls as one
/// repeat: 26 s of work, the same pull as 108 objects sharing a mesh: 0.4 s).
fn repeat_tiling(obj: &ir::Object, shape: &sdf::Sdf, voxel: f32) -> Option<(ir::Object, Vec<Vec3>)> {
    use sdf::Sdf;
    let mut node = shape;
    let mut lin = glam::Mat3::IDENTITY;
    let (spacing, count, child) = loop {
        match node {
            Sdf::Named { child, .. } => node = child,
            Sdf::Transform { rot, s, child, .. } => {
                lin = lin * glam::Mat3::from_quat(*rot) * glam::Mat3::from_diagonal(*s);
                node = child;
            }
            Sdf::Repeat { spacing, count, child } => break (*spacing, *count, child),
            _ => return None,
        }
    };
    let b = bounds::bounds(child);
    if b.is_empty() || !b.min.is_finite() || !b.max.is_finite() {
        return None;
    }
    // The part's cell size here (the transforms above may scale it).
    let local_voxel = voxel / lin.x_axis.length().max(lin.y_axis.length()).max(lin.z_axis.length()).max(1e-9);
    let mut offs = vec![Vec3::ZERO];
    for i in 0..3 {
        let (n, sp) = (count[i], spacing[i]);
        if n > 1.0 && sp > 0.0 {
            // Apart from its neighbors by two cells at least (copies that
            // touch join into one surface: made whole).
            if b.min[i].abs().max(b.max[i].abs()) > sp * 0.5 - local_voxel {
                return None;
            }
            let half = (n - 1.0) * 0.5;
            offs = offs.iter().flat_map(|o| (0..n as usize).map(move |k| { let mut o = *o; o[i] += sp * (k as f32 - half); o })).collect();
        }
    }
    if offs.len() < TILE_MIN_COPIES || offs.len() > 100_000 {
        return None;
    }
    // The object's IR with the repeat taken out (through moves, colors and
    // materials, as the shape was compiled).
    fn unrepeat(n: &mut ir::Node) -> bool {
        use ir::NodeKind as K;
        match &mut n.kind {
            K::Repeat { child, .. } => {
                *n = (**child).clone();
                true
            }
            K::Transform { child, .. } | K::Color { child, .. } | K::Material { child, .. } => unrepeat(child),
            _ => false,
        }
    }
    let mut one = obj.clone();
    one.children.clear();
    if !unrepeat(one.shape.as_mut()?) {
        return None;
    }
    Some((one, offs.into_iter().map(|o| lin * o).collect()))
}

/// `m` once at each offset.
fn tile_mesh(m: &Mesh, offs: &[Vec3]) -> Mesh {
    let mut out = Mesh::default();
    for &o in offs {
        let base = out.positions.len() as u32;
        out.positions.extend(m.positions.iter().map(|p| (Vec3::from(*p) + o).to_array()));
        out.normals.extend_from_slice(&m.normals);
        out.colors.extend_from_slice(&m.colors);
        out.materials.extend_from_slice(&m.materials);
        out.indices.extend(m.indices.iter().map(|i| i + base));
        out.face_materials.extend_from_slice(&m.face_materials);
        out.face_regions.extend_from_slice(&m.face_regions);
    }
    out
}

/// Look-alikes already built anywhere in the scene, by their `alike_key` and
/// what they take from their parent: rows of books under two bookcases, one
/// build each pattern (20 rows of 6 patterns were 12 builds and 12 meshes).
/// Each with its children as text (`children_text`): a look-alike with other
/// children shares the mesh, and makes its own children.
type Alike = std::sync::Mutex<std::collections::HashMap<String, (BuiltObject, String)>>;

/// Builds `objects` (siblings under `parent`), each look-alike only once (scattered
/// copies): the others are the same build under their own name and place, sharing
/// its mesh. A look-alike whose children differ makes its own (`kids`). With
/// `memo` (and `from_parent`, what the build takes from the parent),
/// look-alikes under other parents are shared too.
fn build_alike(
    objects: &[ir::Object],
    build: impl Fn(&ir::Object) -> Result<BuiltObject> + Sync,
    kids: impl Fn(&ir::Object) -> Result<Vec<BuiltObject>> + Sync,
    check: impl Fn(&ir::Object) -> Result<()>,
    parent: &str,
    memo: Option<(&Alike, String)>,
) -> Result<Vec<BuiltObject>> {
    let keys: Vec<Option<String>> = objects.iter().map(alike_key).collect();
    let first: Vec<usize> = (0..objects.len()).map(|i| keys[i].as_ref().and_then(|k| (0..i).find(|&j| keys[j].as_ref() == Some(k))).unwrap_or(i)).collect();
    let own: Vec<usize> = (0..objects.len()).filter(|&i| first[i] == i).collect();
    let texts: Vec<String> = objects.iter().map(children_text).collect();
    fn renamed(b: &BuiltObject, o: &ir::Object, parent: &str) -> BuiltObject {
        fn repath(b: &mut BuiltObject, parent: &str) {
            let old = std::mem::replace(&mut b.path, object_path(parent, &b.name));
            // Its warnings named after it.
            let (from, to) = (format!("{old}: "), format!("{}: ", b.path));
            for w in &mut b.thin {
                if let Some(rest) = w.strip_prefix(&from) {
                    *w = format!("{to}{rest}");
                }
            }
            let p = b.path.clone();
            b.children.iter_mut().for_each(|c| repath(c, &p));
        }
        let mut c = b.clone();
        c.name = o.name.clone();
        c.transform = o.transform.clone();
        c.attach = o.attach.clone();
        c.aim = o.aim.clone();
        c.expected_pieces = o.pieces;
        c.pieces_up_to = o.pieces_up_to;
        repath(&mut c, parent);
        c
    }
    // A look-alike of `b` (made with children `text`): its own children
    // when they differ.
    let alike_of = |b: &BuiltObject, text: &str, i: usize| -> Result<BuiltObject> {
        let mut c = renamed(b, &objects[i], parent);
        if text != texts[i] {
            c.children = kids(&objects[i])?;
        }
        Ok(c)
    };
    let memo_key = |i: usize| -> Option<String> { Some(format!("{}|{}", memo.as_ref()?.1, keys[i].as_ref()?)) };
    // (Each object on a thread of its own: see `par::par_map_apart`.)
    let built: Vec<BuiltObject> = par::par_map_apart(&own, |&i| {
        let key = memo_key(i);
        if let (Some((m, _)), Some(k)) = (&memo, &key) {
            let hit = m.lock().unwrap().get(k).cloned();
            if let Some((b, text)) = hit {
                return alike_of(&b, &text, i);
            }
        }
        let b = build(&objects[i])?;
        if let (Some((m, _)), Some(k)) = (&memo, key) {
            // Made at the same time elsewhere: that one is shared.
            let mut m = m.lock().unwrap();
            if let Some((other, text)) = m.get(&k).cloned() {
                drop(m);
                return alike_of(&other, &text, i);
            }
            m.insert(k, (b.clone(), texts[i].clone()));
        }
        Ok(b)
    })
    .into_iter()
    .collect::<Result<Vec<_>>>()?;
    let mut out: Vec<Option<BuiltObject>> = (0..objects.len()).map(|_| None).collect();
    for (k, b) in own.iter().zip(built) {
        out[*k] = Some(b);
    }
    let copies: Vec<usize> = (0..objects.len()).filter(|&i| first[i] != i).collect();
    for &i in &copies {
        // Its own bone is still checked (it was not built).
        check(&objects[i])?;
    }
    // Copies with children of their own: the first with each set of
    // children makes them, then the rest find them made (three fence panels
    // with one sign each made the sign three times at once).
    let (lead, rest): (Vec<usize>, Vec<usize>) = copies.iter().partition(|&&i| {
        texts[i] == texts[first[i]] || !copies.iter().any(|&j| j < i && texts[j] == texts[i] && first[j] == first[i])
    });
    for part in [lead, rest] {
        let made = par::par_map_apart(&part, |&i| alike_of(out[first[i]].as_ref().unwrap(), &texts[first[i]], i)).into_iter().collect::<Result<Vec<_>>>()?;
        for (i, c) in part.into_iter().zip(made) {
            out[i] = Some(c);
        }
    }
    Ok(out.into_iter().map(Option::unwrap).collect())
}

/// Errors unless the bone `obj` is attached to (if any) is one of its parent's.
fn check_attach(obj: &ir::Object, parent_rig: Option<&rig::Rig>, path: &str) -> Result<()> {
    if let (Some(aim), Some(r)) = (&obj.aim, parent_rig) {
        if obj.attach.is_none() {
            return Err(Error(format!("{path}: aim goes with attach (the bone the object moves with)")));
        }
        if r.bone_index(&aim.bone).is_none() {
            let names: Vec<&str> = r.bones.iter().map(|b| b.name.as_str()).collect();
            return Err(Error(format!("{path}: aim: the parent has no bone {:?} (bones: {names:?})", aim.bone)));
        }
        if Vec3::from(aim.at).distance(Vec3::from(aim.pivot)) < 1e-6 {
            return Err(Error(format!("{path}: aim: pivot and at are the same point, so there is no way to point")));
        }
    }
    if obj.aim.is_some() && obj.attach.is_none() {
        return Err(Error(format!("{path}: aim goes with attach (the bone the object moves with)")));
    }
    if let Some(bone) = &obj.attach {
        match parent_rig {
            None => return Err(Error(format!("{path}: attach {bone:?} needs a parent object with a skeleton"))),
            Some(r) if r.bone_index(bone).is_none() => {
                let names: Vec<&str> = r.bones.iter().map(|b| b.name.as_str()).collect();
                return Err(Error(format!("{path}: attach: the parent has no bone {bone:?} (bones: {names:?})")));
            }
            _ => {}
        }
    }
    Ok(())
}

/// The children of `obj` (under `parent`, which gives it the rest), made for
/// a look-alike that shares `obj`'s mesh but has children of its own. As
/// `build_object_counted` makes them (a look-alike has no skeleton).
#[allow(clippy::too_many_arguments)]
fn build_children(
    scene: &Scene,
    mats: &Materials,
    obj: &ir::Object,
    parent: &str,
    parent_scale: f32,
    parent_voxel: f32,
    parent_own_voxel: bool,
    parent_tolerance: Option<f32>,
    alike: &Alike,
) -> Result<Vec<BuiltObject>> {
    let world_scale = parent_scale * Vec3::from(obj.transform.scale).abs().max_element();
    let world_voxel = obj.voxel_size.unwrap_or(parent_voxel);
    let world_tolerance = obj.tolerance.or(parent_tolerance);
    let own_voxel = parent_own_voxel || obj.voxel_size.is_some() || obj.cloth_surface.is_some();
    let path = object_path(parent, &obj.name);
    let from_parent = format!("{world_scale}|{world_voxel}|{own_voxel}|{world_tolerance:?}");
    build_alike(
        &obj.children,
        |c| build_object(scene, mats, c, &path, None, world_scale, world_voxel, own_voxel, world_tolerance, alike),
        |c| build_children(scene, mats, c, &path, world_scale, world_voxel, own_voxel, world_tolerance, alike),
        |c| check_attach(c, None, &object_path(&path, &c.name)),
        &path,
        Some((alike, from_parent)),
    )
}

#[allow(clippy::too_many_arguments)]
fn build_object(
    scene: &Scene,
    mats: &Materials,
    obj: &ir::Object,
    parent: &str,
    parent_rig: Option<(&rig::Rig, &sdf::Sdf)>,
    parent_scale: f32,
    // Voxel size and tolerance from the nearest parent that set one (or the scene).
    parent_voxel: f32,
    // A parent group set voxelSize itself (not just the scene): no automatic detail.
    parent_own_voxel: bool,
    parent_tolerance: Option<f32>,
    alike: &Alike,
) -> Result<BuiltObject> {
    // CODETO3D_TIMES: the object's own work, apart from the time it waited
    // while other objects were made at once (see `par::Work`).
    let work = par::Work::new();
    let mut b = work.charge(|| build_object_counted(scene, mats, obj, parent, parent_rig, parent_scale, parent_voxel, parent_own_voxel, parent_tolerance, &work, alike))?;
    if let Some(def) = &obj.strands {
        if obj.skeleton.is_some() || obj.follow_skin {
            return Err(Error(format!("{}: strands do not bend with a skeleton yet: put them on an object without one (attach it to a bone instead)", b.path)));
        }
        let own = sdf::object_material(obj, mats, &b.path)?;
        b.strands = Some(work.charge(|| strands::make(def, scene, mats, own, &b.path))?);
    }
    Ok(b)
}

/// CODETO3D_TIMES: the wall time an object's threads spent on other
/// objects' jobs, taken up while waiting for its helpers ("" when little).
fn waited(others: f64) -> String {
    if others < 0.05 {
        String::new()
    } else {
        format!("; its threads also ran other objects' jobs for {others:.2} s while they waited")
    }
}

#[allow(clippy::too_many_arguments)]
fn build_object_counted(
    scene: &Scene,
    mats: &Materials,
    obj: &ir::Object,
    parent: &str,
    parent_rig: Option<(&rig::Rig, &sdf::Sdf)>,
    parent_scale: f32,
    parent_voxel: f32,
    parent_own_voxel: bool,
    parent_tolerance: Option<f32>,
    work: &par::Work,
    alike: &Alike,
) -> Result<BuiltObject> {
    // Voxel size and tolerance are in world units; the object is meshed in its own
    // space, which its (and its parents') scale stretches. Use the largest stretch,
    // so detail is never coarser than asked for along any axis.
    let world_scale = parent_scale * Vec3::from(obj.transform.scale).abs().max_element();
    let path = object_path(parent, &obj.name);
    let started = crate::Watch::start();
    // CODETO3D_TIMES=1: how long each object and each of its steps took.
    let times = std::env::var_os("CODETO3D_TIMES").is_some();
    // Each step's time, and the object's own work in it (summed over threads,
    // without the time spent on other objects' jobs).
    let mut last = started;
    let mut last_work = 0.0;
    let mut last_others = 0.0;
    let mut lap = |step: &str| {
        if times {
            let (w, o) = (work.secs(), work.others_secs());
            // Its own work first (processor time): the wall time also
            // counts the time it waited while other objects were made (a
            // 56-triangle door showed 60.70 s, 12.80 s of it its own).
            eprintln!("  step  work {:>8.2} s  {step}  ({path})  wall {:.2} s{}", w - last_work, last.secs(), waited(o - last_others));
            last = crate::Watch::start();
            last_work = w;
            last_others = o;
        }
    };
    check_attach(obj, parent_rig.map(|r| r.0), &path)?;
    if obj.follow_skin {
        if parent_rig.is_none() {
            return Err(Error(format!("{path}: followSkin needs a parent object with a skeleton")));
        }
        if obj.attach.is_some() {
            return Err(Error(format!("{path}: use either attach (follow one bone rigidly) or followSkin (bend with the skin), not both")));
        }
        if obj.skeleton.is_some() {
            return Err(Error(format!("{path}: an object with its own skeleton cannot also followSkin")));
        }
        if !obj.children.is_empty() {
            return Err(Error(format!(
                "{path}: a followSkin object cannot have children (they would not bend with it);                  add them to the skinned parent instead, with followSkin or attach"
            )));
        }
    }
    let mut ctx = sdf::Ctx::new(&scene.defs, mats);
    let shape = sdf::compile_object_shape(obj, &mut ctx, &path)?;
    let mut compile_warnings = std::mem::take(&mut ctx.warnings);
    lap("shape");
    let world_voxel = obj.voxel_size.unwrap_or(parent_voxel);
    let world_tolerance = obj.tolerance.or(parent_tolerance);
    let voxel = world_voxel / world_scale;
    if !(voxel > 0.0 && voxel.is_finite()) {
        return Err(Error(format!("{path}: voxel size must be > 0")));
    }
    // The default tolerance is a quarter of a cell, and never coarser than
    // `OWN_TOLERANCE` of the object's own cells (its largest side over the
    // scene's resolution, as if it were a scene of its own): a bulb 10 cm
    // tall in a lamp 70 cm tall came out at the lamp's cells a lumpy
    // 14-sided outline (148 triangles; 304 now).
    let own_tolerance = {
        let res = scene.settings.resolution.unwrap_or(DEFAULT_RESOLUTION).max(8) as f32;
        let b = bounds::bounds(&shape);
        let side = if b.is_empty() { f32::INFINITY } else { b.size().max_element() };
        if side > 0.0 && side.is_finite() { side / res * OWN_TOLERANCE } else { f32::INFINITY }
    };
    let default_tolerance = |cell: f32| (cell * DEFAULT_TOLERANCE).min(own_tolerance);
    // Bumps only a few cells across: every one stays in the mesh (the simplifier
    // cannot take them out), so triangles and time blow up.
    let mut bumps = Vec::new();
    let mut rounds = Vec::new();
    fine_bumps(&shape, voxel, &mut bumps, &mut rounds);
    // (Not for rounded extrudes made exactly: no grid, no strips.)
    let made_round = obj.skeleton.is_none() && !obj.follow_skin && obj.cloth_surface.is_none() && !rounds.is_empty()
        && rounded::makes(&shape, world_tolerance.map_or(default_tolerance(voxel), |t| t / world_scale));
    if let Some(&r) = rounds.first().filter(|_| !made_round) {
        let w = format!(
            "{path}: {} rounded edge{} of about {} (first: {}), under one cell of {}: a bevel that thin is lit like a sharp edge but cannot be simplified away, so it costs a strip of small triangles all along it ({}, about {} extra triangles here; sharp edges cost none). Round by at least {}, or leave the edges sharp",
            rounds.len(),
            if rounds.len() == 1 { "" } else { "s" },
            inspect::sig(rounds.iter().copied().fold(f32::INFINITY, f32::min)),
            inspect::sig(r),
            inspect::sig(voxel),
            {
                let l = thin_round_length(&shape, voxel);
                format!("{} of such edges in all", inspect::sig(l))
            },
            {
                let n = thin_round_length(&shape, voxel) / voxel * THIN_ROUND_TRIANGLES_PER_CELL;
                // Two figures are enough for a guess.
                let m = 10f32.powi(n.max(1.0).log10().floor() as i32 - 1).max(10.0);
                format!("{}", ((n / m).round() * m) as u64)
            },
            inspect::sig(voxel * 1.2)
        );
        compile_warnings.push(w);
    }
    if let Some(&(amp, across)) = bumps.iter().min_by(|a, b| a.1.total_cmp(&b.1)) {
        // The fix asked for must not bring on the other bump warning (bumps
        // flattened by simplifying): bumps not much deeper than the tolerance
        // need a smaller one too.
        let tolerance = world_tolerance.map_or(default_tolerance(voxel), |t| t / world_scale);
        let keep = if amp.abs() < tolerance * BUMPS_KEPT_OVER_TOLERANCE {
            format!(" together with .tolerance({}) so simplifying keeps bumps that shallow", down2(amp.abs() * world_scale / BUMPS_KEPT_OVER_TOLERANCE))
        } else {
            String::new()
        };
        let w = format!(
            "{path}: displace bumps {} deep come every {}, only {:.1} cells of {} across: the mesh keeps each one, so it gets very heavy and slow to make. Use a frequency of at most {} (bumps at least 4 cells across){keep}, a smaller amplitude, or show fine bumps as a material pattern (it bakes into the pictures)",
            inspect::sig(amp.abs()),
            inspect::sig(across),
            across / voxel,
            inspect::sig(voxel),
            down2(1.0 / (voxel * 4.0)),
        );
        // Said at once too: the slow part comes next.
        eprintln!("warning: {w}");
        compile_warnings.push(w);
    }
    let own_voxel = parent_own_voxel || obj.voxel_size.is_some() || obj.cloth_surface.is_some();
    compile_warnings.extend(voxel_notes(&shape, world_scale, world_voxel, own_voxel, obj.voxel_size.is_some()));
    // Drawings pushed out are made straight from their outline (see `slabs`):
    // the whole object when it is one drawing (or thin ones only), else its
    // thin drawings, the rest on the grid.
    let slab_plain = obj.skeleton.is_none() && !obj.follow_skin && obj.cloth_surface.is_none();
    let slab_choice = if slab_plain { slabs::choose(&shape, voxel) } else { slabs::Choice::None };
    // A thin drawing left to the grid comes out ragged: said before the slow part.
    {
        let mut thin = Vec::new();
        match &slab_choice {
            slabs::Choice::All(_) => {}
            slabs::Choice::Some { rest, .. } => slabs::thin_drawings(rest, 1.0, voxel * 1.5, &mut thin),
            slabs::Choice::None => slabs::thin_drawings(&shape, 1.0, voxel * 1.5, &mut thin),
        }
        if let Some(t) = thin.iter().copied().reduce(f32::min) {
            // Each thickness as set: the thinnest and the thickest.
            let most = thin.iter().copied().fold(t, f32::max);
            let thick = if inspect::sig(most * world_scale) > inspect::sig(t * world_scale) {
                format!("{} to {}", inspect::sig(t * world_scale), inspect::sig(most * world_scale))
            } else {
                inspect::sig(t * world_scale).to_string()
            };
            let w = format!(
                "{path}: {} drawing{} only {thick} thick (shape(depth)), under 1.5 cells of {}: on the grid {} ragged, with holes, crumbs and lost tips, and slow to simplify. Make {} at least {} thick, give the object smaller cells (voxelSize), or keep the drawing plain (only moved, turned, scaled or bent: then it is made straight from its outline)",
                thin.len(),
                if thin.len() == 1 { "" } else { "s" },
                inspect::sig(voxel * world_scale),
                if thin.len() == 1 { "it comes out" } else { "they come out" },
                if thin.len() == 1 { "it" } else { "them" },
                inspect::sig(voxel * 1.5 * world_scale)
            );
            eprintln!("warning: {w}");
            compile_warnings.push(w);
        }
    }
    // (With a triangle budget too: an exact mesh within it is the best one;
    // a row of 25 boxes with maxTriangles(14000) was meshed and simplified
    // down to the budget instead of made from its corners.)
    let plain = obj.skeleton.is_none() && !obj.follow_skin && obj.cloth_surface.is_none();
    let within_budget = |m: &Mesh| obj.max_triangles.is_none_or(|n| m.triangle_count() <= n as usize);
    let textured = object_textured(scene, mats, obj, &shape, voxel);
    // The surface kept from an earlier build of the same object (see `kept`).
    // An object's own skeleton is in its key (its bones shape the simplifying;
    // the weights are worked out again from the kept mesh). Not for one that
    // bends with its parent's skin (that depends on the parent) or cloths (kept
    // on their own).
    // What the surface depends on: the object without its place and children,
    // and what it draws from the scene.
    let key_parts = |mesh_only: bool| -> Option<[Vec<u8>; 3]> {
            let inline = mats.inline_id(&path).map(|i| mats.list[i as usize].name.as_str());
            let (own, shared) = object_key(scene, obj, textured, inline, mesh_only)?;
            let numbers: Vec<u8> = [voxel, world_tolerance.unwrap_or(-1.0), world_scale, own_voxel as u8 as f32].iter().flat_map(|x| x.to_le_bytes()).collect();
            Some([own, shared, numbers])
    };
    // Two keys: the full one stands for the object's surface with its colors
    // (its baked pictures, and its neighbors' dirt), the mesh's own holds only
    // what the mesh reads (a textured object's colors and patterns go into the
    // pictures: changing them makes only the pictures again).
    let keys = (!obj.follow_skin && obj.cloth_surface.is_none())
        .then(|| {
            let full = key_parts(false)?;
            let mesh = if textured { key_parts(true)? } else { full.clone() };
            // CODETO3D_KEY_DEBUG: each part of the key, to find why an object
            // was made again (compare two runs).
            if std::env::var_os("CODETO3D_KEY_DEBUG").is_some() {
                use std::hash::{Hash, Hasher};
                let h = |x: &[u8]| {
                    let mut s = std::collections::hash_map::DefaultHasher::new();
                    x.hash(&mut s);
                    s.finish()
                };
                let [a, b, c] = &full;
                let [ma, mb, _] = &mesh;
                eprintln!("key {path}: own {:016x} shared {:016x} numbers {:016x} (mesh: own {:016x} shared {:016x})", h(a), h(b), h(c), h(ma), h(mb));
            }
            let [a, b, c] = &full;
            let [ma, mb, mc] = &mesh;
            // (The look key: the shared part without the materials' and
            // lights' settings, which the pictures' key takes as they show.)
            let inline = mats.inline_id(&path).map(|i| mats.list[i as usize].name.clone());
            let look = kept::key(&[b"look", a, c, &serde_json::to_vec(&(scene.version, textured, inline)).ok()?]).map(|p| p.to_string_lossy().to_string());
            Some((kept::key(&[a, b, c])?, kept::key(&[b"mesh", ma, mb, mc])?, look))
        })
        .flatten();
    let (kept_at, mesh_at, look_key) = match keys {
        Some((full, mesh, look)) => (Some(full), Some(mesh), look),
        None => (None, None, None),
    };
    lap("shape and key");
    let (made, made_field, skin) = 'made: {
    let table: Vec<String> = mats.list.iter().map(|m| m.name.clone()).collect();
    let kept_mesh = mesh_at.as_deref().and_then(kept::load).and_then(|k| k.renumber(&table));
    // A skinned mesh kept from other weights: only if it still bends smoothly
    // with these.
    let kept_mesh = match (kept_mesh, &obj.skeleton) {
        (Some(k), Some(sk)) => skin_fits(sk, &shape, &k, &path).then_some(k),
        (k, _) => k,
    };
    if let Some(k) = kept_mesh {
        lap("kept from before");
        break 'made (k, None, None);
    }
    // A cloth is made straight from its worked-out surface (its field only for
    // colors and checks).
    // A plain shape made exactly from its flat sides (see below) needs no grid
    // first: tried on the whole shape alone, the grid's cells made only when
    // that fails (a rail 23 m long: its grid took 1.3 s of work and, with the
    // rest of a locomotive building, 20 s to come round).
    // Thin tubes and rings alone are swept round their paths (see `tubes`):
    // made, not simplified, but not flat-sided (shaded by the field).
    let mut swept = false;
    let mut swept_joined: Vec<[u32; 2]> = Vec::new();
    let early = (plain && !bounds::bounds(&shape).is_empty())
        .then(|| {
            let bare = mesh::bare_field(&shape, voxel);
            let tol = world_tolerance.map_or(default_tolerance(voxel), |t| t / world_scale);
            let slabbed = || match &slab_choice {
                slabs::Choice::All(parts) => {
                    let mut all = Mesh::default();
                    for m in slabs::mesh_all(parts, voxel, tol)? {
                        all.append(m);
                    }
                    Some(all)
                }
                _ => None,
            };
            exact_prism_alone(&shape, &bare)
                .or_else(|| {
                    // (Curved: shaded by the field, like a swept tube, not
                    // by its triangles' own directions.)
                    let m = rounded::exact(&shape, &bare, tol)?;
                    swept = true;
                    Some(m)
                })
                .or_else(slabbed).or_else(|| polycsg::exact(&shape, &Mesh::default(), &bare, !textured)).or_else(|| {
                let tol = world_tolerance.map_or(default_tolerance(voxel), |t| t / world_scale);
                let (m, j) = tubes::mesh(&shape, &bare, tol)?;
                swept = true;
                swept_joined = j;
                Some(m)
            })
        })
        .flatten()
        .filter(within_budget);
    if early.is_none() {
        swept = false;
        swept_joined.clear();
    }
    // A repeat of a part that is not flat-sided: one copy made, and placed.
    if early.is_none() && plain && obj.max_triangles.is_none() && obj.cloth_surface.is_none() {
        if let Some((one, offs)) = repeat_tiling(obj, &shape, voxel) {
            let part = build_object_counted(scene, mats, &one, parent, parent_rig, parent_scale, parent_voxel, parent_own_voxel, parent_tolerance, work, alike)?;
            let n = part.mesh.positions.len() as u32;
            let joined = (0..offs.len() as u32).flat_map(|k| part.joined.iter().map(move |&[a, b]| [a + k * n, b + k * n])).collect();
            let crumbs = offs.iter().flat_map(|&o| part.crumbs.iter().map(move |&c| c + o)).collect();
            let cell = part.voxel_size;
            let made = kept::Kept {
                mesh: tile_mesh(&part.mesh, &offs),
                crumbs,
                grid: mesh::bare_field(&shape, cell).grid(),
                cell,
                packed: false,
                auto_detail: part.auto_detail,
                coarse: None,
                too_thin: part.too_thin,
                surface_materials: part.surface_materials.clone(),
                joined,
                finest_cell: part.fine_voxel.unwrap_or(cell),
                made_exact: part.exact,
                names: table,
                skin_coarse: Vec::new(),
            };
            lap("one copy made and placed");
            break 'made (made, None, None);
        }
    }
    // Thin drawings made on their own (see `slabs`), the rest on the grid.
    let mut slab_part: Option<(Vec<Mesh>, sdf::Sdf, Vec<sdf::Sdf>)> = None;
    if early.is_none() && plain {
        if let slabs::Choice::Some { slabs: parts, rest } = &slab_choice {
            let tol = world_tolerance.map_or(default_tolerance(voxel), |t| t / world_scale);
            // Within a triangle budget they take at most three quarters: made
            // with a looser tolerance until they fit.
            for loose in [1.0, 2.0, 4.0, 8.0] {
                let Some(ms) = slabs::mesh_all(parts, voxel, tol * loose) else { break };
                let n: usize = ms.iter().map(|m| m.triangle_count()).sum();
                if obj.max_triangles.is_none_or(|b| n * 4 <= b as usize * 3) {
                    slab_part = Some((ms, rest.clone(), parts.clone()));
                    break;
                }
            }
        }
    }
    let slab_tris: usize = slab_part.as_ref().map_or(0, |(ms, _, _)| ms.iter().map(|m| m.triangle_count()).sum());
    let max_triangles = obj.max_triangles.map(|n| (n as usize).saturating_sub(slab_tris).max(1));
    let shape_all = &shape;
    let shape: &sdf::Sdf = slab_part.as_ref().map_or(&shape, |(_, rest, _)| rest);
    let within_budget = |m: &Mesh| max_triangles.is_none_or(|n| m.triangle_count() <= n);
    let (mut mesh, mut field) = match &obj.cloth_surface {
        Some(c) => {
            let field = mesh::field_over(&shape, &bounds::bounds(&shape), voxel);
            (cloth::sheet_mesh(&c.points, &c.triangles, c.half, &field), field)
        }
        None if early.is_some() => (Mesh::default(), mesh::field_over(&shape, &bounds::bounds(&shape), voxel)),
        // A huge mesh (over `MERGE_MIN_TRIANGLES`) gets cells twice as big
        // where it is flat: they pass simplifying anyway, for a fraction of
        // the time.
        None => mesh::mesh_sdf_merged(&shape, voxel, 1, mesh::MERGE_MIN_TRIANGLES),
    };
    // Automatic detail: walls thinner than about 1.5 cells come out ragged, with
    // holes, or not at all. When neither the object nor a group around it set
    // voxelSize, mesh it again with cells of 2/5 of its thinnest wall, as long as
    // its surface stays under about 4 million cells (a small cup can go much finer
    // than a big room), and say so in inspect.
    // Automatic detail (see `auto_detail`), unless the object or a group around
    // it set voxelSize. A plain union whose thin parts (a ring lying on a desk)
    // would make all of it finer has them made on their own instead: two
    // shells, each with its own cells (a 2 m desk with a 3 mm ring: 12.6 s).
    let mut fine_part: Option<(Mesh, mesh::Field)> = None;
    // A plain extruded outline is made exactly from its corners (see
    // `exact_prism`), flat-sided pieces joined and cut from their faces (see
    // `polycsg`): no finer cells needed for their thin tips (a thin arrow
    // turned at an angle: 10 s to 0.3 s; an arrowhead 13 s), nor thin parts
    // made on their own (a post on a 1 mm plate came out as two shells
    // laid over each other).
    lap("grid");
    let mut exact = early.or_else(|| plain.then(|| exact_prism(&shape, &mesh, true).or_else(|| polycsg::exact(&shape, &mesh, &field, !textured))).flatten().filter(within_budget));
    let split = if exact.is_some() || own_voxel || obj.max_triangles.is_some() || obj.skeleton.is_some() || obj.follow_skin {
        None
    } else {
        thin_split(shape, field.cell_size())
    };
    lap("first exact try");
    let (auto_detail, too_thin, coarse) = match split {
        Some((rest, thin)) => {
            let (mut m, mut f) = mesh::mesh_sdf_merged(&rest, voxel, 1, mesh::MERGE_MIN_TRIANGLES);
            let (a1, t1, c1) = auto_detail(&rest, &mut m, &mut f);
            mesh = m;
            field = f;
            let (mut m, mut f) = mesh::mesh_sdf_merged(&thin, voxel, 1, mesh::MERGE_MIN_TRIANGLES);
            let (a2, t2, c2) = auto_detail(&thin, &mut m, &mut f);
            fine_part = Some((m, f));
            (a1.or(a2), t1.or(t2), c1.or(c2))
        }
        None if !own_voxel && exact.is_none() => auto_detail(shape, &mut mesh, &mut field),
        None => (None, None, None),
    };
    let cell = field.cell_size();
    lap("automatic detail");
    let crumbs = mesh.drop_crumbs(cell * 2.0);
    mesh.drop_bubbles(cell * 4.0, &|m| mats.list.get(m as usize).is_some_and(|i| i.opacity < 1.0));
    // With textures the pictures carry colors, metal and roughness, so the mesh
    // needs no edges along color borders: materials that differ only in those
    // become one, and the simplifier is free to cross painted lines.
    let mut surface_materials = match &exact {
        // (No grid made.)
        Some(m) if mesh.positions.is_empty() => m.materials.clone(),
        _ => mesh.materials.clone(),
    };
    surface_materials.sort_unstable();
    surface_materials.dedup();
    if textured {
        merge_painted_materials(&mut mesh, mats);
    } else if exact.is_none() {
        borders::refine_material_borders(&mut mesh, &field);
    }
    let tolerance = match world_tolerance {
        Some(t) => t / world_scale,
        None => default_tolerance(cell),
    };
    if !(tolerance >= 0.0) {
        return Err(Error(format!("{path}: tolerance must be >= 0")));
    }
    // Skinned meshes keep enough vertices across joints to bend smoothly.
    let skin = match (&obj.skeleton, parent_rig) {
        (Some(sk), _) => Some(rig::skin_keys(sk, &shape, &mesh, cell, &path)?),
        (None, Some((r, ps))) if obj.follow_skin => Some(rig::follow_keys(r, ps, &mesh, transform_matrix(&obj.transform))),
        _ => None,
    };
    // Sides of sharp color borders stay apart like materials while simplifying.
    let packed = !textured && borders::pack_regions(&mut mesh);
    let true_colors = std::mem::take(&mut mesh.colors);
    mesh.colors = if textured { vec![[1.0; 3]; true_colors.len()] } else { true_colors };
    lap("before simplify");
    // Made exactly already: the grid's mesh is not used again (a rail 23 m
    // long, 224 thousand triangles simplified to throw away: 8 s of work).
    let mesh = if exact.is_some() || (obj.cloth_surface.is_some() && obj.max_triangles.is_none()) {
        mesh
    } else {
        simplify::simplify(
            &mesh,
            simplify::Target { tolerance, max_triangles, within: false, flat: !textured },
            &field,
            skin.as_deref(),
        )
    };
    // A crumb where the finished mesh reaches anyway (a thin wedge's tip, whose
    // ragged end went onto its edge) lost nothing: no warning for it.
    let mut crumbs = uncovered(crumbs, &mesh, cell * 1.5);
    // A plain extruded outline (an arrowhead, a star, a bracket) made exactly:
    // its corners are known, and where the grid missed a thin tip it came out
    // toothed or in fans.
    if exact.is_none() && plain {
        lap("simplify");
        exact = exact_prism(&shape, &mesh, false).or_else(|| polycsg::exact(&shape, &mesh, &field, !textured));
    }
    // The exact mesh is all of it: no thin parts of its own to add.
    if exact.is_some() {
        fine_part = None;
    }
    let made_exact = exact.is_some() && !swept;
    let mesh = match exact {
        Some(mut m) => {
            simplify::refresh_normals(&mut m, &mesh, &field);
            crumbs.clear();
            // Its color regions kept as the grid's were (they are unpacked
            // from the materials at the end).
            if packed {
                borders::pack_regions(&mut m);
            }
            m
        }
        None => mesh,
    };
    // The thin parts made on their own: cleaned the same way, and added as a
    // shell of their own. The whole shape's field serves both after (it
    // gives the exact shape anywhere; its cells only split the work).
    let mut joined: Vec<[u32; 2]> = swept_joined;
    // The smallest cells used (the thin parts', when made on their own).
    let mut finest_cell = cell;
    let (mesh, crumbs, field, packed) = match fine_part {
        Some((mut m, f)) => {
            let mut mesh = mesh;
            if packed {
                borders::unpack_regions(&mut mesh);
            }
            let fcell = f.cell_size();
            finest_cell = finest_cell.min(fcell);
            // A thin piece wholly inside the rest is not seen: left out.
            {
                let pts: Vec<Vec3> = m.positions.iter().map(|&p| Vec3::from(p)).collect();
                let mut d = vec![0.0f32; pts.len()];
                field.probe().eval_many(&pts, &mut d);
                let mut root: Vec<u32> = (0..pts.len() as u32).collect();
                fn find(r: &mut [u32], mut x: u32) -> u32 {
                    while r[x as usize] != x {
                        r[x as usize] = r[r[x as usize] as usize];
                        x = r[x as usize];
                    }
                    x
                }
                for t in m.indices.chunks_exact(3) {
                    let a = find(&mut root, t[0]);
                    for &o in &t[1..] {
                        let b = find(&mut root, o);
                        if a != b {
                            root[b as usize] = a;
                        }
                    }
                }
                let mut seen = std::collections::HashMap::new();
                for v in 0..pts.len() {
                    let r = find(&mut root, v as u32);
                    let e = seen.entry(r).or_insert(true);
                    *e &= d[v] < -fcell;
                }
                if seen.values().any(|&inside| inside) {
                    let fm = m.triangle_materials();
                    let keep: Vec<bool> = m.indices.chunks_exact(3).map(|t| !seen[&find(&mut root, t[0])]).collect();
                    m.indices = m.indices.chunks_exact(3).zip(&keep).filter(|(_, k)| **k).flat_map(|(t, _)| t.to_vec()).collect();
                    m.face_materials = fm.into_iter().zip(&keep).filter(|(_, k)| **k).map(|(x, _)| x).collect();
                    if m.face_regions.len() == keep.len() {
                        m.face_regions = m.face_regions.iter().zip(&keep).filter(|(_, k)| **k).map(|(x, _)| *x).collect();
                    }
                }
            }
            let fine_crumbs = m.drop_crumbs(fcell * 2.0);
            m.drop_bubbles(fcell * 4.0, &|m| mats.list.get(m as usize).is_some_and(|i| i.opacity < 1.0));
            surface_materials.extend(m.materials.iter().copied());
            surface_materials.sort_unstable();
            surface_materials.dedup();
            if textured {
                merge_painted_materials(&mut m, mats);
            } else {
                borders::refine_material_borders(&mut m, &f);
            }
            let ftol = match world_tolerance {
                Some(t) => t / world_scale,
                None => default_tolerance(fcell),
            };
            let fpacked = !textured && borders::pack_regions(&mut m);
            if textured {
                m.colors = vec![[1.0; 3]; m.colors.len()];
            }
            let mut m = simplify::simplify(&m, simplify::Target { tolerance: ftol, max_triangles: None, within: false, flat: !textured }, &f, None);
            let fine_crumbs = uncovered(fine_crumbs, &m, fcell * 1.5);
            if fpacked {
                borders::unpack_regions(&mut m);
            }
            // Each thin piece that touches or sinks into the rest is one piece
            // with it: joined to the rest's nearest vertex.
            {
                let pts: Vec<Vec3> = m.positions.iter().map(|&p| Vec3::from(p)).collect();
                let mut d = vec![0.0f32; pts.len()];
                field.probe().eval_many(&pts, &mut d);
                let mut root: Vec<u32> = (0..pts.len() as u32).collect();
                fn find(r: &mut [u32], mut x: u32) -> u32 {
                    while r[x as usize] != x {
                        r[x as usize] = r[r[x as usize] as usize];
                        x = r[x as usize];
                    }
                    x
                }
                for t in m.indices.chunks_exact(3) {
                    let a = find(&mut root, t[0]);
                    for &o in &t[1..] {
                        let b = find(&mut root, o);
                        if a != b {
                            root[b as usize] = a;
                        }
                    }
                }
                // At every place it touches (wires join a fence's posts): one
                // vertex per piece and spot (cells of the rest's size).
                let base = mesh.positions.len() as u32;
                let mut done = std::collections::HashSet::new();
                for v in 0..pts.len() {
                    if d[v] > fcell * 0.5 || !done.insert((find(&mut root, v as u32), (pts[v] / (cell * 2.0)).floor().as_ivec3().to_array())) {
                        continue;
                    }
                    let near = mesh.positions.iter().enumerate().min_by(|a, b| Vec3::from(*a.1).distance_squared(pts[v]).total_cmp(&Vec3::from(*b.1).distance_squared(pts[v])));
                    if let Some((r, _)) = near {
                        joined.push([base + v as u32, r as u32]);
                    }
                }
            }
            mesh.append(m);
            let mut crumbs = crumbs;
            crumbs.extend(fine_crumbs);
            (mesh, crumbs, mesh::field_over(shape, &bounds::bounds(shape), cell), false)
        }
        None => (mesh, crumbs, field, packed),
    };
    // The thin drawings made on their own: added as shells of their own,
    // each joined to what it touches (one piece with it).
    let (mesh, field, packed) = match slab_part {
        Some((ms, rest, parts)) => {
            let mut mesh = mesh;
            if packed {
                borders::unpack_regions(&mut mesh);
            }
            surface_materials.extend(ms.iter().flat_map(|m| m.materials.iter().copied()));
            surface_materials.sort_unstable();
            surface_materials.dedup();
            joined.extend(slabs::joins(&mesh, &rest, &ms, &parts, field.cell_size()));
            for m in ms {
                mesh.append(m);
            }
            (mesh, mesh::field_over(shape_all, &bounds::bounds(shape_all), cell), false)
        }
        None => (mesh, field, packed),
    };
    // Flat sides re-cut into well-shaped triangles (same points, same count).
    // Not with textures: there a triangle's material is what covers most of
    // it, and a reshaped triangle could be mostly another one's.
    let mut mesh = mesh;
    if !textured {
        flip::improve(&mut mesh);
    }
    let skin_coarse = match (&obj.skeleton, &mesh_at) {
        (Some(sk), Some(_)) => skin_coarse(sk, shape_all, &mesh, cell, &path).unwrap_or_default(),
        _ => Vec::new(),
    };
    let made = kept::Kept { mesh, crumbs, grid: field.grid(), cell, packed, auto_detail, too_thin, coarse, surface_materials, joined, finest_cell, made_exact, names: table, skin_coarse };
    if let Some(at) = &mesh_at {
        kept::save(at, &made);
    }
    (made, Some(field), skin)
    };
    let kept::Kept { mesh, crumbs, grid, cell, packed, auto_detail, too_thin, coarse, surface_materials, joined, finest_cell, made_exact, .. } = made;
    if let Some(c) = coarse {
        let [x0, y0, z0, x1, y1, z1] = c.at.map(|v| inspect::sig(v * world_scale));
        compile_warnings.push(format!(
            "{path}: a thin spot (walls or gaps about {} across, on {} of its surface, between {x0}, {y0}, {z0} and {x1}, {y1}, {z1} in its own space) would need cells of {} all over this big object (minutes of work), so it was made with cells of {} and the spot may come out ragged or closed. If it matters: thicken or widen it to at least {}, make that part its own object, or give the object a voxelSize",
            inspect::sig(c.wall * world_scale),
            if c.share < 0.001 { "under 0.1%".to_string() } else { format!("{:.1}%", c.share * 100.0) },
            inspect::sig(c.want * world_scale),
            inspect::sig(cell * world_scale),
            inspect::sig(cell * 1.5 * world_scale),
        ));
    }
    let field = made_field.unwrap_or_else(|| {
        let f = mesh::field_again(&shape, grid);
        lap("field made again for a kept mesh");
        f
    });
    let tolerance = match world_tolerance {
        Some(t) => t / world_scale,
        None => default_tolerance(cell),
    };
    // Bumps the simplifier was allowed to take out, and did (looked at on
    // a kept mesh too: the warning is not kept with it).
    // (Not when they were found too fine for the cells: said already.)
    if !made_exact && obj.cloth_surface.is_none() && bumps.is_empty() {
        if let Some((amp, share)) = bumps_flattened(&shape, &mesh, tolerance) {
            compile_warnings.push(format!(
                "{path}: displace bumps {} deep were mostly flattened by simplifying: they are not much deeper than the tolerance ({}), so the mesh may cut across them (it is off the bumpy surface by {:.0}% of the bumps' height, on average). To keep them, give the object a smaller tolerance, about a fifth of the depth: .tolerance({}); or make the bumps deeper",
                inspect::sig(amp * world_scale),
                inspect::sig(tolerance * world_scale),
                share * 100.0,
                down2(amp * world_scale * 0.2)
            ));
        }
    }
    let finish = |mut mesh: Mesh| -> Mesh {
    if packed {
        borders::unpack_regions(&mut mesh);
    }
    if textured {
        // Vertex colors for the mesh preview (the export uses the pictures), and
        // each triangle's own material back (the one covering most of it, if it
        // is of the same kind), so names stay right in inspect and in the file.
        // Each vertex gets the material it sits on too: one on a small mark (a
        // letter on a key) or past a border its triangles cross then lends its
        // triangles no color of that other material (the preview's corner
        // copies take their color from their own material's side).
        let mut probe = field.probe();
        let merged = mesh.triangle_materials();
        let kind = |m: u32| painted_kind(&mats.list[m as usize]);
        let samples: Vec<sdf::Sample> = mesh.positions.iter().map(|&p| probe.sample(p.into())).collect();
        mesh.colors = samples.iter().map(|s| s.c.to_array()).collect();
        for (m, s) in mesh.materials.iter_mut().zip(&samples) {
            if kind(s.m) == kind(*m) {
                *m = s.m;
            }
        }
        mesh.face_materials = mesh
            .indices
            .chunks_exact(3)
            .zip(merged)
            .map(|(t, m)| {
                let corners = [0, 1, 2].map(|k| Vec3::from(mesh.positions[t[k] as usize]));
                most_of_triangle(&mut probe, corners, |own| kind(own) == kind(m)).unwrap_or(m)
            })
            .collect();
    }
    mesh
    };
    // Lower-detail versions for far away (not for skinned meshes: their weights
    // follow the full mesh).
    let lods_asked = obj.lods.as_ref().or(scene.settings.lods.as_ref()).map_or(0, |l| l.len());
    let (lods, lod_levels) = match obj.lods.as_ref().or(scene.settings.lods.as_ref()) {
        Some(shares) if skin.is_none() && obj.skeleton.is_none() => {
            let (meshes, levels) = lod_meshes(&mesh, shares, tolerance, &field);
            (meshes.into_iter().map(&finish).collect(), levels)
        }
        _ => (Vec::new(), Vec::new()),
    };
    // Collision: fitted to the full mesh (the "mesh" kind uses a simpler copy).
    let mut collision_skipped = None;
    let collider = match obj.collision.as_deref().or(scene.settings.collision.as_deref()) {
        Some(name) => {
            let kind = check_collision(name, &path)?;
            match kind {
                // A skeleton bends the mesh, so one still shape would be wrong.
                Some(kind) if skin.is_none() && obj.skeleton.is_none() => {
                    let simple = (kind == collide::Kind::Mesh && mesh.triangle_count() > COLLISION_TRIANGLES).then(|| {
                        simplify::simplify(&mesh, simplify::Target { tolerance, max_triangles: Some(COLLISION_TRIANGLES), within: false, flat: true }, &field, None)
                    });
                    let c = collide::fit(kind, &mesh.positions, &mesh.indices, simple.as_ref().map(|m| (m.positions.as_slice(), m.indices.as_slice())));
                    if c.is_none() && obj.collision.is_some() {
                        collision_skipped = Some("the object has no shape of its own (a group): give collision to its children");
                    }
                    c
                }
                Some(_) if obj.collision.is_some() => {
                    collision_skipped = Some("the object bends with a skeleton, so one still shape would be wrong");
                    None
                }
                _ => None,
            }
        }
        None => None,
    };
    lap("second exact try and the rest");
    let mesh = finish(mesh);
    lap("finish");
    // Not kept (it bends with its parent's skin, or is a cloth): it still stands
    // for its shape in other keys (baked pictures, its own and its neighbors'),
    // by what it is made from and the mesh that came out.
    let kept_at = kept_at.or_else(|| {
        let [a, b, c] = key_parts(false)?;
        let tris: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let pts: Vec<u8> = mesh.positions.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
        kept::key(&[b"made, not kept", &a, &b, &c, &pts, &tris])
    });
    // The skeleton's weights are not in the key (see `object_key`), but the
    // mesh made for them may differ: what stands for the surface (baked
    // pictures) names the mesh too.
    let kept_at = match (&obj.skeleton, kept_at) {
        (Some(_), Some(k)) => {
            let tris: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
            let pts: Vec<u8> = mesh.positions.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
            kept::key(&[b"skinned", k.to_string_lossy().as_bytes(), &pts, &tris])
        }
        (_, k) => k,
    };
    let rig = match &obj.skeleton {
        Some(sk) => Some(rig::build(sk, &shape, &mesh, cell, &path)?),
        None => None,
    };
    let follow = match parent_rig {
        Some((r, parent_shape)) if obj.follow_skin => Some(rig::follow(r, parent_shape, &mesh, transform_matrix(&obj.transform))),
        _ => None,
    };
    if rig.is_some() || follow.is_some() {
        lap("skin weights");
    }
    let this_rig = rig.as_ref().map(|r| (r, &shape));
    // How long the object took (not its children), to find what makes a scene slow.
    if times {
        eprintln!(
            "time  work {:>8.2} s  {:>8} triangles  {path}  (its own work: processor time summed over threads; wall {:.2} s, the rest of it waiting{})",
            work.secs(),
            mesh.triangle_count(),
            started.secs(),
            waited(work.others_secs())
        );
    }
    // (Under a skeleton the children follow its bones: shared only among
    // themselves.)
    let from_parent = this_rig.is_none().then(|| format!("{world_scale}|{world_voxel}|{own_voxel}|{world_tolerance:?}"));
    let children = build_alike(
        &obj.children,
        |c| build_object(scene, mats, c, &path, this_rig, world_scale, world_voxel, own_voxel, world_tolerance, alike),
        |c| build_children(scene, mats, c, &path, world_scale, world_voxel, own_voxel, world_tolerance, alike),
        |c| check_attach(c, rig.as_ref(), &object_path(&path, &c.name)),
        &path,
        from_parent.map(|f| (alike, f)),
    )?;
    // Each sticker's drawing: its smaller side (see `find_stickers`).
    let (stickers, painted) = obj.shape.as_ref().map_or_else(Default::default, |sh| {
        let v = serde_json::to_value(sh).unwrap_or_default();
        let (mut found, mut painted) = (Vec::new(), Vec::new());
        find_stickers(&v, &mut found);
        find_paint_detail(&v, false, 1.0, &mut painted);
        (found, painted)
    });
    Ok(BuiltObject {
        kept: kept_at,
        look_key,
        named_materials: {
            let mut ids: Vec<u32> = material_names(scene, obj).iter().filter_map(|n| mats.id(n).ok()).collect();
            ids.extend(mats.inline_id(&path));
            ids.push(material::DEFAULT_MATERIAL);
            ids.sort_unstable();
            ids.dedup();
            ids
        },
        name: obj.name.clone(),
        copy_of: None,
        path,
        mesh,
        transform: obj.transform.clone(),
        voxel_size: cell,
        requested_voxel: if auto_detail.is_some() { cell } else { voxel },
        auto_detail,
        too_thin,
        tolerance,
        max_triangles: obj.max_triangles,
        lods,
        lod_levels,
        lods_asked,
        collider,
        collision_skipped,
        texture_size: obj.texture_size,
        texel_cell: field.cell_size(),
        // A sticker's letters need the pixels even on a coarse part (a big
        // ribbed box): about 48 pixels across the drawing's smaller side (a
        // pixel is half the texture cell), so a letter's stroke is several
        // pixels wide even where it falls on a narrow rib.
        // Lettering and fine lines painted on as slabs want the same.
        sticker_cell: stickers.iter().map(|&side| side / 24.0).chain(painted.iter().map(|d| d.cell)).reduce(f32::min),
        textured,
        expected_pieces: obj.pieces,
        pieces_up_to: obj.pieces_up_to,
        cloth: obj.cloth.is_some(),
        parts: bounds::named_parts(&shape),
        rig,
        attach: obj.attach.clone(),
        aim: obj.aim.clone(),
        follow,
        thin: {
            // (Made exactly: the cells' size does not matter.)
            // Thin spots of the built shape inside a solid part thinner than
            // 1.5 cells (not a cutter: the slab that cuts letters to depth is
            // inside an intersection, which `solid_parts` leaves out).
            let thin_walls = || {
                let c = field.cell_size();
                let parts: Vec<bounds::Aabb> = bounds::solid_parts(&shape).into_iter().filter(|p| p.1 > 0.0 && p.1 < c * 1.5).map(|p| p.0.expand(c)).collect();
                // At least 4 spots in one part (one or two are a corner's noise).
                let spots = if parts.is_empty() { Vec::new() } else { field.thin_spots() };
                parts.iter().any(|b| spots.iter().filter(|(q, _)| q.cmpge(b.min).all() && q.cmple(b.max).all()).count() >= 4)
            };
            let mut t = obj.shape.as_ref().filter(|_| !made_exact).map(|s| inspect::thin_details(s, &scene.defs, finest_cell, textured, thin_walls)).unwrap_or_default();
            t.extend(compile_warnings);
            t
        },
        crumbs,
        field: std::sync::Arc::new(field),
        children,
        shape: std::sync::Arc::new(shape),
        surface_materials,
        joined,
        fine_voxel: (finest_cell < cell).then_some(finest_cell),
        exact: made_exact,
        alike: alike_key(obj).map(std::sync::Arc::new),
        strands: None,
    })
}

/// Cell sizes that look like a slip: `voxelSize` is in world meters, after
/// every scale (the object's, its groups', and a `.scale()` at the top of its
/// shape), so one picked for the shape's own units is far too fine on a
/// shape scaled up (pine trees scaled 4x came out 2.1 million triangles) or
/// too coarse on one scaled down. And an object with painted lines or text
/// that sets no voxelSize (nor does a group around it) starts from the
/// scene's cells, which can be far coarser than the object: automatic detail
/// makes its shape finer, but not its paint.
fn voxel_notes(shape: &sdf::Sdf, world_scale: f32, world_voxel: f32, own_voxel: bool, set_here: bool) -> Vec<String> {
    let mut out = Vec::new();
    let b = bounds::bounds(shape);
    if b.is_empty() || !(world_voxel > 0.0) {
        return out;
    }
    // A scale at the top of the shape counts too.
    let mut inner = 1.0f32;
    let mut s = shape;
    loop {
        match s {
            sdf::Sdf::Transform { s: k, child, .. } => {
                inner *= k.abs().max_element();
                s = child;
            }
            sdf::Sdf::Named { child, .. } => s = child,
            sdf::Sdf::Paint { base, .. } => s = base,
            _ => break,
        }
    }
    let scale = world_scale * inner;
    let world_size = b.size().max_element() * world_scale;
    let across = world_size / world_voxel;
    let v = inspect::sig(world_voxel);
    if own_voxel && scale >= 2.0 && across > 800.0 {
        out.push(format!(
            "voxelSize {v} is in world meters, after scaling (this shape is scaled {}x): the object is {} across, {} cells, which makes a very heavy, slow mesh. If {v} was meant in the shape's own units, use {}",
            inspect::sig(scale),
            spatial::fmt_len(world_size),
            across.round(),
            inspect::sig(world_voxel * scale)
        ));
    } else if own_voxel && set_here && scale <= 0.5 && across < 24.0 {
        out.push(format!(
            "voxelSize {v} is in world meters, after scaling (this shape is scaled {}x): the object is {} across, only {} cells, so its shape comes out coarse. If {v} was meant in the shape's own units, use {}",
            inspect::sig(scale),
            spatial::fmt_len(world_size),
            across.round(),
            inspect::sig(world_voxel * scale)
        ));
    }
    fn painted(s: &sdf::Sdf) -> bool {
        match s {
            sdf::Sdf::Paint { .. } => true,
            sdf::Sdf::Union { children, .. } | sdf::Sdf::Intersect { children, .. } => children.iter().any(painted),
            sdf::Sdf::Subtract { base, .. } => painted(base),
            other => bounds::single_child(other).is_some_and(painted),
        }
    }
    let mut sides = b.size().to_array().map(|x| x * world_scale);
    sides.sort_by(f32::total_cmp);
    if !own_voxel && sides[1] < world_voxel * 4.0 && painted(shape) {
        out.push(format!(
            "made from the scene's cells of {v} (neither it nor a group around it sets voxelSize), though it is only {} by {}: automatic detail makes its shape finer, but painted lines and text on it are drawn at that size. Give it (or its group) .voxelSize(...), about a tenth of its smallest painted line",
            spatial::fmt_len(sides[1]),
            spatial::fmt_len(sides[2])
        ));
    }
    out
}

/// Automatic detail: walls thinner than about 1.5 cells come out ragged, with
/// holes, or not at all: `mesh` and `field` are made again with cells of 2/5
/// of the thinnest wall, as long as the surface stays under about 4 million
/// cells (a small cup can go much finer than a big room). Returns the first
/// cell size when it went finer, and walls too thin even so.
fn auto_detail(shape: &sdf::Sdf, mesh: &mut Mesh, field: &mut mesh::Field) -> (Option<f32>, Option<(f32, f32, bool)>, Option<kept::Coarse>) {
    let mut auto_detail = None;
    let mut too_thin = None;
    let mut coarse = None;
    let first = field.cell_size();
    let b = bounds::bounds(&shape);
    let s = b.size();
    let area = 2.0 * (s.x * s.y + s.y * s.z + s.z * s.x);
    // The smallest cells allowed: about 4 million over the object's surface
    // (and not over 1000 times finer than the scene's: a guard against
    // nonsense sizes).
    let finest = (area / 4.0e6).sqrt().max(first / 1000.0);
    // Which limit that is: the surface budget, or the guard.
    let by_budget = (area / 4.0e6).sqrt() >= first / 1000.0;
    // Its middle side: a thing that small (an apple in a room) comes out as a
    // few flat faces, or not at all.
    let mid_side = {
        let mut v = [s.x, s.y, s.z];
        v.sort_by(f32::total_cmp);
        v[1]
    };
    // A few rounds at most: an object found too small for the grid (it came
    // out empty) can then show thin walls of its own (a tiny cup), and finer
    // cells can show a thin part the first cells missed (a lamp's shade on
    // its pole, a bottle's neck).
    // How many rounds so far took their cells from the walls (rather than
    // from the object's size, or from its being lost).
    let mut by_walls = 0;
    let mut hopeless: Option<f32> = None;
    // Its solid parts thinner than the first cells, by the sizes written in
    // the shape: one that came out with nothing there (a ring on a desk,
    // no crumbs, no wall to see) asks for cells of its own size.
    let parts: Vec<(bounds::Aabb, f32, sdf::Sdf)> = bounds::solid_parts(&shape).into_iter().filter(|p| p.1 > 0.0 && p.1 < first * 1.5).collect();
    let times = std::env::var_os("CODETO3D_TIMES").is_some();
    for round in 0..4 {
        let cur = field.cell_size();
        let t = crate::Watch::start();
        let areas = inspect::thin_areas(&mesh, &field, cur);
        let by_mesh = areas.iter().map(|a| a.1).reduce(f32::min);
        let by_field = field.thin_wall_thickness();
        if times {
            eprintln!("    automatic detail: walls measured at cells of {} in {:.2} s", inspect::sig(cur), t.secs());
        }
        // An object smaller than about two cells comes out empty or as a crumb
        // (which is then removed): it needs smaller cells most of all.
        let mesh_size = bounds::Aabb::from_points(mesh.positions.iter().map(|&p| Vec3::from(p))).size().max_element();
        // (Crumbs are removed later: an object of crumbs only is lost too.)
        let (pieces, crumbs) = mesh.piece_count(cur * 2.0);
        let lost = !b.is_empty() && (mesh.indices.is_empty() || mesh_size < cur * 2.0 || pieces == crumbs);
        let small = !b.is_empty() && mid_side < cur * 3.0;
        let mut missing = if round == 0 { missing_part(&parts, &field, cur) } else { None };
        // One even the smallest cells allowed leave under a cell (a bead on a
        // 20 m floor) cannot be saved: warned, and not worth the finer
        // cells (the other walls still get theirs).
        if missing.is_some_and(|m| m < finest) {
            hopeless = hopeless.or(missing);
            missing = None;
        }
        let walls = by_mesh.into_iter().chain(by_field).chain(missing).reduce(f32::min);
        if round > 0 && !lost && by_walls > 0 {
            // Once more only where it still broke (in pieces, or crumbs) at
            // walls still thin for these cells: the first cells can miss a thin
            // part (a mug's handle, a lamp's shade on its pole), and one round
            // finds it. Not again: a tapered edge (a knife's, carved details)
            // looks about a cell thin at any cells and would ask for ever
            // smaller ones.
            // Clearly thin (under 3/4 of a cell: a shade, a sign's letters) and
            // the finer mesh under about 5 million triangles before
            // simplifying; or about a cell thin and under 2 million: a mug's
            // handle, yes; a carved figure that is a cell thin all over, no.
            let tris = (mesh.indices.len() / 3) as f32;
            let thin = walls.is_some_and(|t| {
                let finer_tris = tris * (cur * 2.5 / t).powi(2);
                (t < cur * 0.75 && finer_tris < 5.0e6) || (t / 2.5 < cur * 0.8 && finer_tris < 2.0e6)
            });
            if by_walls > 1 || !(thin && (pieces > 1 || crumbs > 0)) {
                break;
            }
        }
        // Cells for its walls (2/5 of the thinnest), and for its size (a
        // sixth of its middle side); lost with neither known, 4 times finer.
        let mut want = walls.map(|t| t / 2.5);
        if small {
            want = Some(want.map_or(mid_side / 6.0, |w| w.min(mid_side / 6.0)));
        }
        // Lost, or a thick object that left crumbs where a thin part (a shade on
        // a heavy base) was too thin to show, with no wall found: 4 times finer
        // (the crumbs only once, and only while that stays under about 2
        // million triangles before simplifying).
        let cheap = (mesh.indices.len() / 3) as f32 * 16.0 < 2.0e6;
        if want.is_none() && (lost || (round == 0 && crumbs > 0 && cheap)) {
            want = Some(cur / 4.0);
        }
        let Some(want) = want else { break };
        if walls.is_some_and(|t| t / 2.5 <= want) {
            by_walls += 1;
        }
        // A wall 1.5 of the smallest cells allowed still holds together. And a
        // small or lost thing asking for cells finer than allowed (a needle in
        // a hall) tries the smallest allowed: a few cells across may do.
        // (A small part that came out with nothing there too: the walls
        // around it still want their cells.)
        // (The walls found from the field can measure it a little thinner.)
        let missing_wins = missing.is_some_and(|m| walls.is_some_and(|w| w >= m * 0.7));
        let best_effort = ((small || lost) && !walls.is_some_and(|t| t / 2.5 <= want)) || missing_wins;
        if want < finest && !best_effort && !walls.is_some_and(|t| t >= finest * 1.5) {
            // Even the smallest cells allowed would leave the wall under 1.5
            // cells: it would still break, into many strips (a big thin sheet
            // can make millions of triangles). Only warn.
            // (After a first finer round, only where crumbs show it broke:
            // an object made of two pieces on purpose is not broken.)
            if round == 0 || lost || crumbs > 0 {
                too_thin = Some((walls.unwrap_or(0.0), want, by_budget));
            }
            break;
        }
        // A lost part that even the smallest cells allowed leave under 2
        // cells (a round wire that thin pinches apart) is tried at those,
        // and warned about too.
        if missing_wins && want < finest && walls.is_some_and(|t| t < finest * 2.0) {
            too_thin = Some((walls.unwrap_or(0.0), want, by_budget));
        }
        // (Already at about the finest allowed: nothing more to do.)
        if finest > cur * 0.8 {
            break;
        }
        let finer = want.clamp(finest, cur * 0.8);
        if finer >= cur * 0.9 {
            break;
        }
        // A big object with one small thin spot (a 2.6 cm gap at a ship's
        // rudder, a strip above its gun ports): finer cells all over cost
        // minutes for a few square centimeters. Kept at its cells, and said
        // where the spot is (see `kept::Coarse`).
        if round == 0 && !lost && !small && !missing_wins && area / (finer * finer) > LOCAL_THIN_CELLS {
            if let Some(c) = thin_share(&mesh, &field, &areas, cur, walls.unwrap_or(0.0), finer).filter(|c| c.share < LOCAL_THIN_SHARE) {
                if times {
                    eprintln!("    automatic detail: kept at cells of {}: walls of {} thin on {:.1}% of the surface only", inspect::sig(cur), inspect::sig(c.wall), c.share * 100.0);
                }
                coarse = Some(c);
                break;
            }
        }
        // Only the thin parts need the small cells: flat stretches get cells
        // about as big as the first ones back (see `merge_cells`).
        let t = crate::Watch::start();
        let (m2, f2) = mesh::mesh_sdf_merged(&shape, finer, merge_levels(first, finer), mesh::MERGE_MIN_TRIANGLES);
        if times {
            eprintln!("    automatic detail: meshed at cells of {} in {:.2} s", inspect::sig(f2.cell_size()), t.secs());
        }
        if f2.cell_size() >= cur * 0.9 {
            break;
        }
        auto_detail = Some(first);
        *mesh = m2;
        *field = f2;
    }
    if let (Some(m), None) = (hopeless, too_thin) {
        too_thin = Some((m, m / 2.5, by_budget));
    }
    // Still nothing there after all that: say so (no wall thickness known).
    let (pieces, crumbs) = mesh.piece_count(field.cell_size() * 2.0);
    if !b.is_empty() && pieces == crumbs && too_thin.is_none() {
        too_thin = Some((0.0, field.cell_size(), by_budget));
    }
    (auto_detail, too_thin, coarse)
}

/// Finer cells all over an object asked by a thin spot are taken only when they
/// stay under this many over its surface, or when the thin spots cover at
/// least `LOCAL_THIN_SHARE` of it (see `auto_detail`).
const LOCAL_THIN_CELLS: f32 = 500_000.0;
const LOCAL_THIN_SHARE: f32 = 0.03;

/// How much of the surface is thin (by the mesh's thin `areas` and the field's
/// thin spots, the more of the two) and where, for cells of `cur`.
fn thin_share(mesh: &Mesh, field: &mesh::Field, areas: &[(Vec<usize>, f32)], cur: f32, wall: f32, want: f32) -> Option<kept::Coarse> {
    let p = |i: u32| Vec3::from(mesh.positions[i as usize]);
    let mut thin = vec![false; mesh.positions.len()];
    let mut at = bounds::Aabb::EMPTY;
    for (a, _) in areas {
        for &i in a {
            thin[i] = true;
            at = at.union(&bounds::Aabb::from_points([p(i as u32)]));
        }
    }
    let (mut all, mut some) = (0.0f32, 0.0f32);
    for t in mesh.indices.chunks_exact(3) {
        let a = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length() * 0.5;
        all += a;
        if t.iter().any(|&i| thin[i as usize]) {
            some += a;
        }
    }
    if all <= 0.0 {
        return None;
    }
    let (spots, total) = field.thin_spots_counted();
    for (q, _) in &spots {
        at = at.union(&bounds::Aabb::from_points([*q]));
    }
    let share = (some / all).max(if total == 0 { 0.0 } else { spots.len() as f32 / total as f32 });
    if at.is_empty() {
        return None;
    }
    let _ = cur;
    Some(kept::Coarse { wall, want, share, at: [at.min.x, at.min.y, at.min.z, at.max.x, at.max.y, at.max.z] })
}

/// How many times cells may double where the surface is flat (see
/// `merge_cells`), when automatic detail went from cells of `first` to
/// `finer`: back to about `first` (4 times for 3.5 times smaller), at most 8
/// cells a side.
fn merge_levels(first: f32, finer: f32) -> u32 {
    ((first / finer * 1.25).log2().floor() as u32).clamp(1, 3)
}

/// A plain union's parts (through transforms and names), each with the
/// wrappers above it.
pub(crate) fn union_parts(shape: &sdf::Sdf) -> Vec<sdf::Sdf> {
    use sdf::Sdf;
    match shape {
        Sdf::Union { children, k } if *k <= 0.0 => children.iter().flat_map(union_parts).collect(),
        Sdf::Transform { t, rot, inv_rot, s, s_min, child } => union_parts(child)
            .into_iter()
            .map(|c| Sdf::Transform { t: *t, rot: *rot, inv_rot: *inv_rot, s: *s, s_min: *s_min, child: Box::new(c) })
            .collect(),
        Sdf::Named { name, child } => union_parts(child).into_iter().map(|c| Sdf::Named { name: name.clone(), child: Box::new(c) }).collect(),
        _ => vec![shape.clone()],
    }
}

/// A plain union split into its thin parts (by the sizes written in the shape)
/// and the rest, when the thin ones cover a small part
/// of the whole (their boxes' surfaces under a quarter of its box's): made on
/// their own, the rest keeps its own cells.
fn thin_split(shape: &sdf::Sdf, cell: f32) -> Option<(sdf::Sdf, sdf::Sdf)> {
    let parts = union_parts(shape);
    if parts.len() < 2 {
        return None;
    }
    // Each part's thinnest (unknown: not thin). The thin ones are those below
    // the first jump of 4 times or more between thicknesses (a 3 mm ring on a
    // 4 cm desk top), and thinner than 1.5 cells.
    let t: Vec<f32> = parts.iter().map(|p| bounds::solid_parts(p).iter().map(|x| x.1).filter(|&t| t > 0.0).reduce(f32::min).unwrap_or(f32::INFINITY)).collect();
    let mut sorted = t.clone();
    sorted.sort_by(f32::total_cmp);
    let cut = sorted.windows(2).find(|w| w[1] >= w[0] * 4.0).map(|w| w[0])?;
    if cut >= cell * 1.5 {
        return None;
    }
    let (thin, rest): (Vec<(sdf::Sdf, f32)>, Vec<(sdf::Sdf, f32)>) = parts.into_iter().zip(t).partition(|(_, t)| *t <= cut);

    let rest: Vec<sdf::Sdf> = rest.into_iter().map(|x| x.0).collect();
    if thin.is_empty() || rest.is_empty() {
        return None;
    }
    let area = |b: bounds::Aabb| {
        let s = b.size();
        2.0 * (s.x * s.y + s.y * s.z + s.z * s.x)
    };
    // Each thin part's own surface, about: its box's, or a wire's of its
    // thickness and length (wires along a whole fence, or slanting strings,
    // are small; their boxes are not).
    let small: f32 = thin
        .iter()
        .map(|(p, t)| {
            let b = bounds::bounds(p);
            area(b).min(4.0 * t * b.size().length())
        })
        .sum();
    let thin = sdf::Sdf::Union { children: thin.into_iter().map(|x| x.0).collect(), k: 0.0 };
    let rest = sdf::Sdf::Union { children: rest, k: 0.0 };
    (small < area(bounds::bounds(shape)) * 0.25).then_some((rest, thin))
}

/// How much of the screen's height an object covers when each level of detail
/// takes over (written to the .glb as MSFT_screencoverage).
pub const LOD_COVERAGE: [f32; 4] = [0.25, 0.1, 0.04, 0.015];
/// A level may move the surface by at most this many pixels on a screen this tall,
/// at the size where it takes over.
const LOD_PIXELS: f32 = 2.0;
const LOD_SCREEN: f32 = 1080.0;

/// Levels of detail: each simplified from the one before, with the allowed error
/// raised step by step until it has its share of the full triangles. Every shape
/// check stays on (no folding through thin walls, borders between materials kept),
/// and the error stops at about 2 pixels where the level shows. A level that cannot
/// get a fifth smaller than the one before is left out. Returns the meshes and the
/// asked level of each.
/// The exact mesh of an outline pushed straight out (an extrude or a box with
/// no rounding), under transforms and names only, when the mesh made of it has one
/// material and one color: each cap its outline cut into triangles, each edge
/// one rectangle. None for anything else, or (unless `any_count`) when that
/// would be more triangles.
fn exact_prism(shape: &sdf::Sdf, mesh: &Mesh, any_count: bool) -> Option<Mesh> {
    let look = one_look(mesh)?;
    let most = (!any_count).then(|| mesh.triangle_count());
    prism_with(shape, look, mesh.face_regions.first().copied(), most)
}

/// `exact_prism` before any grid is made: an extrude with nothing painted on
/// it has one color and material all over (pictures and patterns are not in
/// the field), so one sample of the field tells them.
fn exact_prism_alone(shape: &sdf::Sdf, field: &mesh::Field) -> Option<Mesh> {
    let b = bounds::bounds(shape);
    let s = field.sample_whole(&[b.center()]).pop()?;
    prism_with(shape, (s.c.to_array(), s.m, s.m), None, None)
}

/// `exact_prism`'s mesh with the given look (color, vertex and triangle
/// material) and color region; None when over `most` triangles.
fn prism_with(shape: &sdf::Sdf, (col, mat, fm0): ([f32; 3], u32, u32), region: Option<u32>, most: Option<usize>) -> Option<Mesh> {
    use sdf::Sdf;
    // Down to the extrude, keeping the transforms (outermost first).
    let mut node = shape;
    let mut chain: Vec<(Vec3, Quat, Vec3)> = Vec::new();
    let (mut pts, half) = loop {
        match node {
            Sdf::Transform { t, rot, s, child, .. } => {
                chain.push((*t, *rot, *s));
                node = child;
            }
            Sdf::Named { child, .. } | Sdf::Picture { base: child, .. } => node = child,
            Sdf::Prim { prim: prim::Prim::Extrude { poly, half_d, round }, .. } if *round == 0.0 => break (poly.corners()?, *half_d),
            // A box is a rectangle pushed out (a slab 3 m across: its grid
            // simplified down to the same 12 triangles took 8.6 s of work).
            Sdf::Prim { prim: prim::Prim::Box { half, round }, .. } if *round == 0.0 => {
                break ([[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[x, y]| glam::Vec2::new(x * half.x, y * half.y)).to_vec(), half.z)
            }
            _ => return None,
        }
    };
    if pts.len() > 1000 {
        return None;
    }
    // Counter-clockwise.
    let area: f32 = (0..pts.len()).map(|i| pts[i].perp_dot(pts[(i + 1) % pts.len()])).sum();
    if area < 0.0 {
        pts.reverse();
    }
    let n = pts.len();
    let caps = ear_clip(&pts)?;
    let place = |q: Vec3| chain.iter().rev().fold(q, |q, (t, rot, s)| *t + *rot * (*s * q));
    let flip = chain.iter().map(|(_, _, s)| s.x * s.y * s.z).product::<f32>() < 0.0;
    let mut m = Mesh::default();
    for z in [-half, half] {
        for p in &pts {
            m.positions.push(place(Vec3::new(p.x, p.y, z)).into());
        }
    }
    let mut tri = |a: usize, b: usize, c: usize| {
        let t = if flip { [a, c, b] } else { [a, b, c] };
        m.indices.extend(t.map(|v| v as u32));
    };
    for &[a, b, c] in &caps {
        tri(a, c, b);
        tri(n + a, n + b, n + c);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        tri(i, j, n + j);
        tri(i, n + j, n + i);
    }
    let new_nt = m.indices.len() / 3;
    if most.is_some_and(|nt| new_nt > nt) {
        return None;
    }
    m.normals = vec![[0.0, 1.0, 0.0]; 2 * n];
    m.colors = vec![col; 2 * n];
    m.materials = vec![mat; 2 * n];
    m.face_materials = vec![fm0; new_nt];
    if let Some(r) = region {
        m.face_regions = vec![r; new_nt];
    }
    Some(m)
}

/// The one color, vertex material and triangle material of a mesh that has
/// one of each (and one color region); None for an empty mesh or more.
pub(crate) fn one_look(mesh: &Mesh) -> Option<([f32; 3], u32, u32)> {
    let fm = mesh.triangle_materials();
    if fm.is_empty() || fm.iter().any(|&m| m != fm[0]) || mesh.face_regions.iter().any(|&r| r != mesh.face_regions[0]) {
        return None;
    }
    let col = mesh.colors.first().copied().unwrap_or([1.0; 3]);
    if mesh.colors.iter().any(|&c| !simplify::same_color(c, col)) {
        return None;
    }
    Some((col, mesh.materials.first().copied().unwrap_or(fm[0]), fm[0]))
}

/// A simple counter-clockwise outline cut into triangles (corner indices,
/// counter-clockwise), an ear at a time.
pub(crate) fn ear_clip(pts: &[glam::Vec2]) -> Option<Vec<[usize; 3]>> {
    let mut idx: Vec<usize> = (0..pts.len()).collect();
    let mut out = Vec::new();
    let cross = |a: glam::Vec2, b: glam::Vec2, c: glam::Vec2| (b - a).perp_dot(c - a);
    while idx.len() > 3 {
        let k = idx.len();
        let ear = (0..k).find(|&i| {
            let (a, b, c) = (pts[idx[(i + k - 1) % k]], pts[idx[i]], pts[idx[(i + 1) % k]]);
            // (Three corners on a line are no ear: that would be a flat triangle.)
            if cross(a, b, c) <= 1e-5 * (b - a).length() * (c - b).length() {
                return false;
            }
            // No other corner inside it, nor on its edges (give or take a
            // hair: a corner on the edge left a flat triangle after).
            let e = 1e-6 * (b - a).length_squared().max((c - b).length_squared()).max((a - c).length_squared());
            idx.iter().enumerate().all(|(j, &v)| {
                if j == i || j == (i + k - 1) % k || j == (i + 1) % k {
                    return true;
                }
                let p = pts[v];
                // (A corner twice, where a cut joins a hole: not in its way.)
                p == a || p == b || p == c || !(cross(a, b, p) >= -e && cross(b, c, p) >= -e && cross(c, a, p) >= -e)
            })
        })?;
        out.push([idx[(ear + k - 1) % k], idx[ear], idx[(ear + 1) % k]]);
        idx.remove(ear);
    }
    out.push([idx[0], idx[1], idx[2]]);
    Some(out)
}

/// The points farther than `reach` from every triangle of the mesh.
fn uncovered(points: Vec<Vec3>, mesh: &Mesh, reach: f32) -> Vec<Vec3> {
    // (Every crumb against every triangle: skipped when that is too much.)
    if points.is_empty() || points.len() * mesh.triangle_count() > 4_000_000 {
        return points;
    }
    let pos: Vec<Vec3> = mesh.positions.iter().map(|p| Vec3::from(*p)).collect();
    points
        .into_iter()
        .filter(|&c| {
            !mesh.indices.chunks_exact(3).any(|t| {
                let (a, b, d) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
                let (lo, hi) = (a.min(b).min(d), a.max(b).max(d));
                c.distance(c.clamp(lo, hi)) <= reach && c.distance(prim::closest_on_triangle(c, a, b, d).0) <= reach
            })
        })
        .collect()
}

fn lod_meshes(mesh: &Mesh, shares: &[f32], tolerance: f32, field: &mesh::Field) -> (Vec<Mesh>, Vec<usize>) {
    let n = mesh.triangle_count();
    let (lo, hi) = mesh.positions.iter().fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), &p| {
        (lo.min(Vec3::from(p)), hi.max(Vec3::from(p)))
    });
    let size = (hi - lo).length();
    let volume = enclosed_volume(mesh);
    let mut out = Vec::new();
    let mut levels = Vec::new();
    let mut prev = mesh.clone();
    let mut tol = tolerance.max(field.cell_size() * 0.25);
    for (i, &f) in shares.iter().enumerate() {
        let want = ((n as f32 * f).round() as usize).max(4);
        let cap = LOD_PIXELS * size / (LOD_COVERAGE[i] * LOD_SCREEN);
        let mut cur = prev.clone();
        let mut crossings = crossing::self_crossings(&cur, usize::MAX);
        while cur.triangle_count() > want && tol < cap {
            tol = (tol * 1.5).min(cap);
            let next = simplify::simplify(&cur, simplify::Target { tolerance: tol, max_triangles: Some(want), within: true, flat: true }, field, None);
            // Once the error passes a wall's thickness the surface can cross
            // itself or seal an opening: keep the last good step.
            let next_crossings = crossing::self_crossings(&next, crossings);
            if next_crossings > crossings
                || inside_out(&next, field) > inside_out(&cur, field)
                || (enclosed_volume(&next) - volume).abs() > 0.1 * volume.abs()
            {
                break;
            }
            (cur, crossings) = (next, next_crossings);
        }
        if (cur.triangle_count() as f32) <= prev.triangle_count() as f32 * 0.8 {
            levels.push(i);
            out.push(cur.clone());
            prev = cur;
        }
    }
    (out, levels)
}

/// Triangles facing the wrong way: the true shape rises toward their back (a
/// surface folded through a thin wall).
fn inside_out(mesh: &Mesh, field: &mesh::Field) -> usize {
    let h = field.cell_size() * 0.5;
    let mut pts = Vec::with_capacity(mesh.triangle_count() * 2);
    for t in mesh.indices.chunks_exact(3) {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(mesh.positions[i as usize]));
        let n = (b - a).cross(c - a).normalize_or_zero();
        let m = (a + b + c) / 3.0;
        pts.push(m + n * h);
        pts.push(m - n * h);
    }
    let mut d = vec![0.0; pts.len()];
    field.probe().eval_many(&pts, &mut d);
    d.chunks_exact(2).filter(|f| f[0] < f[1]).count()
}

fn enclosed_volume(mesh: &Mesh) -> f32 {
    mesh.indices
        .chunks_exact(3)
        .map(|t| {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(mesh.positions[i as usize]));
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

/// Most triangles in a "mesh" collision shape (physics engines are slow on big ones).
const COLLISION_TRIANGLES: usize = 1000;

fn check_collision(name: &str, path: &str) -> Result<Option<collide::Kind>> {
    collide::Kind::parse(name).ok_or_else(|| {
        Error(format!("{path}: collision must be \"auto\", \"box\", \"sphere\", \"capsule\", \"cylinder\", \"hull\", \"mesh\" or \"none\", got {name:?}"))
    })
}

/// LOD shares: each above 0 and below 1, getting smaller, at most 4.
fn check_lods(shares: &[f32], path: &str) -> Result<()> {
    let ok = !shares.is_empty() && shares.len() <= 4 && shares.iter().all(|&f| f > 0.0 && f < 1.0) && shares.windows(2).all(|w| w[1] < w[0]);
    if ok {
        Ok(())
    } else {
        Err(Error(format!(
            "{path}: lods: give 1 to 4 shares of the full triangle count, each above 0 and below 1, getting smaller (like [0.5, 0.2]); got {shares:?}"
        )))
    }
}

/// What the baked pictures cannot hold: see-through, glow, and the varnish,
/// sheen, transmission, shine and subsurface settings. Materials alike in
/// these share one mesh piece when textured.
pub(crate) fn painted_kind(i: &material::MaterialInfo) -> (u32, [u32; 3], u32, [u32; 22]) {
    (i.opacity.to_bits(), i.emissive.to_array().map(f32::to_bits), i.emissive_strength.to_bits(), i.optics.bits())
}

/// Whether to bake textures (and at what size): as the scene says, else on when
/// a material has a pattern or the scene has pictures (only textures can carry
/// them into the file).
pub(crate) fn texture_size(scene: &Scene, mats: &Materials) -> Option<Option<u32>> {
    fn asks(objs: &[ir::Object]) -> bool {
        objs.iter().any(|o| object_asks(o) == Some(true) || asks(&o.children))
    }
    match scene.settings.textures {
        Some(_) => scene.settings.texture_size(),
        None => (mats.list.iter().any(|m| m.textured()) || !mats.images.is_empty() || !mats.meshes.is_empty() || asks(&scene.objects)).then_some(None),
    }
}

/// Whether an object asks to bake (`textures(true)`, or a `textureSize`) or
/// not to (`textures(false)`).
fn object_asks(o: &ir::Object) -> Option<bool> {
    o.textures.or(o.texture_size.map(|_| true))
}

/// Whether this object's surface goes into baked pictures. When the scene asks
/// for textures every object bakes (fine paint stays sharp). When they turned
/// on by themselves (a material somewhere has a pattern), only objects with a
/// patterned or layered material or a picture bake: plain ones keep plain
/// material colors, and copies of them
/// share one mesh in the file. An object's own `textures` (or `textureSize`)
/// wins over both.
fn object_textured(scene: &Scene, mats: &Materials, obj: &ir::Object, shape: &sdf::Sdf, voxel: f32) -> bool {
    if texture_size(scene, mats).is_none() {
        return false;
    }
    if let Some(asked) = object_asks(obj) {
        return asked;
    }
    if scene.settings.textures.is_some() {
        return true;
    }
    fn any_textured(s: &sdf::Sdf, mats: &Materials) -> bool {
        use sdf::Sdf;
        match s {
            Sdf::Empty => false,
            Sdf::Prim { m, .. } => mats.list.get(*m as usize).is_some_and(|i| i.textured()),
            Sdf::Picture { .. } => true,
            Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().any(|c| any_textured(c, mats)),
            Sdf::Subtract { base, cut, .. } => any_textured(base, mats) || any_textured(cut, mats),
            // A soft edge (feather) fades materials into each other: only pictures can.
            Sdf::Paint { soft: true, .. } => true,
            Sdf::Paint { base, region, .. } => any_textured(base, mats) || any_textured(region, mats),
            Sdf::Named { child, .. }
            | Sdf::Transform { child, .. }
            | Sdf::Mirror { child, .. }
            | Sdf::Repeat { child, .. }
            | Sdf::RadialRepeat { child, .. }
            | Sdf::Slice { child, .. }
            | Sdf::Twist { child, .. }
            | Sdf::Bend { child, .. }
            | Sdf::Lift { child, .. }
            | Sdf::Warp { child, .. }
            | Sdf::Round { child, .. }
            | Sdf::Shell { child, .. }
            | Sdf::Displace { child, .. }
            | Sdf::Band { child, .. } => any_textured(child, mats),
        }
    }
    any_textured(shape, mats) || thin_paint(shape, 1.0, voxel)
}

/// Whether some paint on `shape` draws lines thinner than two cells (staff
/// lines on sheet music, pinstripes): meshed, every such line needs a border
/// of tiny triangles down both sides (132,840 triangles for two pages of
/// music); baked, the pictures carry them and the mesh needs none. `scale`:
/// how much the transforms above `shape` scale it.
fn thin_paint(shape: &sdf::Sdf, scale: f32, voxel: f32) -> bool {
    use sdf::Sdf;
    fn thin_lines(s: &Sdf, scale: f32, voxel: f32) -> bool {
        match s {
            Sdf::Prim { prim: prim::Prim::Drawing { art, .. }, .. } => art.thinnest_line().is_some_and(|w| w * scale < 2.0 * voxel),
            Sdf::Transform { s_min, child, .. } => thin_lines(child, scale * s_min, voxel),
            Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().any(|c| thin_lines(c, scale, voxel)),
            Sdf::Subtract { base, .. } => thin_lines(base, scale, voxel),
            Sdf::Named { child, .. } | Sdf::Mirror { child, .. } | Sdf::Repeat { child, .. } | Sdf::RadialRepeat { child, .. } | Sdf::Slice { child, .. } => {
                thin_lines(child, scale, voxel)
            }
            _ => false,
        }
    }
    match shape {
        Sdf::Paint { base, region, .. } => thin_lines(region, scale, voxel) || thin_paint(base, scale, voxel),
        Sdf::Transform { s_min, child, .. } => thin_paint(child, scale * s_min, voxel),
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().any(|c| thin_paint(c, scale, voxel)),
        Sdf::Subtract { base, cut, .. } => thin_paint(base, scale, voxel) || thin_paint(cut, scale, voxel),
        Sdf::Picture { base, .. } => thin_paint(base, scale, voxel),
        Sdf::Named { child, .. }
        | Sdf::Mirror { child, .. }
        | Sdf::Repeat { child, .. }
        | Sdf::RadialRepeat { child, .. }
        | Sdf::Slice { child, .. }
        | Sdf::Twist { child, .. }
        | Sdf::Bend { child, .. }
        | Sdf::Lift { child, .. }
        | Sdf::Warp { child, .. }
        | Sdf::Round { child, .. }
        | Sdf::Shell { child, .. }
        | Sdf::Displace { child, .. }
        | Sdf::Band { child, .. } => thin_paint(child, scale, voxel),
        Sdf::Empty | Sdf::Prim { .. } => false,
    }
}

/// Why an object's baked pictures depend on where it sits (so copies of it
/// cannot share one set), or None when copies bake alike. Names each material
/// and each part of it that does (its pattern, wear, dirt, which layer and by
/// what mask), so the one to change is clear.
pub(crate) fn bake_depends_on_place(obj: &BuiltObject, mats: &Materials) -> Option<String> {
    if picture::has_pictures(&obj.shape) {
        return Some("it has pictures laid on it (placed in the world)".into());
    }
    let mut out = Vec::new();
    for &m in &obj.surface_materials {
        let Some(i) = mats.list.get(m as usize) else { continue };
        let why = place_reasons(i);
        if !why.is_empty() {
            out.push(format!("material {:?}: {}", i.name, why.join(", ")));
        }
    }
    (!out.is_empty()).then(|| out.join("; "))
}

/// What in a material is worked out where the surface sits in the world.
fn place_reasons(i: &material::MaterialInfo) -> Vec<String> {
    use crate::layers::Mask;
    fn mask_words(m: &Mask) -> String {
        match m {
            Mask::Edges(_) => "edges (worn with world-space noise)".into(),
            Mask::Crevices(_) => "crevices and other objects close by".into(),
            Mask::Facing { .. } => "which way it faces in the world".into(),
            Mask::Noise(_) => "noise laid in world space".into(),
            Mask::Height { .. } => "height in the world".into(),
            Mask::Streaks(_) => "streaks running down in the world".into(),
            Mask::Exposed { .. } => "parts that stick out (world-space noise)".into(),
            Mask::Within { .. } => "a shape in world space".into(),
            Mask::And(v) | Mask::Or(v) => v.iter().map(mask_words).collect::<Vec<_>>().join(" and "),
            Mask::Not(m) => format!("not {}", mask_words(m)),
            Mask::Everywhere => "everywhere".into(),
        }
    }
    let mut why = Vec::new();
    if i.pattern.as_ref().is_some_and(|p| p.world) {
        why.push("its pattern is in world space (space: \"world\")".to_string());
    }
    if i.wear.is_some() {
        why.push("its wear (worked out where it stands)".to_string());
    }
    if i.dirt.is_some() {
        why.push("its dirt (gathers where other objects come close)".to_string());
    }
    for l in &i.layers {
        let by = match &l.mask {
            Some(m) => format!("masked by {}", mask_words(m)),
            None => "its pattern is laid in world space".to_string(),
        };
        why.push(format!("layer {:?} ({by})", l.name));
    }
    why
}

/// Spots spread over a triangle (weights of its corners): the middle, and six
/// more around it, each standing for about the same share of its area.
const TRIANGLE_SPOTS: [[f32; 3]; 7] = [
    [1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0],
    [2.0 / 3.0, 1.0 / 6.0, 1.0 / 6.0],
    [1.0 / 6.0, 2.0 / 3.0, 1.0 / 6.0],
    [1.0 / 6.0, 1.0 / 6.0, 2.0 / 3.0],
    [5.0 / 12.0, 5.0 / 12.0, 1.0 / 6.0],
    [1.0 / 6.0, 5.0 / 12.0, 5.0 / 12.0],
    [5.0 / 12.0, 1.0 / 6.0, 5.0 / 12.0],
];

/// The material on most of a triangle (among those `fits` accepts), by spots
/// spread over it. One spot alone (its middle) can land on a small painted mark
/// or on the far side of a border the triangle crosses, and color all of it.
/// A tie goes to the middle's material.
fn most_of_triangle(probe: &mut mesh::Probe, corners: [Vec3; 3], fits: impl Fn(u32) -> bool) -> Option<u32> {
    let mut votes: Vec<(u32, u32)> = Vec::with_capacity(TRIANGLE_SPOTS.len());
    for w in TRIANGLE_SPOTS {
        let m = probe.sample(corners[0] * w[0] + corners[1] * w[1] + corners[2] * w[2]).m;
        if !fits(m) {
            continue;
        }
        match votes.iter_mut().find(|(v, _)| *v == m) {
            Some((_, n)) => *n += 1,
            None => votes.push((m, 1)),
        }
    }
    // The middle votes first, so it wins a tie.
    let best = votes.iter().map(|&(_, n)| n).max()?;
    votes.iter().find(|&&(_, n)| n == best).map(|&(m, _)| m)
}

/// Makes materials that differ only in what the baked pictures hold (color,
/// metal, roughness) into one: the first of each kind of glass and glow.
fn merge_painted_materials(mesh: &mut Mesh, mats: &Materials) {
    let kind = |m: u32| painted_kind(&mats.list[m as usize]);
    let mut first: std::collections::HashMap<_, u32> = std::collections::HashMap::new();
    let mut rep = |m: u32| *first.entry(kind(m)).or_insert(m);
    for m in mesh.materials.iter_mut().chain(mesh.face_materials.iter_mut()) {
        *m = rep(*m);
    }
    mesh.face_regions.clear();
}

pub fn build_glb(scene: &Scene) -> Result<Vec<u8>> {
    build_glb_posed(scene, None)
}

/// Builds a .glb; with a pose, every skeleton is frozen in that pose (no skins).
pub fn build_glb_posed(scene: &Scene, pose: Option<&str>) -> Result<Vec<u8>> {
    // The scene's own pose unless asked another ("rest": none).
    let shown = pose::shown_pose(scene, pose);
    let pose = shown.as_deref();
    let mats = Materials::from_scene(scene)?;
    if let Some(p) = pose {
        check_pose(scene, p)?;
    }
    let times = std::env::var_os("CODETO3D_TIMES").is_some();
    let t = crate::Watch::start();
    let kept_at = glb_at(scene, None, pose);
    if let Some(glb) = kept_at.as_deref().and_then(kept::load_bytes) {
        if times {
            eprintln!("file kept from before (the same placed scene) in {:.2} s", t.secs());
        }
        return Ok(glb);
    }
    let built = build_objects(scene, &mats)?;
    if times {
        eprintln!("all objects built in {:.2} s", t.secs());
    }
    let t = crate::Watch::start();
    let glb = gltf::write_glb_textured(&built, &mats, pose, texture_size(scene, &mats))?;
    if times {
        eprintln!("file written (textures baked) in {:.2} s", t.secs());
    }
    if let Some(at) = &kept_at {
        kept::save_bytes(at, &glb);
    }
    Ok(glb)
}

/// Where the .glb made from the placed `scene` is kept (only the object
/// `focus` and its children, frozen in `pose`): the file follows from the
/// placed scene alone (with its fallen cloths, which its text leaves out), so
/// an unchanged scene, or a posed render of it, loads it instead of meshing,
/// posing, baking and writing it again.
fn glb_at(scene: &Scene, focus: Option<&str>, pose: Option<&str>) -> Option<std::path::PathBuf> {
    fn extra(objs: &[ir::Object], out: &mut Vec<u8>) {
        for o in objs {
            out.push(o.pieces_up_to as u8);
            if let Some(c) = &o.cloth_surface {
                out.extend(c.points.iter().flat_map(|p| p.to_array()).flat_map(|v| v.to_bits().to_le_bytes()));
                out.extend(c.triangles.iter().flatten().flat_map(|i| i.to_le_bytes()));
                out.extend_from_slice(&c.half.to_bits().to_le_bytes());
            }
            out.push(b'(');
            extra(&o.children, out);
            out.push(b')');
        }
    }
    let text = serde_json::to_vec(scene).ok()?;
    let mut more = Vec::new();
    extra(&scene.objects, &mut more);
    let opt = |o: Option<&str>| o.map_or(vec![0], |s| [&[1u8][..], s.as_bytes()].concat());
    kept::key(&[b"glb file", &text, &more, &opt(focus), &opt(pose)])
}

/// Errors unless some skeleton in the scene has a pose named `p`.
pub(crate) fn check_pose(scene: &Scene, p: &str) -> Result<()> {
    fn names(o: &ir::Object, out: &mut Vec<String>) {
        if let Some(s) = &o.skeleton {
            out.extend(s.poses.keys().cloned());
        }
        o.children.iter().for_each(|c| names(c, out));
    }
    let mut all = Vec::new();
    scene.objects.iter().for_each(|o| names(o, &mut all));
    if all.iter().any(|n| n == p) {
        return Ok(());
    }
    all.sort();
    all.dedup();
    let known = if all.is_empty() { "the scene has no poses".to_string() } else { format!("poses: {}", all.join(", ")) };
    Err(Error(format!("no skeleton in the scene has a pose named {p:?} ({known})")))
}

/// Whether `focus` names this object: its name, or its full path ("car/wheel").
pub(crate) fn focus_matches(focus: &str, name: &str, path: &str) -> bool {
    focus == name || focus == path
}

/// The world box around every part named `part` (an error naming the parts there are).
/// The box a zoomed render frames, still drawing everything around it. `zoom` is
/// a named part ("leg": every part with that name), an object or part of one
/// ("table", "car/wheel", "table#top"), a point and radius ("x,y,z,r") or a box
/// ("x0,y0,z0,x1,y1,z1"). Also says whether it is a named part (a pose moves those,
/// so a posed render follows them).
/// A zoom given as numbers: a point and radius "x,y,z,r" or a box
/// "x0,y0,z0,x1,y1,z1". None when it is a name (no commas).
fn zoom_box(zoom: &str) -> Result<Option<bounds::Aabb>> {
    if !zoom.contains(',') {
        return Ok(None);
    }
    let nums: Vec<f32> = zoom.split(',').filter_map(|t| t.trim().parse::<f32>().ok()).collect();
    if nums.len() == 4 && nums.iter().all(|v| v.is_finite()) && nums[3] < 1e-4 {
        return Err(Error(format!("zoom {zoom:?}: the radius (the 4th number) must be at least 0.0001 (a tenth of a millimeter)")));
    }
    let bad = || Error(format!("zoom {zoom:?}: give a point and radius \"x,y,z,r\" or a box \"x0,y0,z0,x1,y1,z1\" (numbers in meters)"));
    if nums.len() != zoom.split(',').count() || !nums.iter().all(|v| v.is_finite()) {
        return Err(bad());
    }
    match nums[..] {
        [x, y, z, r] if r > 0.0 => Ok(Some(bounds::Aabb::new(Vec3::new(x, y, z) - r, Vec3::new(x, y, z) + r))),
        [x0, y0, z0, x1, y1, z1] => {
            let (a, b) = (Vec3::new(x0, y0, z0), Vec3::new(x1, y1, z1));
            if (a - b).abs().max_element() <= 0.0 {
                return Err(Error(format!("zoom {zoom:?}: the box has no size (its two corners are the same point)")));
            }
            Ok(Some(bounds::Aabb::new(a.min(b), a.max(b))))
        }
        _ => Err(bad()),
    }
}

/// Draws a .glb file (one made here or anywhere else) as it is: its meshes, normals
/// and pictures. `focus` shows only the node with that name or path and what hangs
/// under it; `part` zooms to a node (still drawing what is around it), a point and
/// radius "x,y,z,r" or a box "x0,y0,z0,x1,y1,z1". Sources: glb (the default),
/// mesh (the same) or wireframe.
pub fn render_glb_file_png(bytes: &[u8], opts: &RenderOptions) -> Result<Vec<u8>> {
    if opts.pose.is_some() || opts.bones || opts.layer.is_some() {
        return Err(Error("a .glb file is drawn as it is: --pose, --bones and --layer need the model (.ts or .json)".into()));
    }
    let mut opts = opts.clone();
    opts.source = match opts.source {
        render::Source::Field | render::Source::Glb | render::Source::Mesh => render::Source::Glb,
        render::Source::Wireframe => render::Source::Wireframe,
        _ => return Err(Error("a .glb file can be drawn with --source glb (the default) or wireframe".into())),
    };
    let m = glb_read::world_mesh_only(bytes, opts.focus.as_deref())?;
    // What is drawn: the triangles and the strands (a node of strands alone has no triangles).
    let drawn = |m: &render::WorldMesh| {
        m.strands.iter().fold(bounds::Aabb::from_points(m.positions.iter().copied()), |b, s| b.union(&bounds::Aabb::from_points(s.points.iter().copied())))
    };
    let shown = drawn(&m);
    let frame = match opts.part.as_deref() {
        None => None,
        Some(z) => {
            let b = match zoom_box(z)? {
                Some(b) => b,
                None => drawn(&glb_read::world_mesh_only(bytes, Some(z))?),
            };
            let meets = !shown.is_empty() && (b.min.cmple(shown.max) & b.max.cmpge(shown.min)).all();
            if !meets {
                return Err(Error(format!(
                    "zoom {z:?}: nothing is drawn there (everything shown lies within [{}] to [{}])",
                    shown.min.to_array().map(|v| format!("{}", (v * 1000.0).round() / 1000.0)).join(", "),
                    shown.max.to_array().map(|v| format!("{}", (v * 1000.0).round() / 1000.0)).join(", ")
                )));
            }
            Some(b)
        }
    };
    render::render_mesh_png(&m, &opts, frame)
}

fn zoom_frame(scene: &Scene, mats: &Materials, world: &sdf::Sdf, zoom: &str) -> Result<(bounds::Aabb, bool)> {
    if zoom.trim().is_empty() {
        return Err(Error("zoom: give a part, an object, \"object#part\", \"x,y,z,r\" or \"x0,y0,z0,x1,y1,z1\"".into()));
    }
    if let Some(b) = zoom_box(zoom)? {
        return Ok((b, false));
    }
    if let Some((obj, part)) = zoom.split_once('#') {
        check_focus(scene, obj)?;
        let w = sdf::compile_world(scene, mats, Some(obj))?;
        return part_frame(&w, part).map(|b| (b, true)).map_err(|e| Error(format!("{obj}: {e}")));
    }
    // A part name first (as before), then an object.
    if bounds::named_parts(world).iter().any(|(n, _)| n == zoom) {
        return part_frame(world, zoom).map(|b| (b, true));
    }
    if check_focus(scene, zoom).is_ok() {
        // The object's shape and its strands (an object can be strands alone: hair).
        let b = bounds::bounds(&sdf::compile_world(scene, mats, Some(zoom))?).union(&strands_box(scene, mats, Some(zoom))?);
        if !b.is_empty() {
            return Ok((b, false));
        }
    }
    // Scattered copies are named "apple_1", "apple_2"...: "apple" means all of them.
    let copies = scattered_copies(scene, zoom);
    if !copies.is_empty() {
        let mut b = bounds::Aabb::EMPTY;
        for c in &copies {
            b = b.union(&bounds::bounds(&sdf::compile_world(scene, mats, Some(c))?)).union(&strands_box(scene, mats, Some(c))?);
        }
        if !b.is_empty() {
            return Ok((b, false));
        }
    }
    part_frame(world, zoom).map(|b| (b, true)).map_err(|e| Error(format!("{e}; or give an object, \"object#part\", \"x,y,z,r\" or \"x0,y0,z0,x1,y1,z1\"")))
}

/// Whether the object at `path` is a scattered copy of `name` ("apple_3" of
/// "apple" or "shop/apple").
fn copy_of(name: &str, path: &str) -> bool {
    let base = path.rsplit_once('_').filter(|(_, n)| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())).map(|(b, _)| b);
    base.is_some_and(|b| b == name || b.rsplit('/').next() == Some(name))
}

/// Paths of the objects named `name` + "_" + a number (the copies `scatter` makes).
fn scattered_copies(scene: &Scene, name: &str) -> Vec<String> {
    fn walk(o: &ir::Object, parent: &str, name: &str, out: &mut Vec<String>) {
        let path = object_path(parent, &o.name);
        if copy_of(name, &path) {
            out.push(path.clone());
        }
        for c in &o.children {
            walk(c, &path, name, out);
        }
    }
    let mut out = Vec::new();
    for o in &scene.objects {
        walk(o, "", name, &mut out);
    }
    out
}

fn part_frame(world: &sdf::Sdf, part: &str) -> Result<bounds::Aabb> {
    let parts = bounds::named_parts(world);
    let b = parts.iter().filter(|(n, _)| n == part).fold(bounds::Aabb::EMPTY, |a, (_, b)| a.union(b));
    if !b.is_empty() {
        return Ok(b);
    }
    let mut names: Vec<&str> = parts.iter().map(|(n, _)| n.as_str()).collect();
    names.sort();
    names.dedup();
    let more = if names.len() > 40 { format!(" and {} more", names.len() - 40) } else { String::new() };
    names.truncate(40);
    Err(Error(if names.is_empty() {
        format!("no part named {part:?}: nothing in view has named parts (name one with .name(\"...\"))")
    } else {
        format!("no part named {part:?} (parts: {}{more})", names.join(", "))
    }))
}

/// An error unless some object matches `focus`.
fn check_focus(scene: &Scene, focus: &str) -> Result<()> {
    fn walk(o: &ir::Object, parent: &str, focus: &str, all: &mut Vec<String>) -> bool {
        let path = object_path(parent, &o.name);
        let hit = focus_matches(focus, &o.name, &path);
        all.push(path.clone());
        o.children.iter().fold(hit, |h, c| walk(c, &path, focus, all) || h)
    }
    let mut all = Vec::new();
    if scene.objects.iter().fold(false, |h, o| walk(o, "", focus, &mut all) || h) {
        return Ok(());
    }
    Err(Error(format!("no object named {focus:?} (objects: {})", all.join(", "))))
}

/// Compares the model with a picture of the real thing (PNG or JPEG with a plain
/// or transparent background), drawn from `view` (use the picture's angle).
/// `size`: the width of each of the three panels. `opts` picks the source, pose,
/// object and part as for `render_png`; its views and size are ignored.
pub fn compare_png(scene: &Scene, picture: &[u8], view: render::View, size: u32, opts: &RenderOptions) -> Result<(Vec<u8>, compare::CompareReport)> {
    let pic = compare::decode(picture)?;
    let n = size.clamp(64, 2048) as usize;
    let m = n * 2;
    let png = render_png(scene, &RenderOptions { size: m as u32, views: vec![view], labels: false, bloom: false, ..opts.clone() })?;
    let shot = compare::decode(&png)?;
    if shot.w != m || shot.h != m {
        return Err(Error(format!("internal: model render is {}x{}, expected {m}x{m}", shot.w, shot.h)));
    }
    let rgb: Vec<u8> = shot.rgb.iter().flat_map(|c| c.map(|v| (v * 255.0).round() as u8)).collect();
    compare::compare(&pic, &rgb, m, n)
}

/// Like [`compare_png`], with `views`: one view; a comma-separated list (each is
/// scored and the best one is drawn); or `auto`, which searches for the angle
/// (and lens) the picture was taken from. The report lists what was tried.
pub fn compare_views_png(scene: &Scene, picture: &[u8], views: &str, size: u32, opts: &RenderOptions) -> Result<(Vec<u8>, compare::CompareReport)> {
    let spec = views.trim().to_ascii_lowercase();
    let auto = spec == "auto";
    let list = if auto { Vec::new() } else { render::View::parse_list(&spec)? };
    if list.len() == 1 {
        let (png, mut r) = compare_png(scene, picture, list[0], size, opts)?;
        r.view = list[0].spec();
        return Ok((png, r));
    }
    if list.is_empty() && !auto {
        return Err(Error("no view given".into()));
    }
    // Score views on small renders, many per render call.
    const N: usize = 80;
    const M: usize = 2 * N;
    let pic = compare::decode(picture)?;
    let target = compare::target(&pic, N);
    // (view, outline match, rank): the rank also counts color, so the front and
    // the back (the same outline, mirrored) are told apart.
    let mut scores: Vec<(render::View, f32, f32)> = Vec::new();
    let score = |views: Vec<render::View>, scores: &mut Vec<(render::View, f32, f32)>| -> Result<()> {
        let mut fresh: Vec<render::View> = Vec::new();
        for v in views {
            let s = v.spec();
            if !scores.iter().any(|t| t.0.spec() == s) && !fresh.iter().any(|f| f.spec() == s) {
                fresh.push(v);
            }
        }
        for chunk in fresh.chunks(64) {
            let png = render_png(scene, &RenderOptions { size: M as u32, views: chunk.to_vec(), labels: false, bloom: false, ..opts.clone() })?;
            let grid = compare::decode(&png)?;
            let cols = (chunk.len() as f32).sqrt().ceil() as usize;
            for (i, v) in chunk.iter().enumerate() {
                let (tx, ty) = ((i % cols) * (M + 2), (i / cols) * (M + 2));
                let mut rgb = Vec::with_capacity(M * M * 3);
                for y in 0..M {
                    for x in 0..M {
                        rgb.extend(grid.rgb[(ty + y) * grid.w + tx + x].map(|c| (c * 255.0).round() as u8));
                    }
                }
                let (outline, color) = compare::outline_match(&target, &rgb, M);
                scores.push((*v, outline, outline - 0.3 * color));
            }
        }
        scores.sort_by(|a, b| b.2.total_cmp(&a.2));
        Ok(())
    };
    let angle = |yaw: f32, pitch: f32, fov: f32| render::View::Angle {
        yaw: (yaw + 540.0).rem_euclid(360.0) - 180.0,
        pitch: pitch.clamp(-89.0, 89.0),
        fov: fov.clamp(0.0, 90.0),
    };
    if auto {
        // All around, from level to well above, flat and with perspective; then
        // closer around the best few, then finer around the best.
        let mut coarse = Vec::new();
        for yaw in (0..12).map(|k| k as f32 * 30.0 - 180.0) {
            for pitch in [0.0, 15.0, 30.0, 50.0] {
                for fov in [0.0, 35.0] {
                    coarse.push(angle(yaw, pitch, fov));
                }
            }
        }
        score(coarse, &mut scores)?;
        for (steps, fovs, keep) in [([15.0f32, 7.0], [0.0f32, 20.0, 35.0, 50.0], 3usize), ([5.0, 3.0], [-8.0, 0.0, 8.0, 0.0], 1)] {
            let best: Vec<render::View> = scores.iter().take(keep).map(|s| s.0).collect();
            let mut near = Vec::new();
            for v in best {
                let render::View::Angle { yaw, pitch, fov } = v else { continue };
                for dy in [-steps[0], 0.0, steps[0]] {
                    for dp in [-steps[1], 0.0, steps[1]] {
                        for f in fovs {
                            // The first round tries each lens; the second nudges this one.
                            let f = if keep > 1 { f } else { fov + f };
                            near.push(angle(yaw + dy, pitch + dp, f));
                        }
                    }
                }
            }
            score(near, &mut scores)?;
        }
    } else {
        score(list, &mut scores)?;
    }
    let best = scores.first().ok_or_else(|| Error("no view could be scored".into()))?.0;
    let (png, mut r) = compare_png(scene, picture, best, size, opts)?;
    r.view = best.spec();
    r.tried = scores.iter().take(if auto { 5 } else { scores.len() }).map(|(v, s, _)| (v.spec(), *s)).collect();
    Ok((png, r))
}

pub fn render_png(scene: &Scene, opts: &RenderOptions) -> Result<Vec<u8>> {
    // The scene's own pose unless asked another ("rest": none).
    let shown = RenderOptions { pose: pose::shown_pose(scene, opts.pose.as_deref()), ..opts.clone() };
    let opts = &shown;
    let mats = Materials::from_scene(scene)?;
    let focus = opts.focus.as_deref();
    if let Some(f) = focus {
        check_focus(scene, f)?;
    }
    if let Some(name) = &opts.layer {
        let known = |m: &material::MaterialInfo| {
            (name == "wear" && m.wear.is_some()) || (name == "dirt" && m.dirt.is_some()) || m.layers.iter().any(|l| &l.name == name)
        };
        if !mats.list.iter().any(known) {
            let mut names: Vec<String> = mats
                .list
                .iter()
                .flat_map(|m| m.wear.as_ref().map(|_| "wear".to_string()).into_iter().chain(m.dirt.as_ref().map(|_| "dirt".into())).chain(m.layers.iter().map(|l| l.name.clone())))
                .collect();
            names.sort();
            names.dedup();
            return Err(Error(format!("no material has a layer named {name:?} (layers: {names:?})")));
        }
        if opts.source != render::Source::Field || opts.pose.is_some() || opts.bones {
            return Err(Error("--layer shows a mask on the exact shape: use the field source, without a pose or bones".into()));
        }
    }
    if opts.clip {
        if opts.part.is_none() {
            return Err(Error("--clip leaves out what is in front of a zoomed spot: give --zoom too".into()));
        }
    }
    let named_zoom = opts.part.as_deref().is_some_and(|z| !z.contains(','));
    // With textures on, paint and patterns live in the baked pictures, so the
    // mesh source draws the file too (the same triangles, with the pictures):
    // vertex colors alone smear a thin painted stripe across big triangles.
    // A pose can only be drawn from the mesh (the exact shape does not bend), so
    // the field source with a pose draws the file too, paint and all.
    let meshed = opts.source == render::Source::Mesh || (opts.source == render::Source::Field && opts.pose.is_some());
    if opts.source == render::Source::Field && !opts.bones {
        if let Some(p) = &opts.pose {
            // Said, not done quietly: the picture is the mesh, not the exact shape.
            let whose = if scene.settings.pose.as_deref() == Some(p.as_str()) && shown.pose.is_some() { format!("the scene is shown in its pose {p:?} (.pose())") } else { format!("pose {p:?}") };
            eprintln!("note: {whose}: the exact shape does not bend, so --source field draws the exported mesh (with its baked pictures) instead. For the exact shape, draw it at rest with --pose rest");
        }
    }
    let baked = meshed && !opts.bones && texture_size(scene, &mats).is_some();
    let glb_view = opts.source == render::Source::Glb || baked;
    let field_view = opts.source == render::Source::Field && opts.pose.is_none() && !opts.bones;
    let times = std::env::var_os("CODETO3D_TIMES").is_some();
    let t = crate::Watch::start();
    let world = if field_view || opts.part.is_some() { Some(sdf::compile_world(scene, &mats, focus)?) } else { None };
    if times {
        eprintln!("render: shape {:.2} s", t.secs());
    }
    let t = crate::Watch::start();
    let (frame, named_part) = match (&opts.part, &world) {
        (Some(p), Some(w)) => {
            let (b, named) = zoom_frame(scene, &mats, w, p)?;
            // Strands are drawn too (hair, fur, grass), though they are not in the shape.
            let hair = strands_box(scene, &mats, focus)?;
            let all = bounds::bounds(w).union(&hair);
            // Also nothing there when the nearest surface is farther from its middle
            // than its corners (a spot in the air between a table's legs). (Twice
            // as far, for shapes whose distances are only estimates.)
            let near = w.dist(b.center()) <= b.size().length() || !hair.intersect(&b).is_empty();
            let meets = !all.is_empty() && near && (b.min.cmple(all.max) & b.max.cmpge(all.min)).all();
            if meets && b.size().max_element() > all.size().max_element() * 50.0 {
                return Err(Error(format!(
                    "zoom {p:?}: that is over 50 times bigger than everything shown ({} across); give a smaller radius, or leave out the zoom",
                    (all.size().max_element() * 1000.0).round() / 1000.0
                )));
            }
            if !meets {
                return Err(Error(format!(
                    "zoom {p:?}: nothing{} is drawn there (everything shown lies within [{}] to [{}])",
                    if focus.is_some() { " of the shown object" } else { "" },
                    all.min.to_array().map(|v| format!("{}", (v * 1000.0).round() / 1000.0)).join(", "),
                    all.max.to_array().map(|v| format!("{}", (v * 1000.0).round() / 1000.0)).join(", ")
                )));
            }
            // A spot or box given by numbers is framed on what is drawn in
            // it, not on its empty corners (a box round a module, with air
            // on one side, showed it small in the left half of the picture).
            let b = if named_zoom { b } else { drawn_within(w, &hair, &b).unwrap_or(b) };
            (Some(b), named)
        }
        _ => (None, false),
    };
    if times && frame.is_some() {
        eprintln!("render: zoom frame {:.2} s", t.secs());
    }
    // A zoom to a spot (a point or a box, not a named object or part, no pose)
    // builds only the objects that reach near it: a look at one gauge needs
    // not mesh the whole machine.
    let near_spot: Option<Scene> = match (&frame, &world) {
        (Some(b), Some(sdf::Sdf::Union { children, .. }))
            if !named_zoom && !named_part && focus.is_none() && opts.pose.is_none() && children.len() == scene.objects.len() && !field_view =>
        {
            let around = b.expand(b.size().max_element());
            let mut objects: Vec<ir::Object> = Vec::new();
            for (o, c) in scene.objects.iter().zip(children) {
                // Its shape or its strands (an object of strands alone has no shape).
                let reach = bounds::bounds(c).union(&object_strands_box(scene, &mats, o, "", Mat4::IDENTITY)?);
                if !reach.intersect(&around).is_empty() {
                    objects.push(o.clone());
                }
            }
            (objects.len() < scene.objects.len()).then(|| Scene { objects, ..scene.clone() })
        }
        _ => None,
    };
    let build_shown = |posed: bool| -> Result<Vec<BuiltObject>> {
        match &near_spot {
            Some(part) => build_some_at(part, &mats, None, posed, scene_voxel_size(scene, &mats)?),
            None => build_some(scene, &mats, focus, posed),
        }
    };
    if glb_view {
        // The file exactly as export writes it (only the shown objects), read back
        // and drawn with its pictures.
        if let Some(p) = &opts.pose {
            check_pose(scene, p)?;
        }
        let t = crate::Watch::start();
        // The file kept from before (see `glb_at`), for the objects shown.
        let kept_at = match &near_spot {
            Some(part) => glb_at(part, None, opts.pose.as_deref()),
            None => glb_at(scene, focus, opts.pose.as_deref()),
        };
        let glb = match kept_at.as_deref().and_then(kept::load_bytes) {
            Some(glb) => {
                if times {
                    eprintln!("render: file kept from before in {:.2} s", t.secs());
                }
                glb
            }
            None => {
                let built = build_shown(opts.pose.is_some())?;
                if times {
                    eprintln!("render: objects made or loaded in {:.2} s", t.secs());
                }
                let t = crate::Watch::start();
                let glb = gltf::write_glb_textured(&built, &mats, opts.pose.as_deref(), texture_size(scene, &mats))?;
                if times {
                    eprintln!("render: file written (shading, {}textures) in {:.2} s", if opts.pose.is_some() { "posing, " } else { "" }, t.secs());
                }
                if let Some(at) = &kept_at {
                    kept::save_bytes(at, &glb);
                }
                glb
            }
        };
        let t = crate::Watch::start();
        let wm = glb_read::world_mesh(&glb)?;
        if times {
            eprintln!("render: file read back in {:.2} s", t.secs());
        }
        // With a pose, a zoomed part or object is framed where the pose moved
        // it: found on the posed meshes (kept from before, so quick), then
        // drawn from the file with its pictures.
        let frame = if opts.pose.is_some() && named_zoom {
            let t = crate::Watch::start();
            let built = build_shown(true)?;
            let (_, posed) = posed_world_mesh(&built, opts, focus, &mats, frame, named_part);
            if times {
                eprintln!("render: posed frame found in {:.2} s", t.secs());
            }
            posed
        } else {
            frame
        };
        let t = crate::Watch::start();
        let png = render::render_mesh_png(&wm, opts, frame);
        if times {
            eprintln!("render: drawn in {:.2} s", t.secs());
        }
        return png;
    }
    if field_view {
        let t = crate::Watch::start();
        let mut looks = field_looks(&mats, opts.layer.clone(), world.as_ref().unwrap());
        looks.strands = world_strands(scene, &mats, focus)?;
        if times {
            eprintln!("render: looks {:.2} s", t.secs());
        }
        return render::render_png(world.as_ref().unwrap(), opts, &looks, frame);
    }
    // Render exactly what export writes: simplified meshes with export normals.
    // A pose deforms skinned meshes, so it always renders the mesh.
    if let Some(p) = &opts.pose {
        check_pose(scene, p)?;
    }
    let t = crate::Watch::start();
    let built = build_shown(opts.pose.is_some())?;
    if times {
        eprintln!("render: objects made or loaded in {:.2} s", t.secs());
    }
    let t = crate::Watch::start();
    let (wm, frame) = posed_world_mesh(&built, opts, focus, &mats, frame, named_part);
    if times {
        eprintln!("render: shading{} in {:.2} s", if opts.pose.is_some() { " and posing" } else { "" }, t.secs());
    }
    let t = crate::Watch::start();
    let png = render::render_mesh_png(&wm, opts, frame);
    if times {
        eprintln!("render: drawn in {:.2} s", t.secs());
    }
    png
}

/// The part of box `b` that the shapes of `w` reach into (each object's
/// bounds cut to `b`), when that is clearly smaller than `b`.
fn drawn_within(w: &sdf::Sdf, strands: &bounds::Aabb, b: &bounds::Aabb) -> Option<bounds::Aabb> {
    let parts: Vec<&sdf::Sdf> = match w {
        sdf::Sdf::Union { children, .. } => children.iter().collect(),
        other => vec![other],
    };
    let mut t = strands.intersect(b);
    for p in parts {
        let pb = bounds::bounds(p).intersect(b);
        if !pb.is_empty() {
            t = t.union(&pb);
        }
    }
    if t.is_empty() {
        return None;
    }
    // Only when it saves a good part of the picture on some side.
    ((b.size() - t.size()).max_element() > b.size().max_element() * 0.1).then_some(t)
}

/// The shown objects' meshes in world space, posed with `opts.pose`, and the
/// box to frame: with a pose, a zoomed part or object is framed where the
/// pose moved it (`frame` as it is otherwise).
fn posed_world_mesh(built: &[BuiltObject], opts: &RenderOptions, focus: Option<&str>, mats: &Materials, frame: Option<bounds::Aabb>, named_part: bool) -> (render::WorldMesh, Option<bounds::Aabb>) {
    let mut wm = render::WorldMesh::default();
    /// `parent_skin`: the parent's skinning matrices, for an object that follows its skin.
    #[allow(clippy::too_many_arguments)]
    fn add(
        o: &BuiltObject,
        parent: Mat4,
        pose: Option<&str>,
        weights: bool,
        wm: &mut render::WorldMesh,
        parent_skin: Option<&[Mat4]>,
        focus: Option<&str>,
        shown: bool,
        mats: &Materials,
        // With a pose and a part: the part's box at rest, and the posed box being found.
        part_box: Option<(&bounds::Aabb, &mut bounds::Aabb)>,
        // With a pose and a zoomed object: its name, and the vertex ranges it drew.
        zoom_obj: Option<&str>,
        hits: &mut Vec<(usize, usize)>,
    ) {
        let mut part_box = part_box;
        let hit = zoom_obj.is_some_and(|z| focus_matches(z, &o.name, &o.path) || copy_of(z, &o.path));
        let first = wm.positions.len();
        let world = parent * transform_matrix(&o.transform);
        let shown = shown || focus.is_none_or(|f| focus_matches(f, &o.name, &o.path));
        let (m, source) = o.shaded();
        // A followSkin mesh is moved into the parent's space, skinned there, and
        // drawn with the parent's matrix.
        let follow = o.follow.as_ref().zip(parent_skin);
        let draw = if follow.is_some() { parent } else { world };
        let normal_m = draw.inverse().transpose();
        let base = wm.positions.len() as u32;
        let skin_mats = o.rig.as_ref().map(|r| r.skin_matrices(pose));
        if let (Some(r), Some(sm), true) = (&o.rig, &skin_mats, shown) {
            for (i, b) in r.bones.iter().enumerate() {
                let m = world * sm[i];
                wm.bones.push((m.transform_point3(b.head), m.transform_point3(b.tail), rig::bone_color(i)));
                if weights {
                    wm.legend.push((format!("{}/{}", o.name, b.name), rig::bone_color(i)));
                }
            }
        }
        let mut colors: Vec<Vec3> = m.colors.iter().map(|c| Vec3::from(*c)).collect();
        if weights {
            colors.iter_mut().for_each(|c| *c = Vec3::splat(0.35));
        }
        let (pos, nrm): (Vec<Vec3>, Vec<Vec3>) = match (&o.rig, &skin_mats) {
            (Some(r), Some(sm)) => {
                let (j, w) = r.remap(&source);
                if weights {
                    for i in 0..colors.len() {
                        colors[i] = rig::weight_color(&j[i], &w[i]);
                    }
                }
                rig::skin(&m.positions, &m.normals, &j, &w, sm)
            }
            _ if follow.is_some() => {
                let (f, sm) = follow.unwrap();
                let (j, w) = f.remap(&source);
                if weights {
                    for i in 0..colors.len() {
                        colors[i] = rig::weight_color(&j[i], &w[i]);
                    }
                }
                let nm = f.to_parent.inverse().transpose();
                let p: Vec<[f32; 3]> = m.positions.iter().map(|p| f.to_parent.transform_point3((*p).into()).to_array()).collect();
                let n: Vec<[f32; 3]> =
                    m.normals.iter().map(|n| nm.transform_vector3((*n).into()).normalize_or_zero().to_array()).collect();
                rig::skin(&p, &n, &j, &w, sm)
            }
            _ => (m.positions.iter().map(|p| Vec3::from(*p)).collect(), m.normals.iter().map(|n| Vec3::from(*n)).collect()),
        };
        if let (true, Some((rest, posed))) = (shown, part_box.as_mut()) {
            // The vertices that sit in the part's box at rest, wherever the pose put them.
            let to_rest = match follow {
                Some((f, _)) => draw * f.to_parent,
                None => world,
            };
            for i in 0..pos.len() {
                let r = to_rest.transform_point3(Vec3::from(m.positions[i]));
                if (r.cmpge(rest.min) & r.cmple(rest.max)).all() {
                    **posed = posed.union(&bounds::Aabb::from_points([draw.transform_point3(pos[i])]));
                }
            }
        }
        if shown {
            for i in 0..pos.len() {
                wm.positions.push(draw.transform_point3(pos[i]));
                wm.normals.push(normal_m.transform_vector3(nrm[i]).normalize_or_zero());
                wm.colors.push(colors[i]);
                wm.glow.push(if weights { Vec3::ZERO } else { mats.list[m.materials[i] as usize].glow() });
                wm.alpha.push(if weights { 1.0 } else { mats.list[m.materials[i] as usize].opacity });
                wm.metallic.push(if weights { 0.0 } else { mats.list[m.materials[i] as usize].metallic });
                wm.roughness.push(if weights { 0.6 } else { mats.list[m.materials[i] as usize].roughness });
            }
            wm.indices.extend(m.indices.iter().map(|i| i + base));
            for t in m.indices.chunks_exact(3) {
                let o = if weights { material::Optics::default() } else { mats.list[m.materials[t[0] as usize] as usize].optics };
                let k = wm.optics_index(o);
                wm.tri_optics.push(k);
            }
            if let Some(st) = o.strands.as_ref().filter(|s| s.count() > 0) {
                wm.strands.push(render::StrandSet::placed(st, world, mats));
            }
        }
        for c in &o.children {
            // An attached child follows its bone's pose.
            let follow = match (&c.attach, &o.rig, &skin_mats) {
                (Some(b), Some(r), Some(sm)) => r.follow_matrix(sm, b, c.aim.as_ref()).unwrap_or(Mat4::IDENTITY),
                _ => Mat4::IDENTITY,
            };
            let start = wm.colors.len();
            let pb = part_box.as_mut().map(|(r, p)| (*r, &mut **p));
            add(c, world * follow, pose, weights, wm, skin_mats.as_deref(), focus, shown, mats, pb, zoom_obj, hits);
            // In the weights view, an attached object shows its bone's color.
            if let (true, Some(b), Some(r)) = (weights, &c.attach, &o.rig) {
                // (Its own children follow the same bone, so they take the color too.)
                if let Some(i) = r.bone_index(b) {
                    wm.colors[start..].iter_mut().for_each(|col| *col = rig::bone_color(i));
                }
            }
        }
        if hit {
            hits.push((first, wm.positions.len()));
        }
    }
    let mut posed_box = bounds::Aabb::EMPTY;
    let posed_part = frame.filter(|_| opts.pose.is_some() && named_part);
    // A zoomed object (not a point or box) is framed where the pose moved it too.
    let zoom_obj = opts.part.as_deref().filter(|z| opts.pose.is_some() && !named_part && !z.contains(','));
    let mut hits = Vec::new();
    for o in built {
        let pb = posed_part.as_ref().map(|r| (r, &mut posed_box));
        add(o, Mat4::IDENTITY, opts.pose.as_deref(), opts.source == render::Source::Weights, &mut wm, None, focus, false, mats, pb, zoom_obj, &mut hits);
    }
    if zoom_obj.is_some() {
        for &(a, b) in &hits {
            posed_box = posed_box.union(&bounds::Aabb::from_points(wm.positions[a..b].iter().copied()));
        }
    }
    // A posed part or object is framed where the pose moved it.
    let frame = if (posed_part.is_some() || zoom_obj.is_some()) && !posed_box.is_empty() { Some(posed_box) } else { frame };
    wm.trim_optics();
    // With one skeleton in view, the bone names alone say enough.
    let owner = |n: &str| n.split('/').next().unwrap_or("").to_string();
    if let Some((first, _)) = wm.legend.first() {
        let first = owner(first);
        if wm.legend.iter().all(|(n, _)| owner(n) == first) {
            wm.legend.iter_mut().for_each(|(n, _)| *n = n[first.len() + 1..].to_string());
        }
    }
    (wm, frame)
}

/// How each material looks in field previews, and the pictures on `world`.
fn field_looks(mats: &Materials, show: Option<String>, world: &sdf::Sdf) -> render::Looks {
    render::Looks {
        glow: mats.list.iter().map(|m| m.glow()).collect(),
        opacity: mats.list.iter().map(|m| m.opacity).collect(),
        metallic: mats.list.iter().map(|m| m.metallic).collect(),
        roughness: mats.list.iter().map(|m| m.roughness).collect(),
        patterns: mats.list.iter().map(|m| m.pattern.clone()).collect(),
        weather: mats.list.iter().map(|m| (m.wear.clone(), m.dirt.clone())).collect(),
        layers: mats.list.iter().map(|m| m.layers.clone()).collect(),
        optics: mats.list.iter().map(|m| m.optics).collect(),
        show,
        pictures: picture::Pictures::collect([(Mat4::IDENTITY, world)]).map(std::sync::Arc::new),
        strands: Vec::new(),
    }
}

/// The strands of the shown objects (all, or `focus` and what is in it),
/// placed in the world, for the field preview (which makes no meshes).
fn world_strands(scene: &Scene, mats: &Materials, focus: Option<&str>) -> Result<Vec<render::StrandSet>> {
    let mut out = Vec::new();
    for o in &scene.objects {
        walk_strands(scene, mats, o, "", Mat4::IDENTITY, focus, false, &mut out)?;
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn walk_strands(scene: &Scene, mats: &Materials, o: &ir::Object, parent: &str, above: Mat4, focus: Option<&str>, shown: bool, out: &mut Vec<render::StrandSet>) -> Result<()> {
    let path = object_path(parent, &o.name);
    let shown = shown || focus.is_none_or(|f| focus_matches(f, &o.name, &path));
    let world = above * transform_matrix(&o.transform);
    if let (Some(def), true) = (&o.strands, shown) {
        let own = sdf::object_material(o, mats, &path)?;
        let st = strands::make(def, scene, mats, own, &path)?;
        if st.count() > 0 {
            out.push(render::StrandSet::placed(&st, world, mats));
        }
    }
    o.children.iter().try_for_each(|c| walk_strands(scene, mats, c, &path, world, focus, shown, out))
}

/// Whether an object or anything in it grows strands.
fn has_strands(o: &ir::Object) -> bool {
    o.strands.is_some() || o.children.iter().any(has_strands)
}

/// The box around the strands of the shown objects (all, or `focus` and what
/// is in it), in the world. Empty when none grow strands (then nothing is made).
fn strands_box(scene: &Scene, mats: &Materials, focus: Option<&str>) -> Result<bounds::Aabb> {
    if !scene.objects.iter().any(has_strands) {
        return Ok(bounds::Aabb::EMPTY);
    }
    Ok(world_strands(scene, mats, focus)?.iter().fold(bounds::Aabb::EMPTY, |b, s| b.union(&bounds::Aabb::from_points(s.points.iter().copied()))))
}

/// The box around the strands of one object and what is in it (placed under
/// `above`), in the world.
fn object_strands_box(scene: &Scene, mats: &Materials, o: &ir::Object, parent: &str, above: Mat4) -> Result<bounds::Aabb> {
    if !has_strands(o) {
        return Ok(bounds::Aabb::EMPTY);
    }
    let mut sets = Vec::new();
    walk_strands(scene, mats, o, parent, above, None, true, &mut sets)?;
    Ok(sets.iter().fold(bounds::Aabb::EMPTY, |b, s| b.union(&bounds::Aabb::from_points(s.points.iter().copied()))))
}

/// A clearly different flat color for each number (golden-angle hues).
fn id_color(i: usize) -> [u8; 3] {
    let h = (i as f32 * 0.618_034 + 0.08).fract() * 6.0;
    let (s, v) = (0.65, 0.95);
    let f = h.fract();
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match h as u32 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [r, g, b].map(|c| (c * 255.0).round() as u8)
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// The file name a view's guide pictures start with: its `--views` spelling,
/// with `_` for `:` (which file names cannot hold everywhere).
pub fn guide_name(v: View) -> String {
    v.spec().replace(':', "_")
}

/// Guide pictures for painting the model with an image tool, made with the
/// same cameras as `render` (the whole scene in view). Per view (`front`,
/// `30_15_35`, ...): `<view>.shaded.png` (the preview), `<view>.color.png` (the
/// surface's own colors, no light; transparent background),
/// `<view>.normal.png` (which way each pixel faces, in the camera's frame),
/// `<view>.depth.png` (near white, far black), `<view>.material.png` and
/// `<view>.object.png` (a flat color per material and per object); and
/// `cameras.json` with each camera exactly (and the mask colors). Pictures
/// painted from these views and saved as `<view>.png` go back on the model with
/// `fromViews`. Returns (file name, bytes) pairs.
pub fn guides(scene: &Scene, views: &[View], size: u32) -> Result<Vec<(String, Vec<u8>)>> {
    use serde_json::json;
    if views.is_empty() {
        return Err(Error("no views requested".into()));
    }
    let mats = Materials::from_scene(scene)?;
    let world = sdf::compile_world(scene, &mats, None)?;
    let looks = field_looks(&mats, None, &world);
    let objects: Vec<(String, tape::Tape)> =
        sdf::compile_objects_world(scene, &mats)?.into_iter().filter(|(_, s)| !bounds::bounds(s).is_empty()).map(|(p, s)| (p, tape::Tape::compile(&s))).collect();
    let n = size.clamp(32, 4096) as usize;
    let mut files = Vec::new();
    let mut cams = Vec::new();
    let mut names = std::collections::HashSet::new();
    for &view in views {
        let name = guide_name(view);
        if !names.insert(name.clone()) {
            continue;
        }
        let opts = RenderOptions { size: n as u32, views: vec![view], labels: false, bloom: false, ..RenderOptions::default() };
        let shaded = render::render_png(&world, &opts, &looks, None)?;
        let (cam, px) = render::guide_tile(&world, &looks, view, n)?;
        let (near, far) = px.iter().flatten().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), p| (a.min(p.depth), b.max(p.depth)));
        // Which object each pixel shows: the one whose own surface is nearest,
        // a hair inside the hit.
        let rows: Vec<usize> = (0..n).collect();
        let owner: Vec<Option<usize>> = par::par_map(&rows, |&y| {
            let mut evs: Vec<tape::Evaluator> = objects.iter().map(|(_, t)| tape::Evaluator::new(t)).collect();
            (0..n)
                .map(|x| {
                    let p = px[y * n + x]?;
                    let q = p.point - p.normal * (far - near).abs().max(1e-6) * 1e-4;
                    evs.iter_mut().enumerate().map(|(i, e)| (i, e.eval(q))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0)
                })
                .collect::<Vec<_>>()
        })
        .into_iter()
        .flatten()
        .collect();
        let (mut color, mut alpha, mut normal, mut depth, mut mat, mut obj) =
            (vec![255u8; n * n * 3], vec![0u8; n * n], vec![0u8; n * n * 3], vec![0u8; n * n * 3], vec![0u8; n * n * 3], vec![0u8; n * n * 3]);
        let srgb = |v: f32| (color::linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8;
        let unit = |v: f32| ((v * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
        for (i, p) in px.iter().enumerate() {
            let Some(p) = p else { continue };
            color[i * 3..i * 3 + 3].copy_from_slice(&[srgb(p.albedo.x), srgb(p.albedo.y), srgb(p.albedo.z)]);
            alpha[i] = 255;
            let nc = [p.normal.dot(cam.right), p.normal.dot(cam.up), -p.normal.dot(cam.direction)];
            normal[i * 3..i * 3 + 3].copy_from_slice(&nc.map(unit));
            // Near is white, far dark (never black: that is the background).
            let d = if far > near { (far - p.depth) / (far - near) } else { 1.0 };
            depth[i * 3..i * 3 + 3].fill((24.0 + d * 231.0).round() as u8);
            mat[i * 3..i * 3 + 3].copy_from_slice(&id_color(p.material as usize));
            if let Some(o) = owner[i] {
                obj[i * 3..i * 3 + 3].copy_from_slice(&id_color(o));
            }
        }
        let side = n as u32;
        files.push((format!("{name}.shaded.png"), shaded));
        files.push((format!("{name}.color.png"), bake::png_rgba(&color, &alpha, side)));
        files.push((format!("{name}.normal.png"), bake::png_rgb(&normal, side)));
        files.push((format!("{name}.depth.png"), bake::png_rgb(&depth, side)));
        files.push((format!("{name}.material.png"), bake::png_rgb(&mat, side)));
        files.push((format!("{name}.object.png"), bake::png_rgb(&obj, side)));
        let r = |v: Vec3| v.to_array().map(|x| (x as f64 * 1e6).round() / 1e6);
        let mut c = json!({
            "view": name,
            "spec": view.spec(),
            "position": r(cam.position),
            "direction": r(cam.direction),
            "up": r(cam.up),
            "right": r(cam.right),
            "fov": (cam.fov as f64 * 1e4).round() / 1e4,
            "pixels": [n, n],
            "depth": { "near": near.is_finite().then_some(near), "far": far.is_finite().then_some(far) },
        });
        if cam.fov == 0.0 {
            c["width"] = json!((cam.width as f64 * 1e6).round() / 1e6);
        }
        cams.push(c);
    }
    let used: std::collections::BTreeSet<u32> = mats.list.iter().enumerate().map(|(i, _)| i as u32).collect();
    let doc = json!({
        "about": "Guide pictures from codeto3d guides. Per view: <view>.shaded.png (preview), <view>.color.png (surface colors without light, transparent background), <view>.normal.png (facing in camera space: red right, green up, blue toward the camera), <view>.depth.png (near white, far dark, background black; depth.near/far in meters along the view direction), <view>.material.png and <view>.object.png (flat colors, see materials and objects). Pixel (x, y) of an n x n picture: u = (x + 0.5) / n * 2 - 1, v = 1 - (y + 0.5) / n * 2; with fov 0 the ray starts at position + right * u * width / 2 + up * v * width / 2 and goes along direction; otherwise it starts at position and goes along direction + (right * u + up * v) * tan(fov / 2). Put pictures painted from these views next to this file as <view>.png and use fromViews(folder) to lay them back on the model.",
        "cameras": cams,
        "materials": used.iter().map(|&i| json!({ "name": mats.list[i as usize].name, "color": hex(id_color(i as usize)) })).collect::<Vec<_>>(),
        "objects": objects.iter().enumerate().map(|(i, (p, _))| json!({ "path": p, "color": hex(id_color(i)) })).collect::<Vec<_>>(),
    });
    files.push(("cameras.json".into(), serde_json::to_vec_pretty(&doc).map_err(|e| Error(e.to_string()))?));
    Ok(files)
}

pub fn inspect_json(scene: &Scene) -> Result<String> {
    inspect_json_of(scene, None)
}

/// `inspect_json`, with `focus` only for that object (a name or path) and its
/// children: a big scene's one part is checked without meshing the rest.
pub fn inspect_json_of(scene: &Scene, focus: Option<&str>) -> Result<String> {
    let times = std::env::var_os("CODETO3D_TIMES").is_some();
    let watch = Watch::start();
    let mats = Materials::from_scene(scene)?;
    let built = build_some(scene, &mats, focus, false)?;
    if let (Some(f), true) = (focus, built.is_empty()) {
        return Err(Error(format!("inspect --object {f:?}: no object has that name or path")));
    }
    if times {
        eprintln!("inspect: objects made or loaded in {:.2} s", watch.secs());
    }
    let watch = Watch::start();
    let mut r = inspect::report(&built, &mats);
    if times {
        eprintln!("inspect: report in {:.2} s", watch.secs());
    }
    if let Some(f) = focus {
        only_focus_sizes(&mut r, f);
    }
    {
        let watch = Watch::start();
        flush_faces_warnings(&built, &mut r);
        if times {
            eprintln!("inspect: faces lying on other objects' in {:.2} s", watch.secs());
        }
    }
    if let Some(setting) = texture_size(scene, &mats) {
        let watch = Watch::start();
        texture_detail(scene, &built, &mats, setting, &mut r);
        if times {
            eprintln!("inspect: texture detail in {:.2} s", watch.secs());
        }
    }
    // With `focus`, what placing said about it (and its parents and children):
    // the same whether the rest was placed or left out (see `parse_scene_for`).
    let placed: Vec<&String> = match focus {
        None => scene.placed.iter().collect(),
        Some(f) => {
            let mut entries = Vec::new();
            place::flatten(&scene.objects, "", &mut Vec::new(), &mut entries);
            let asked: Vec<&str> = entries.iter().filter(|e| focus_matches(f, &place::get(&scene.objects, &e.chain).name, &e.path)).map(|e| e.path.as_str()).collect();
            scene
                .placed
                .iter()
                .filter(|n| n.split_once(": ").is_some_and(|(p, _)| asked.iter().any(|a| place::within(p, a) || place::within(a, p))))
                .collect()
        }
    };
    if !placed.is_empty() {
        r["placed"] = serde_json::json!(placed);
    }
    // The mesh files shapes were made from (meshShape).
    let sources = mesh_file_reports(scene, &mats)?;
    if !sources.is_empty() {
        r["meshFiles"] = serde_json::json!(sources);
    }
    // Soft push and pull (warp): each warp's brushes, how much it stretches
    // the field, and whether a brush folds space over.
    let warps = warp_reports(&built);
    if !warps.is_empty() {
        r["warps"] = serde_json::json!(warps);
    }
    let watch = Watch::start();
    buried_warnings(scene, &built, &mut r);
    if times {
        eprintln!("inspect: buried check in {:.2} s", watch.secs());
    }
    inspect::group_repeated(&mut r);
    Ok(serde_json::to_string_pretty(&r).unwrap())
}

/// `inspect`'s report on each warp in the objects' shapes (each object's
/// own, with its path).
fn warp_reports(built: &[BuiltObject]) -> Vec<serde_json::Value> {
    fn find(s: &sdf::Sdf, out: &mut Vec<serde_json::Value>, path: &str) {
        use sdf::Sdf;
        match s {
            Sdf::Warp { warp, child } => {
                let mut r = warp.report();
                r["object"] = serde_json::json!(path);
                out.push(r);
                find(child, out, path);
            }
            Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().for_each(|c| find(c, out, path)),
            Sdf::Subtract { base, cut, .. } => {
                find(base, out, path);
                find(cut, out, path);
            }
            Sdf::Paint { base, region, .. } => {
                find(base, out, path);
                find(region, out, path);
            }
            other => {
                if let Some(c) = bounds::single_child(other) {
                    find(c, out, path);
                }
            }
        }
    }
    fn all(objs: &[BuiltObject], out: &mut Vec<serde_json::Value>) {
        for o in objs {
            find(&o.shape, out, &o.path);
            all(&o.children, out);
        }
    }
    let mut out = Vec::new();
    all(built, &mut out);
    out
}

/// `inspect`'s report on each mesh file a `meshShape` reads (each node asked
/// for once), loaded here too when every object was kept from before.
fn mesh_file_reports(scene: &Scene, mats: &Materials) -> Result<Vec<serde_json::Value>> {
    use serde_json::Value;
    if scene.meshes.is_empty() {
        return Ok(Vec::new());
    }
    fn find(v: &Value, out: &mut Vec<(String, Option<String>)>) {
        match v {
            Value::Object(m) => {
                if m.get("op").and_then(Value::as_str) == Some("meshShape") {
                    if let Some(f) = m.get("file").and_then(Value::as_str) {
                        let key = (f.to_string(), m.get("node").and_then(Value::as_str).map(str::to_string));
                        if !out.contains(&key) {
                            out.push(key);
                        }
                    }
                }
                m.values().for_each(|c| find(c, out));
            }
            Value::Array(a) => a.iter().for_each(|c| find(c, out)),
            _ => {}
        }
    }
    let mut bare = scene.clone();
    bare.meshes.clear();
    let mut used = Vec::new();
    find(&serde_json::to_value(&bare).unwrap_or_default(), &mut used);
    let mut out = Vec::new();
    for (f, node) in used {
        let Some(fb) = mats.meshes.get(&f) else { continue };
        out.push(source::load(&f, &fb.name, &fb.bytes, node.as_deref())?.report());
    }
    Ok(out)
}

/// Objects that `place` steps put where another object covers them (a jug
/// onTop a mantel shelf that the chimney's stones cover): each gets a warning
/// naming the object it is buried in. Kept cheap: at most 256 points of the
/// object's own mesh, asked only of the objects whose boxes they are in.
fn buried_warnings(scene: &Scene, built: &[BuiltObject], r: &mut serde_json::Value) {
    if scene.moved.is_empty() {
        return;
    }
    let mut placed = Vec::new();
    bake::place_all(built, Mat4::IDENTITY, &mut placed);
    fn all<'a>(objs: &'a [BuiltObject], out: &mut std::collections::HashMap<&'a str, &'a BuiltObject>) {
        for o in objs {
            out.insert(o.path.as_str(), o);
            all(&o.children, out);
        }
    }
    let mut by_path = std::collections::HashMap::new();
    all(built, &mut by_path);
    // Itself, a group it is in, or one of its own parts.
    let related = |a: &str, b: &str| a == b || a.strip_prefix(b).is_some_and(|r| r.starts_with('/')) || b.strip_prefix(a).is_some_and(|r| r.starts_with('/'));
    let mut moved: Vec<&String> = scene.moved.iter().collect();
    moved.sort();
    moved.dedup();
    let mut found: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for path in moved {
        let (Some(me), Some(obj)) = (placed.iter().find(|p| &p.path == path), by_path.get(path.as_str())) else { continue };
        let n = obj.mesh.positions.len();
        if me.bounds.is_empty() || n == 0 {
            continue;
        }
        let pts: Vec<Vec3> = obj.mesh.positions.iter().step_by(n.div_ceil(256)).map(|&p| me.world.transform_point3(p.into())).collect();
        // Deeper than a couple of cells: not just resting on it.
        let scale = me.world.to_scale_rotation_translation().0.abs().max_element();
        let depth = (obj.voxel_size * scale * 2.0).max(0.002);
        let mut worst: Option<(&str, f32)> = None;
        for o in &placed {
            if related(&o.path, path) || o.bounds.is_empty() || o.bounds.intersect(&me.bounds).is_empty() {
                continue;
            }
            let (s, _, _) = o.world.to_scale_rotation_translation();
            let (inv, s_min) = (o.world.inverse(), s.abs().min_element());
            // A distance in its own space times its smallest scale is never
            // deeper than the true one.
            let inside = pts.iter().filter(|&&p| p.cmpge(o.bounds.min).all() && p.cmple(o.bounds.max).all() && o.shape.dist(inv.transform_point3(p)) * s_min < -depth).count();
            let share = inside as f32 / pts.len() as f32;
            if share >= 0.25 && worst.is_none_or(|w| share > w.1) {
                worst = Some((&o.path, share));
            }
        }
        if let Some((other, share)) = worst {
            found.insert(
                path.clone(),
                format!(
                    "buried: placing put it where {other} covers it ({:.0}% of its surface is inside {other}); move it out of {other}, or place it on {other} instead",
                    share * 100.0
                ),
            );
        }
    }
    if found.is_empty() {
        return;
    }
    for o in r["objects"].as_array_mut().into_iter().flatten() {
        let Some(w) = o["path"].as_str().and_then(|p| found.get(p)).cloned() else { continue };
        match o["warnings"].as_array_mut() {
            Some(ws) => ws.push(serde_json::json!(w)),
            None => o["warnings"] = serde_json::json!([w]),
        }
    }
}

/// With `inspect --object`, a group the asked object is in holds only that one
/// (the rest is not made): its size says nothing ("a bike 32.9 cm long" for a
/// bike group holding only its frame). Its size check is left out.
fn only_focus_sizes(r: &mut serde_json::Value, focus: &str) {
    let Some(list) = r["objects"].as_array_mut() else { return };
    for o in list {
        let path = o["path"].as_str().unwrap_or_default().to_string();
        // Itself or a group around it is the asked object: made whole.
        let mut whole = false;
        let mut at = String::new();
        for name in path.split('/') {
            at = object_path(&at, name);
            whole |= focus_matches(focus, name, &at);
        }
        if whole {
            continue;
        }
        if let Some(m) = o.as_object_mut() {
            m.remove("realSize");
        }
        if let Some(ws) = o["warnings"].as_array_mut() {
            ws.retain(|w| !w.as_str().is_some_and(|w| w.starts_with("size: ")));
        }
    }
}

/// Faces of one object lying on another's, facing the same way (see
/// `coplanar`): a warning on the object read.
fn flush_faces_warnings(built: &[BuiltObject], r: &mut serde_json::Value) {
    for f in coplanar::flush_faces(built) {
        let Some(entry) = r["objects"].as_array_mut().and_then(|l| l.iter_mut().find(|e| e["path"] == f.path.as_str())) else { continue };
        let area = if f.area < 0.01 { format!("{:.0} cm2", f.area * 1e4) } else { format!("{:.2} m2", f.area) };
        let w = format!(
            "faces in the same place as {:?}'s (about {area}, around [{:.3}, {:.3}, {:.3}]), facing the same way: in a viewer the two flicker and speckle through each other (z-fighting). Move one a little in front (a millimeter or two) or sink it in, or cut the other one there",
            f.other, f.at.x, f.at.y, f.at.z
        );
        if let Some(list) = entry["warnings"].as_array_mut() {
            list.push(serde_json::Value::from(w));
        }
    }
}

/// With textures on, paint, patterns and stickers live in each object's baked
/// pictures: says how big one picture pixel is on the surface, and warns about
/// what is too fine for it (a number painted on a 13 m engine came out blobs).
fn texture_detail(scene: &Scene, built: &[BuiltObject], mats: &Materials, setting: Option<u32>, r: &mut serde_json::Value) {
    fn walk<'a>(o: &'a BuiltObject, out: &mut Vec<&'a BuiltObject>) {
        out.push(o);
        o.children.iter().for_each(|c| walk(c, out));
    }
    let mut all = Vec::new();
    built.iter().for_each(|o| walk(o, &mut all));
    let ir_of = |path: &str| -> Option<&ir::Object> {
        let mut objs = &scene.objects;
        let mut found = None;
        for name in path.split('/') {
            let o = objs.iter().find(|o| o.name == name)?;
            objs = &o.children;
            found = Some(o);
        }
        found
    };
    let fmt = |m: f32| if m < 0.01 { format!("{:.1} mm", m * 1000.0) } else { format!("{:.1} cm", m * 100.0) };
    for obj in all {
        if obj.mesh.indices.is_empty() || !obj.textured {
            continue;
        }
        // (The shaded mesh, which the pictures are made on, only splits
        // vertices: the same triangles and area as the mesh.)
        let shaded = &obj.mesh;
        let texels = bake::texel_plan(shaded, &obj.field, mats, obj.texel_cell, obj.sticker_cell, obj.texture_size.or(setting), 1024);
        let size = texels.size;
        // A pixel on plain parts, and on those with detail (paint borders,
        // patterns, stickers), which get more of the picture.
        let (plain_pixel, pixel) = (texels.plain_pixel, texels.fine_pixel);
        let Some(entry) = r["objects"].as_array_mut().and_then(|l| l.iter_mut().find(|e| e["path"] == obj.path.as_str())) else { continue };
        entry["texturePixel"] = serde_json::json!(fmt(plain_pixel));
        // Where paint borders, stickers and lettering are (their own share).
        if pixel < plain_pixel * 0.9 {
            entry["texturePixelDetail"] = serde_json::json!(fmt(pixel));
        }
        entry["textureSize"] = serde_json::json!(size);
        let mut warn = Vec::new();
        let used: std::collections::BTreeSet<u32> = obj.mesh.triangle_materials().into_iter().collect();
        for &mi in &used {
            let m = &mats.list[mi as usize];
            if let Some(p) = &m.pattern {
                if p.scale < pixel * 2.0 {
                    warn.push(format!(
                        "material {:?}: its pattern ({}) is only {:.1} texture pixels across ({} each on this object, {size} pixels; under 2 it fades to flat color in the export). Set .textureSize({}) on the object, or a bigger pattern scale",
                        m.name,
                        fmt(p.scale),
                        p.scale / pixel,
                        fmt(pixel),
                        bigger(size, pixel, p.scale / 3.0)
                    ));
                }
            }
        }
        // Stickers: the drawing's smaller side, in pixels; lettering painted
        // on: its letters' height.
        if let Some(shape) = ir_of(&obj.path).and_then(|o| o.shape.as_ref()) {
            let v = serde_json::to_value(shape).unwrap_or_default();
            let mut stickers = Vec::new();
            find_stickers(&v, &mut stickers);
            let mut painted = Vec::new();
            find_paint_detail(&v, false, 1.0, &mut painted);
            let letters = painted.iter().filter(|d| d.what == "lettering").map(|d| d.size).fold(f32::INFINITY, f32::min);
            let small = [("a sticker", stickers.iter().copied().fold(f32::INFINITY, f32::min), 24.0), ("lettering", letters, 12.0)];
            for (what, side, least) in small {
                if !side.is_finite() || side >= pixel * least {
                    continue;
                }
                let need = bigger(size, pixel, side / least);
                // Past 4096 pixels a picture is slow and heavy for a small
                // thing (a 4 mm sign told to take 8192 pixels): bigger
                // drawing first.
                let fix = if need > 4096 {
                    format!("Make it bigger (about {} tall keeps it sharp at this size), or make the painted part an object of its own", fmt(pixel * least))
                } else {
                    format!("Set .textureSize({need}) on the object, or make the painted part an object of its own")
                };
                warn.push(format!(
                    "{what} {} tall is only {:.0} texture pixels tall ({} each on this object, {size} pixels): its lines and letters blur in the export. {fix}",
                    fmt(side),
                    side / pixel,
                    fmt(pixel),
                ));
            }
        }
        if !warn.is_empty() {
            if let Some(list) = entry["warnings"].as_array_mut() {
                list.extend(warn.into_iter().map(serde_json::Value::from));
            }
        }
    }
}

/// The picture size (a power of two, at most 8192) for pixels of `want`.
fn bigger(size: u32, pixel: f32, want: f32) -> u32 {
    let need = size as f32 * pixel / want.max(1e-9);
    (need.log2().ceil().exp2() as u32).clamp(size * 2, 8192)
}

/// Fine painted detail: what it is, how big, and the texture cell it wants
/// (a picture pixel is half a cell).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PaintDetail {
    pub what: &'static str,
    pub size: f32,
    pub cell: f32,
}

/// The finest detail of each drawing painted on with `paint` (as a slab,
/// `drawing.shape(depth)`, not a sticker) in `v` (IR as JSON): lettering by
/// its letters' height (about 48 pixels each), lines by their width (about
/// 3 pixels across) and filled shapes by their smaller side (about 24
/// pixels). 3 mm labels on stop knobs were baked with 2.6 mm pixels: the
/// whole scene's cell, as if they were plain wood.
pub(crate) fn find_paint_detail(v: &serde_json::Value, painted: bool, scale: f32, out: &mut Vec<PaintDetail>) {
    match v {
        serde_json::Value::Object(m) => {
            let op = m.get("op").and_then(|o| o.as_str());
            if op == Some("paint") {
                if let Some(c) = m.get("child") {
                    find_paint_detail(c, painted, scale, out);
                }
                if let Some(r) = m.get("region") {
                    find_paint_detail(r, true, scale, out);
                }
                return;
            }
            let mut scale = scale;
            if op == Some("transform") {
                if let Some(s) = m.get("scale").and_then(|s| s.as_array()) {
                    let k = s.iter().filter_map(|x| x.as_f64()).map(|x| x.abs() as f32).fold(f32::INFINITY, f32::min);
                    if k.is_finite() && k > 0.0 {
                        scale *= k;
                    }
                }
            }
            if op == Some("drawing") && painted {
                let mut push = |what: &'static str, size: f32, per: f32| {
                    let size = size * scale;
                    if size.is_finite() && size > 0.0 {
                        out.push(PaintDetail { what, size, cell: size / per });
                    }
                };
                for line in m.get("lines").and_then(|l| l.as_array()).into_iter().flatten() {
                    let r = line.as_array().into_iter().flatten().filter_map(|p| p[2].as_f64()).map(|r| r.abs() as f32).fold(0.0f32, f32::max);
                    // Width over 1.5: a cell is two pixels, three across.
                    push("line", 2.0 * r, 1.5);
                }
                let ring_side = |ring: &serde_json::Value| -> Option<f32> {
                    let mut b = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
                    for p in ring.as_array().into_iter().flatten() {
                        if let (Some(x), Some(y)) = (p[0].as_f64(), p[1].as_f64()) {
                            let p = Vec2::new(x as f32, y as f32);
                            b = (b.0.min(p), b.1.max(p));
                        }
                    }
                    let s = b.1 - b.0;
                    (s.x.is_finite() && s.y.is_finite()).then_some(s.x.min(s.y))
                };
                for fill in m.get("fills").and_then(|l| l.as_array()).into_iter().flatten() {
                    // The fill's first ring is its outline (later ones its holes).
                    if let Some(side) = fill.as_array().and_then(|r| r.first()).and_then(ring_side) {
                        push("shape", side, 12.0);
                    }
                }
                // Letters: each glyph's extent where it is placed; the tallest
                // letter of each size of type is the lettering's height (a
                // full stop is not).
                let glyphs = m.get("glyphs").and_then(|g| g.as_array());
                let extent: Vec<f32> = glyphs
                    .into_iter()
                    .flatten()
                    .map(|g| {
                        let mut b = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
                        for ring in g.as_array().into_iter().flatten() {
                            for p in ring.as_array().into_iter().flatten() {
                                if let (Some(x), Some(y)) = (p[0].as_f64(), p[1].as_f64()) {
                                    let p = Vec2::new(x as f32, y as f32);
                                    b = (b.0.min(p), b.1.max(p));
                                }
                            }
                        }
                        let s = b.1 - b.0;
                        if s.x.is_finite() && s.y.is_finite() { s.max_element() } else { 0.0 }
                    })
                    .collect();
                let mut sizes: Vec<(f32, f32)> = Vec::new();
                for pl in m.get("placed").and_then(|l| l.as_array()).into_iter().flatten() {
                    let (Some(g), Some(t)) = (pl[0].as_u64(), pl[1].as_array()) else { continue };
                    let t: Vec<f32> = t.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect();
                    if t.len() != 6 {
                        continue;
                    }
                    let k = (t[0] * t[3] - t[1] * t[2]).abs().sqrt();
                    let e = extent.get(g as usize).copied().unwrap_or(0.0) * k;
                    match sizes.iter_mut().find(|(s, _)| (s - k).abs() <= 1e-3 * k) {
                        Some(entry) => entry.1 = entry.1.max(e),
                        None => sizes.push((k, e)),
                    }
                }
                for (_, e) in sizes {
                    push("lettering", e, 24.0);
                }
                return;
            }
            m.values().for_each(|c| find_paint_detail(c, painted, scale, out));
        }
        serde_json::Value::Array(a) => a.iter().for_each(|c| find_paint_detail(c, painted, scale, out)),
        _ => {}
    }
}

/// The smaller side of each sticker's drawing in `v` (IR as JSON).
fn find_stickers(v: &serde_json::Value, out: &mut Vec<f32>) {
    match v {
        serde_json::Value::Object(m) => {
            if m.get("op").and_then(|o| o.as_str()) == Some("sticker") {
                let mut b = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
                // A line's points are [x, y, radius]: a dot is one point with its
                // radius, so the stroke's own width counts.
                let mut add = |x: &serde_json::Value, y: &serde_json::Value, r: f32| {
                    if let (Some(x), Some(y)) = (x.as_f64(), y.as_f64()) {
                        let p = Vec2::new(x as f32, y as f32);
                        b = (b.0.min(p - r), b.1.max(p + r));
                    }
                };
                for line in m.get("lines").and_then(|l| l.as_array()).into_iter().flatten() {
                    for p in line.as_array().into_iter().flatten() {
                        add(&p[0], &p[1], p[2].as_f64().map_or(0.0, |r| r.abs() as f32));
                    }
                }
                for fill in m.get("fills").and_then(|l| l.as_array()).into_iter().flatten() {
                    for ring in fill.as_array().into_iter().flatten() {
                        for p in ring.as_array().into_iter().flatten() {
                            add(&p[0], &p[1], 0.0);
                        }
                    }
                }
                // Shared fills (a font's letters), at each place they are put.
                let glyphs = m.get("glyphs").and_then(|g| g.as_array());
                for pl in m.get("placed").and_then(|l| l.as_array()).into_iter().flatten() {
                    let (Some(g), Some(t)) = (pl[0].as_u64(), pl[1].as_array()) else { continue };
                    let t: Vec<f64> = t.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect();
                    let Some(glyph) = glyphs.and_then(|gs| gs.get(g as usize)) else { continue };
                    if t.len() != 6 {
                        continue;
                    }
                    for ring in glyph.as_array().into_iter().flatten() {
                        for p in ring.as_array().into_iter().flatten() {
                            if let (Some(x), Some(y)) = (p[0].as_f64(), p[1].as_f64()) {
                                let q = (t[0] * x + t[2] * y + t[4], t[1] * x + t[3] * y + t[5]);
                                add(&q.0.into(), &q.1.into(), 0.0);
                            }
                        }
                    }
                }
                let size = b.1 - b.0;
                if size.x.is_finite() && size.y.is_finite() {
                    out.push(size.x.min(size.y));
                }
            }
            m.values().for_each(|c| find_stickers(c, out));
        }
        serde_json::Value::Array(a) => a.iter().for_each(|c| find_stickers(c, out)),
        _ => {}
    }
}

/// The scene check as JSON: overlaps, near misses and floating objects, with a
/// `summary` of plain sentences. `tolerance`: touching distance (default half the
/// finer voxel of each pair); `near`: largest gap reported as a near miss.
pub fn check_json(scene: &Scene, tolerance: Option<f32>, near: Option<f32>) -> Result<String> {
    check_json_posed(scene, tolerance, near, None)
}

/// Like [`check_json`], in pose `pose` (default: the scene's own; "rest": none).
pub fn check_json_posed(scene: &Scene, tolerance: Option<f32>, near: Option<f32>, pose: Option<&str>) -> Result<String> {
    let mats = Materials::from_scene(scene)?;
    let posed = posed_copy(scene, &mats, pose)?;
    let mut r = check::check(posed.as_ref().unwrap_or(scene), &mats, &check::CheckOptions { tolerance, near })?;
    if let Some(p) = pose::shown_pose(scene, pose) {
        r["pose"] = serde_json::json!(p);
        if let Some(list) = r["summary"].as_array_mut() {
            list.insert(0, serde_json::json!(format!("Checked in pose {p:?} (skinned objects as pieces moved the way their skin weights move them, near enough).")));
        }
    }
    Ok(serde_json::to_string_pretty(&r).unwrap())
}

/// The scene in the pose a command shows (`asked`, else the scene's own), or
/// None at rest.
fn posed_copy(scene: &Scene, mats: &Materials, asked: Option<&str>) -> Result<Option<Scene>> {
    let Some(p) = pose::shown_pose(scene, asked) else { return Ok(None) };
    check_pose(scene, &p)?;
    let mut s = scene.clone();
    pose::pose_scene(&mut s, mats, &p)?;
    Ok(Some(s))
}

/// Answers spatial questions about a scene. `query` is a JSON list (or one) of:
/// `{"between": ["a", "b"]}` (gap, touch or overlap, with ways apart),
/// `{"ray": {"from": [x,y,z], "dir": [x,y,z], "only"?: [names], "ignore"?: [names]}}`,
/// `{"closest": {"to": "a", "point": [x,y,z]}}`,
/// `{"slide": {"move": "a", "onto": "b", "dir": [x,y,z]}}` (how far until it touches).
/// Names are object paths or names, or parts as "object#part". Each may set
/// `"tolerance"`. Returns a JSON list of answers, each with a `says` sentence.
/// The question's words, checked before any slow work (placing can take
/// minutes): unknown keys and two kinds in one question are mistakes.
pub fn check_query(query: &str) -> Result<()> {
    let q: serde_json::Value = serde_json::from_str(query).map_err(|e| Error(format!("invalid query: {e}")))?;
    let qs: Vec<serde_json::Value> = match q {
        serde_json::Value::Array(v) => v,
        v => vec![v],
    };
    check_query_words(&qs)
}

fn check_query_words(qs: &[serde_json::Value]) -> Result<()> {
    use serde_json::Value;
    // Unknown words are mistakes (a misplaced "only" would quietly do nothing).
    let known = |v: &Value, at: &str, keys: &[&str]| -> Result<()> {
        if let Some(m) = v.as_object() {
            if let Some(k) = m.keys().find(|k| !keys.contains(&k.as_str())) {
                return Err(Error(format!("{at}: unknown key {k:?} (use {})", keys.join(", "))));
            }
        }
        Ok(())
    };
    for q in qs {
        known(q, "query", &["between", "ray", "closest", "slide", "tolerance"])?;
        let kinds = ["between", "ray", "closest", "slide"].iter().filter(|k| q.get(**k).is_some()).count();
        if kinds > 1 {
            return Err(Error(format!("query {q}: ask one thing per question (between, ray, closest or slide); use a list for several")));
        }
        known(q.get("ray").unwrap_or(&Value::Null), "ray", &["from", "dir", "only", "ignore"])?;
        known(q.get("closest").unwrap_or(&Value::Null), "closest", &["to", "point"])?;
        known(q.get("slide").unwrap_or(&Value::Null), "slide", &["move", "onto", "dir"])?;
    }
    Ok(())
}

pub fn query_json(scene: &Scene, query: &str) -> Result<String> {
    use serde_json::{json, Value};
    let q: Value = serde_json::from_str(query).map_err(|e| Error(format!("invalid query: {e}")))?;
    let qs: Vec<Value> = match q {
        Value::Array(v) => v,
        v => vec![v],
    };
    let mats = Materials::from_scene(scene)?;
    // Asked in the scene's own pose, if it has one.
    let posed = posed_copy(scene, &mats, None)?;
    let scene = posed.as_ref().unwrap_or(scene);
    let wants_parts = query.contains('#');
    let mut world = check::World::new(scene, &mats, wants_parts)?;
    // Every name the questions use, resolved up front: groups and "path/*" become
    // bodies of their own.
    let mut names = Vec::new();
    fn collect<'a>(v: &'a Value, key: Option<&str>, out: &mut Vec<&'a str>) {
        match v {
            Value::String(s) if matches!(key, Some("between" | "only" | "ignore" | "to" | "move" | "onto")) => out.push(s),
            Value::Array(a) => a.iter().for_each(|x| collect(x, key, out)),
            Value::Object(m) => m.iter().for_each(|(k, x)| collect(x, Some(k), out)),
            _ => {}
        }
    }
    for q in &qs {
        collect(q, None, &mut names);
    }
    let base = world.bodies.len();
    for n in names {
        if world.find(n).is_err() {
            if let Some(b) = place::group_body(scene, &mats, n)? {
                world.bodies.push(b);
            } else if !n.contains('#') && place::exists(scene, n) {
                return Err(Error(format!("{n} has no shape to measure: give it a shape, or ask about its children")));
            }
        }
    }
    let world = world;
    // A group (or "name/*") and something inside it: one holds the other, so asking
    // how they meet means nothing.
    let holds = |g: usize, i: usize| {
        let root = world.bodies[g].object.trim_end_matches("/*");
        let o = &world.bodies[i].object;
        g >= base && (o == root || o.starts_with(&format!("{root}/")))
    };
    let apart = |what: &str, a: usize, b: usize| -> Result<()> {
        if holds(a, b) || holds(b, a) {
            let (g, i) = if holds(a, b) { (a, b) } else { (b, a) };
            return Err(Error(format!("{what}: {} includes {}: name two separate things", world.bodies[g].path, world.bodies[i].path)));
        }
        Ok(())
    };
    let vec3 = |v: &Value, what: &str| -> Result<Vec3> {
        let a = v.as_array().filter(|a| a.len() == 3).ok_or_else(|| Error(format!("{what} must be [x, y, z]")))?;
        let f = |i: usize| a[i].as_f64().map(|x| x as f32).ok_or_else(|| Error(format!("{what} must be numbers")));
        Ok(Vec3::new(f(0)?, f(1)?, f(2)?))
    };
    let name = |v: &Value, what: &str| -> Result<usize> {
        let s = v.as_str().ok_or_else(|| Error(format!("{what} must be an object name")))?;
        world.find(s)
    };
    check_query_words(&qs)?;
    let mut out = Vec::new();
    for q in &qs {
        let start = out.len();
        let tol_override = q.get("tolerance").and_then(|t| t.as_f64()).map(|t| check::clamp_tol(t as f32));
        let raised = q.get("tolerance").and_then(|t| t.as_f64()).is_some_and(|t| !(t as f32 >= check::MIN_TOL));
        if let Some(Some(pair)) = q.get("between").map(|v| v.as_array()) {
            if pair.len() != 2 {
                return Err(Error("between needs two names".into()));
            }
            let (a, b) = (name(&pair[0], "between")?, name(&pair[1], "between")?);
            if a == b {
                return Err(Error(format!("between: {} and itself: name two different things", world.bodies[a].path)));
            }
            apart("between", a, b)?;
            if let Some(e) = [a, b].iter().find(|&&i| world.bodies[i].bounds.is_empty()) {
                out.push(json!({ "a": world.bodies[a].path, "b": world.bodies[b].path, "relation": "empty",
                    "says": format!("{} is empty: it has no shape to measure", world.bodies[*e].path) }));
                continue;
            }
            let tol = tol_override.unwrap_or_else(|| world.tol(a, b));
            let (mut v, s) = check::relation_report(&world, a, b, tol, true);
            v["says"] = json!(s);
            out.push(v);
        } else if let Some(r) = q.get("ray") {
            let from = vec3(r.get("from").unwrap_or(&Value::Null), "ray.from")?;
            let dir = vec3(r.get("dir").unwrap_or(&Value::Null), "ray.dir")?.normalize_or_zero();
            if dir == Vec3::ZERO {
                return Err(Error("ray.dir must not be zero".into()));
            }
            let pick = |key: &str| -> Result<Option<Vec<usize>>> {
                match r.get(key).and_then(|v| v.as_array()) {
                    Some(list) => Ok(Some(list.iter().map(|n| name(n, key)).collect::<Result<Vec<_>>>()?)),
                    None => Ok(None),
                }
            };
            let only = pick("only")?;
            let ignore = pick("ignore")?.unwrap_or_default();
            let mut best: Option<(spatial::Hit, usize)> = None;
            for (i, b) in world.bodies.iter().enumerate() {
                if b.part.is_some() && only.as_ref().is_none_or(|o| !o.contains(&i)) {
                    continue;
                }
                if only.as_ref().is_some_and(|o| !o.contains(&i)) || ignore.contains(&i) {
                    continue;
                }
                let tol = tol_override.unwrap_or(check::default_tol(b.voxel));
                if let Some(h) = spatial::ray(b, from, dir, best.map_or(f32::INFINITY, |(h, _)| h.t), tol) {
                    if best.is_none_or(|(bh, _)| h.t < bh.t) {
                        best = Some((h, i));
                    }
                }
            }
            let f3 = |v: Vec3| json!([v.x, v.y, v.z]);
            out.push(match best {
                Some((h, i)) => json!({ "ray": { "from": f3(from), "dir": f3(dir) }, "hit": world.bodies[i].path, "distance": h.t,
                    "point": f3(h.point), "normal": f3(h.normal), "startsInside": h.inside,
                    "says": if h.inside { format!("the ray starts inside {}", world.bodies[i].path) } else {
                        format!("the ray hits {} after {}, at [{:.3}, {:.3}, {:.3}], on a surface facing {}", world.bodies[i].path, spatial::fmt_len(h.t),
                            h.point.x, h.point.y, h.point.z, spatial::fmt_dir(h.normal).trim_start_matches("toward ")) } }),
                None => json!({ "ray": { "from": f3(from), "dir": f3(dir) }, "hit": null, "says": "the ray hits nothing" }),
            });
        } else if let Some(c) = q.get("closest") {
            let i = name(c.get("to").unwrap_or(&Value::Null), "closest.to")?;
            let p = vec3(c.get("point").unwrap_or(&Value::Null), "closest.point")?;
            let b = &world.bodies[i];
            let tol = tol_override.unwrap_or(check::default_tol(b.voxel));
            out.push(match spatial::closest(b, p, tol) {
                Some((x, d)) => json!({ "to": b.path, "point": [p.x, p.y, p.z], "closest": [x.x, x.y, x.z], "distance": d,
                    "says": if d < 0.0 { format!("the point is inside {}, {} from its surface at [{:.3}, {:.3}, {:.3}]", b.path, spatial::fmt_len(-d), x.x, x.y, x.z) }
                        else { format!("the nearest point of {} is {} away, at [{:.3}, {:.3}, {:.3}]", b.path, spatial::fmt_len(d), x.x, x.y, x.z) } }),
                None => json!({ "to": b.path, "closest": null, "says": format!("could not find the surface of {} from there", b.path) }),
            });
        } else if let Some(s) = q.get("slide") {
            let m = name(s.get("move").unwrap_or(&Value::Null), "slide.move")?;
            let o = name(s.get("onto").unwrap_or(&Value::Null), "slide.onto")?;
            if m == o {
                return Err(Error(format!("slide: {} onto itself: name two different things", world.bodies[m].path)));
            }
            apart("slide", m, o)?;
            let dir = vec3(s.get("dir").unwrap_or(&json!([0, -1, 0])), "slide.dir")?.normalize_or_zero();
            let tol = tol_override.unwrap_or_else(|| world.tol(m, o));
            let (mb, ob) = (&world.bodies[m], &world.bodies[o]);
            let reach = mb.bounds.union(&ob.bounds).size().length() * 2.0 + 1.0;
            if dir == Vec3::ZERO {
                return Err(Error("slide.dir must not be zero".into()));
            }
            let t = check::slide(ob, mb, Vec3::ZERO, dir, reach, tol);
            // Already inside: it can also come out ahead.
            let ahead = t.filter(|t| *t < 0.0).map(|_| spatial::separate_along(ob, mb, Vec3::ZERO, dir, tol));
            out.push(json!({ "move": mb.path, "onto": ob.path, "dir": [dir.x, dir.y, dir.z], "distance": t, "clearAhead": ahead,
                "says": match t {
                    Some(t) if t < 0.0 => format!(
                        "{} already overlaps {}: it clears it after {} more {}, or backing up {} ({}) leaves it just touching",
                        mb.path, ob.path, spatial::fmt_len(ahead.unwrap_or(0.0)), spatial::fmt_dir(dir), spatial::fmt_len(-t), spatial::fmt_dir(-dir)),
                    Some(t) => format!("{} touches {} after moving {} {}", mb.path, ob.path, spatial::fmt_len(t), spatial::fmt_dir(dir)),
                    None => format!("{} never touches {} moving {}", mb.path, ob.path, spatial::fmt_dir(dir)),
                } }));
        } else {
            return Err(Error(format!("unknown query {q}: use between, ray, closest or slide")));
        }
        if raised {
            for a in &mut out[start..] {
                let says = a["says"].as_str().unwrap_or("").to_string();
                a["says"] = json!(format!("{says} (tolerance raised to the smallest, {})", spatial::fmt_len(check::MIN_TOL)));
            }
        }
    }
    Ok(serde_json::to_string_pretty(&out).unwrap())
}

/// The thinnest of `parts` (bounds, thickness, own shape) that no grid point
/// lies inside, so it came out with nothing there, unless it lies buried inside
/// the rest. Only parts thinner than 1.5 cells.
fn missing_part(parts: &[(bounds::Aabb, f32, sdf::Sdf)], field: &mesh::Field, cell: f32) -> Option<f32> {
    let origin = field.origin();
    let mut probe = field.probe();
    let mut best: Option<f32> = None;
    for (b, t, part) in parts {
        if *t >= cell * 1.5 || best.is_some_and(|x| x <= *t) {
            continue;
        }
        let lo = ((b.min - origin) / cell).ceil().as_ivec3();
        let hi = ((b.max - origin) / cell).floor().as_ivec3();
        let n = (hi - lo + 1).max(glam::IVec3::ZERO).as_i64vec3();
        if n.x * n.y * n.z > 1_000_000 {
            continue;
        }
        // Under 3/4 of a cell it breaks up wherever the grid points fall (one
        // landing inside is luck: a ring 1.5 cm higher vanished); up to 1.5
        // cells only when none does.
        let mut shows = false;
        'nodes: for x in lo.x..=hi.x {
            if *t < cell * 0.75 {
                break;
            }
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    if part.dist(origin + glam::IVec3::new(x, y, z).as_vec3() * cell) < 0.0 {
                        shows = true;
                        break 'nodes;
                    }
                }
            }
        }
        if shows {
            continue;
        }
        // Buried: every point in it (a lattice over its box, the points within
        // half its thickness of it) lies deeper in the whole than in the part
        // alone. (A wire through fence posts is buried at the posts only.)
        let pts: Vec<Vec3> = (0..7 * 7 * 7)
            .map(|i| b.min + (b.max - b.min) * Vec3::new((i % 7) as f32, (i / 7 % 7) as f32, (i / 49) as f32) / 6.0)
            .filter(|&q| part.dist(q) < t * 0.5)
            .collect();
        let mut d = vec![0.0f32; pts.len()];
        probe.eval_many(&pts, &mut d);
        // (By a tenth of its thickness: a wire just under a face is buried too.)
        if !pts.is_empty() && pts.iter().zip(&d).all(|(&q, &x)| x < part.dist(q) - t * 0.1) {
            continue;
        }
        best = Some(*t);
    }
    best
}

/// A stopwatch for the CODETO3D_TIMES prints and the cloth report. WebAssembly
/// has no clock (asking for the time crashes there), so it reads 0 there.
#[derive(Clone, Copy)]
pub(crate) struct Watch(#[cfg(not(target_arch = "wasm32"))] std::time::Instant);

impl Watch {
    pub(crate) fn start() -> Self {
        Self(
            #[cfg(not(target_arch = "wasm32"))]
            std::time::Instant::now(),
        )
    }

    /// Seconds since `start`.
    pub(crate) fn secs(&self) -> f64 {
        #[cfg(not(target_arch = "wasm32"))]
        return self.0.elapsed().as_secs_f64();
        #[cfg(target_arch = "wasm32")]
        0.0
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;

    fn key_of(json: &str, name: &str) -> (Vec<u8>, Vec<u8>) {
        let scene: Scene = serde_json::from_str(json).unwrap();
        let obj = scene.objects.iter().find(|o| o.name == name).unwrap();
        object_key(&scene, obj, false, None, false).unwrap()
    }

    const BASE: &str = r##"{"version":2,
        "materials":{"brass":{"color":"#c99a4a"},"oak":{"color":"#5c3519"}},
        "defs":{"shape0":{"op":"material","material":"oak","child":{"op":"sphere","radius":0.2}}},
        "objects":[
          {"name":"candle","shape":{"op":"material","material":"brass","child":{"op":"box","size":[1,1,1]}}},
          {"name":"case","shape":{"op":"union","children":[{"op":"ref","def":"shape0"},{"op":"box","size":[1,2,1]}]}}
        ]}"##;

    /// A new material, and a shared shape (and its material) another object
    /// uses, do not change the key of an object that uses neither.
    #[test]
    fn other_materials_and_shared_shapes_leave_the_key() {
        let more = r##"{"version":2,
        "materials":{"aaa_new":{"color":"#ff0000"},"brass":{"color":"#c99a4a"},"oak":{"color":"#3a2010"},"zinc":{"color":"#999999"}},
        "defs":{"shape0":{"op":"material","material":"aaa_new","child":{"op":"cylinder","radius":0.1,"height":0.3}},"shape1":{"op":"material","material":"oak","child":{"op":"sphere","radius":0.2}}},
        "objects":[
          {"name":"candle","shape":{"op":"material","material":"brass","child":{"op":"box","size":[1,1,1]}}},
          {"name":"case","shape":{"op":"union","children":[{"op":"ref","def":"shape1"},{"op":"box","size":[1,2,1]}]}}
        ]}"##;
        assert_eq!(key_of(BASE, "candle"), key_of(more, "candle"));
        // The shared shape got another id (shape0 -> shape1), same content:
        // only its material's color changed, which the case does use.
        let (own_a, shared_a) = key_of(BASE, "case");
        let (own_b, shared_b) = key_of(more, "case");
        assert_eq!(own_a, own_b, "a shared shape stands in by what it holds, not its id");
        assert_ne!(shared_a, shared_b, "the oak color changed");
    }

    #[test]
    fn a_changed_shared_shape_changes_the_key() {
        let changed = BASE.replace(r#""radius":0.2"#, r#""radius":0.25"#);
        assert_ne!(key_of(BASE, "case"), key_of(&changed, "case"));
        assert_eq!(key_of(BASE, "candle"), key_of(&changed, "candle"));
    }

    /// What only checks and inspect read is not in the key.
    #[test]
    fn checks_only_settings_leave_the_key() {
        let more = BASE.replace(
            r#"{"name":"candle","#,
            r#"{"name":"candle","pieces":18,"setInto":["case"],"lods":[0.5],"collision":"box","textureSize":512,"#,
        );
        assert_eq!(key_of(BASE, "candle"), key_of(&more, "candle"));
        let finer = BASE.replace(r#"{"name":"candle","#, r#"{"name":"candle","maxTriangles":100,"#);
        assert_ne!(key_of(BASE, "candle"), key_of(&finer, "candle"));
    }

    fn mesh_key_of(json: &str, name: &str) -> (Vec<u8>, Vec<u8>) {
        let scene: Scene = serde_json::from_str(json).unwrap();
        let obj = scene.objects.iter().find(|o| o.name == name).unwrap();
        object_key(&scene, obj, true, None, true).unwrap()
    }

    const PAINTED: &str = r##"{"version":2,
        "materials":{"oak":{"color":"#5c3519","pattern":{"kind":"wood","color2":"#3a2010","scale":0.01}},"dark":{"color":"#2a1808"},"glass":{"color":"#ffffff","opacity":0.3}},
        "objects":[
          {"name":"barrel","shape":{"op":"paint","child":{"op":"paint","child":{"op":"material","material":"oak","child":{"op":"cylinder","radius":0.3,"height":0.8}},
             "region":{"op":"material","material":"dark","child":{"op":"box","size":[1,0.05,1]}}},
             "region":{"op":"color","color":"#ff0000","child":{"op":"box","size":[1,0.1,1]}}}}
        ]}"##;

    /// A textured object's mesh does not read colors, patterns or color-only
    /// paint (they live in the pictures): its mesh key stays, its full key does not.
    #[test]
    fn colors_and_patterns_leave_the_mesh_key() {
        let recolored = PAINTED.replace("#5c3519", "#8a5a30").replace(r#""scale":0.01"#, r#""scale":0.02"#).replace("#2a1808", "#101010").replace("#ff0000", "#00ff00");
        assert_eq!(mesh_key_of(PAINTED, "barrel"), mesh_key_of(&recolored, "barrel"));
        assert_ne!(key_of(PAINTED, "barrel"), key_of(&recolored, "barrel"), "the full key (pictures) sees colors");
        // Paint that only colors, moved: the same mesh.
        let moved = PAINTED.replace(r#""size":[1,0.1,1]"#, r#""size":[1,0.2,1]"#);
        assert_eq!(mesh_key_of(PAINTED, "barrel"), mesh_key_of(&moved, "barrel"));
        // Paint with a material of its own, moved: which materials show changes.
        let moved = PAINTED.replace(r#""size":[1,0.05,1]"#, r#""size":[1,0.2,1]"#);
        assert_ne!(mesh_key_of(PAINTED, "barrel"), mesh_key_of(&moved, "barrel"));
        // The shape, or a material's see-through: a new mesh.
        let bigger = PAINTED.replace(r#""radius":0.3"#, r#""radius":0.35"#);
        assert_ne!(mesh_key_of(PAINTED, "barrel"), mesh_key_of(&bigger, "barrel"));
        // Layers, wear, dirt, metal and roughness are paint too.
        let painted = PAINTED.replace(
            r##""dark":{"color":"#2a1808"}"##,
            r##""dark":{"color":"#2a1808","metallic":1,"roughness":0.2,"wear":{"color":"#aa8844","width":0.004},"dirt":{"width":0.03,"amount":0.8},"layers":[{"name":"grime","color":"#3a2a12","blend":"multiply","opacity":0.5,"mask":{"kind":"crevices","width":0.003,"amount":0.6}}]}"##,
        );
        let repainted = painted.replace(r#""opacity":0.5,"mask":{"kind":"crevices","width":0.003"#, r#""opacity":0.3,"mask":{"kind":"crevices","width":0.006"#).replace(r#""width":0.004"#, r#""width":0.008"#);
        assert_ne!(painted, repainted);
        assert_eq!(mesh_key_of(PAINTED, "barrel"), mesh_key_of(&painted, "barrel"));
        assert_eq!(mesh_key_of(&painted, "barrel"), mesh_key_of(&repainted, "barrel"));
        // A see-through material is not paint: glass changes what the mesh keeps.
        let clear = PAINTED.replace(r##""dark":{"color":"#2a1808"}"##, r##""dark":{"color":"#2a1808","opacity":0.5}"##);
        assert_ne!(mesh_key_of(PAINTED, "barrel"), mesh_key_of(&clear, "barrel"));
    }
}
