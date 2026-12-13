//! Reads a .glb back into triangles to draw, with its baked pictures: the
//! preview of exactly what the file holds (`render --source glb`).
//!
//! Only what our own writer makes is needed, but it follows the glTF rules
//! (node transforms, skins at their joints' places, accessors with strides),
//! so a file is drawn the way a viewer would draw it.

use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use serde_json::Value;

use crate::render::{TexSet, WorldMesh};
use crate::{Error, Result};

struct Glb<'a> {
    json: Value,
    bin: &'a [u8],
}

fn parse(bytes: &[u8]) -> Result<Glb<'_>> {
    let bad = || Error("not a .glb file".into());
    if bytes.len() < 20 || &bytes[0..4] != b"glTF" {
        return Err(bad());
    }
    let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
    let json_len = u32_at(12);
    let json: Value = serde_json::from_slice(bytes.get(20..20 + json_len).ok_or_else(bad)?).map_err(|e| Error(e.to_string()))?;
    let at = 20 + json_len;
    let bin = if bytes.len() >= at + 8 {
        let len = u32_at(at);
        bytes.get(at + 8..at + 8 + len).ok_or_else(bad)?
    } else {
        &[]
    };
    Ok(Glb { json, bin })
}

impl Glb<'_> {
    fn view(&self, i: usize) -> Result<(&[u8], usize)> {
        let v = &self.json["bufferViews"][i];
        let off = v["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = v["byteLength"].as_u64().unwrap_or(0) as usize;
        let stride = v["byteStride"].as_u64().unwrap_or(0) as usize;
        let data = self.bin.get(off..off + len).ok_or_else(|| Error(format!("bufferView {i} is outside the file")))?;
        Ok((data, stride))
    }

    /// An accessor as floats, `n` per element (normalized integers become 0..1).
    fn floats(&self, i: usize) -> Result<(Vec<f32>, usize)> {
        let a = &self.json["accessors"][i];
        let n = match a["type"].as_str().unwrap_or("") {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            "MAT4" => 16,
            t => return Err(Error(format!("accessor {i}: type {t:?} is not read"))),
        };
        let count = a["count"].as_u64().unwrap_or(0) as usize;
        let comp = a["componentType"].as_u64().unwrap_or(0);
        let norm = a["normalized"].as_bool().unwrap_or(false);
        let size = match comp {
            5126 | 5125 => 4,
            5123 | 5122 => 2,
            5121 | 5120 => 1,
            c => return Err(Error(format!("accessor {i}: component type {c} is not read"))),
        };
        let mut out = vec![0.0; count * n];
        let Some(vi) = a["bufferView"].as_u64() else {
            return Ok((out, n)); // all zeros
        };
        let (data, stride) = self.view(vi as usize)?;
        let base = a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let stride = if stride == 0 { size * n } else { stride };
        for e in 0..count {
            for k in 0..n {
                let at = base + e * stride + k * size;
                let b = data.get(at..at + size).ok_or_else(|| Error(format!("accessor {i} runs past its bufferView")))?;
                out[e * n + k] = match comp {
                    5126 => f32::from_le_bytes(b.try_into().unwrap()),
                    5125 => u32::from_le_bytes(b.try_into().unwrap()) as f32,
                    5123 => {
                        let v = u16::from_le_bytes(b.try_into().unwrap()) as f32;
                        if norm { v / 65535.0 } else { v }
                    }
                    5122 => {
                        let v = i16::from_le_bytes(b.try_into().unwrap()) as f32;
                        if norm { (v / 32767.0).max(-1.0) } else { v }
                    }
                    5121 => {
                        let v = b[0] as f32;
                        if norm { v / 255.0 } else { v }
                    }
                    _ => {
                        let v = b[0] as i8 as f32;
                        if norm { (v / 127.0).max(-1.0) } else { v }
                    }
                };
            }
        }
        Ok((out, n))
    }

    /// Triangle corners, exact (a float would round numbers past 16 million).
    fn indices(&self, i: usize) -> Result<Vec<u32>> {
        let a = &self.json["accessors"][i];
        let size = match a["componentType"].as_u64() {
            Some(5125) => 4,
            Some(5123) => 2,
            Some(5121) => 1,
            c => return Err(Error(format!("accessor {i}: index type {c:?} is not read"))),
        };
        let count = a["count"].as_u64().unwrap_or(0) as usize;
        let vi = a["bufferView"].as_u64().ok_or_else(|| Error(format!("accessor {i} has no data")))?;
        let (data, _) = self.view(vi as usize)?;
        let base = a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let data = data.get(base..base + count * size).ok_or_else(|| Error(format!("accessor {i} runs past its bufferView")))?;
        Ok(data
            .chunks_exact(size)
            .map(|b| match size {
                4 => u32::from_le_bytes(b.try_into().unwrap()),
                2 => u16::from_le_bytes(b.try_into().unwrap()) as u32,
                _ => b[0] as u32,
            })
            .collect())
    }

    /// A texture's picture, decoded: (width, height, RGB bytes).
    fn picture(&self, tex: usize) -> Result<Pic> {
        let img = self.json["textures"][tex]["source"].as_u64().ok_or_else(|| Error(format!("texture {tex} has no picture")))?;
        let im = &self.json["images"][img as usize];
        let vi = im["bufferView"].as_u64().ok_or_else(|| Error(format!("image {img} is not inside the file")))?;
        let (data, _) = self.view(vi as usize)?;
        decode(data)
    }
}

/// A decoded picture: width, height, RGB bytes, and alpha bytes if it has them.
type Pic = (u32, u32, Vec<u8>, Option<Vec<u8>>);

/// A PNG or JPEG picture as RGB bytes (and alpha).
pub(crate) fn decode(data: &[u8]) -> Result<Pic> {
    if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        let mut dec = png::Decoder::new(data);
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut r = dec.read_info().map_err(|e| Error(e.to_string()))?;
        let mut buf = vec![0; r.output_buffer_size()];
        let info = r.next_frame(&mut buf).map_err(|e| Error(e.to_string()))?;
        let ch = info.color_type.samples();
        let px = &buf[..info.buffer_size()];
        let rgb = px
            .chunks_exact(ch)
            .flat_map(|p| match ch {
                1 | 2 => [p[0], p[0], p[0]],
                _ => [p[0], p[1], p[2]],
            })
            .collect();
        let alpha = (ch == 2 || ch == 4).then(|| px.chunks_exact(ch).map(|p| p[ch - 1]).collect());
        Ok((info.width, info.height, rgb, alpha))
    } else {
        let mut d = jpeg_decoder::Decoder::new(data);
        let px = d.decode().map_err(|e| Error(e.to_string()))?;
        let info = d.info().ok_or_else(|| Error("bad JPEG".into()))?;
        let rgb = match info.pixel_format {
            jpeg_decoder::PixelFormat::L8 => px.iter().flat_map(|&v| [v, v, v]).collect(),
            jpeg_decoder::PixelFormat::RGB24 => px,
            _ => return Err(Error("unsupported JPEG pixel format".into())),
        };
        Ok((info.width as u32, info.height as u32, rgb, None))
    }
}

fn local_matrix(n: &Value) -> Mat4 {
    if let Some(m) = n["matrix"].as_array() {
        let v: Vec<f32> = m.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect();
        if v.len() == 16 {
            return Mat4::from_cols_slice(&v);
        }
    }
    let arr = |k: &str, d: &[f32]| -> Vec<f32> {
        n[k].as_array().map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect()).unwrap_or_else(|| d.to_vec())
    };
    let t = arr("translation", &[0.0; 3]);
    let r = arr("rotation", &[0.0, 0.0, 0.0, 1.0]);
    let s = arr("scale", &[1.0; 3]);
    Mat4::from_scale_rotation_translation(Vec3::new(s[0], s[1], s[2]), Quat::from_xyzw(r[0], r[1], r[2], r[3]).normalize(), Vec3::new(t[0], t[1], t[2]))
}

/// Everything in the file's default scene, in world space, ready to draw.
pub fn world_mesh(bytes: &[u8]) -> Result<WorldMesh> {
    world_mesh_only(bytes, None)
}

/// Like [`world_mesh`], but with `only` just the nodes with that name or path
/// ("car/wheel", the node names from the root down) and what hangs under them.
pub fn world_mesh_only(bytes: &[u8], only: Option<&str>) -> Result<WorldMesh> {
    let g = parse(bytes)?;
    let (nodes, world, shown) = node_places(&g, only)?;
    world_mesh_of(&g, &nodes, &world, &shown)
}

/// Each node of the file's default scene: its world matrix (from the roots
/// down), and whether it is wanted (all, or with `only` the nodes with that
/// name or path and what hangs under them; an error lists the names when
/// none has it).
#[allow(clippy::type_complexity)]
fn node_places(g: &Glb, only: Option<&str>) -> Result<(Vec<Value>, Vec<Option<Mat4>>, Vec<bool>)> {
    let nodes = g.json["nodes"].as_array().cloned().unwrap_or_default();
    // Each node's world matrix, from the scene's roots down, and whether it is shown.
    let mut world = vec![None::<Mat4>; nodes.len()];
    let mut shown = vec![only.is_none(); nodes.len()];
    let mut paths = Vec::new();
    let scene = g.json["scene"].as_u64().unwrap_or(0) as usize;
    let roots: Vec<usize> = g.json["scenes"][scene]["nodes"].as_array().map(|a| a.iter().filter_map(|v| v.as_u64()).map(|v| v as usize).collect()).unwrap_or_default();
    let mut stack: Vec<(usize, Mat4, String, bool)> = roots.iter().map(|&r| (r, Mat4::IDENTITY, String::new(), only.is_none())).collect();
    while let Some((i, parent, parent_path, parent_shown)) = stack.pop() {
        if i >= nodes.len() || world[i].is_some() {
            continue;
        }
        let w = parent * local_matrix(&nodes[i]);
        world[i] = Some(w);
        let name = nodes[i]["name"].as_str().unwrap_or("");
        let path = if parent_path.is_empty() { name.to_string() } else { format!("{parent_path}/{name}") };
        shown[i] = parent_shown || only.is_some_and(|o| o == name || o == path);
        for c in nodes[i]["children"].as_array().into_iter().flatten().filter_map(|v| v.as_u64()) {
            stack.push((c as usize, w, path.clone(), shown[i]));
        }
        if !name.is_empty() {
            paths.push(path);
        }
    }
    if let Some(o) = only {
        if !shown.iter().any(|&s| s) {
            paths.sort();
            let list = if paths.is_empty() { "it has no named nodes".to_string() } else { format!("nodes: {}", paths.join(", ")) };
            return Err(Error(format!("the file has no node named {o:?} ({list})")));
        }
    }
    Ok((nodes, world, shown))
}

fn world_mesh_of(g: &Glb, nodes: &[Value], world: &[Option<Mat4>], shown: &[bool]) -> Result<WorldMesh> {
    let mut wm = WorldMesh::default();
    let mut tex_index = std::collections::HashMap::<(i64, i64, i64, i64), u32>::new();
    let tex_of = |v: &Value| v["index"].as_i64().unwrap_or(-1);
    for (ni, node) in nodes.iter().enumerate() {
        let (Some(mesh), Some(nw)) = (node["mesh"].as_u64(), world[ni]) else { continue };
        if !shown[ni] {
            continue;
        }
        // A skinned mesh sits where its joints put it; the node's own place is not used.
        let skin = node["skin"].as_u64().map(|s| &g.json["skins"][s as usize]);
        let joint_mats: Option<Vec<Mat4>> = match skin {
            Some(s) => {
                let joints: Vec<usize> = s["joints"].as_array().into_iter().flatten().filter_map(|v| v.as_u64()).map(|v| v as usize).collect();
                let ibm = match s["inverseBindMatrices"].as_u64() {
                    Some(a) => g.floats(a as usize)?.0.chunks_exact(16).map(Mat4::from_cols_slice).collect(),
                    None => vec![Mat4::IDENTITY; joints.len()],
                };
                Some(joints.iter().zip(ibm).map(|(&j, b)| world.get(j).copied().flatten().unwrap_or(Mat4::IDENTITY) * b).collect())
            }
            None => None,
        };
        for prim in g.json["meshes"][mesh as usize]["primitives"].as_array().into_iter().flatten() {
            if prim["mode"].as_u64() == Some(1) {
                // Lines: strands (hair), as our writer makes them.
                if let Some(set) = strands_of(g, prim, &node["extras"]["codeto3d"]["hair"], nw)? {
                    wm.strands.push(set);
                }
                continue;
            }
            if prim["mode"].as_u64().unwrap_or(4) != 4 {
                continue; // only triangles
            }
            let attr = &prim["attributes"];
            let Some(pa) = attr["POSITION"].as_u64() else { continue };
            let pos = g.floats(pa as usize)?.0;
            let count = pos.len() / 3;
            let get = |k: &str| -> Result<Option<(Vec<f32>, usize)>> { attr[k].as_u64().map(|a| g.floats(a as usize)).transpose() };
            let nrm = get("NORMAL")?;
            let uv = get("TEXCOORD_0")?;
            let tan = get("TANGENT")?;
            let col = get("COLOR_0")?;
            let skinning = match (&joint_mats, get("JOINTS_0")?, get("WEIGHTS_0")?) {
                (Some(jm), Some(j), Some(w)) => Some((jm, j.0, w.0)),
                _ => None,
            };
            let mat = &g.json["materials"][prim["material"].as_u64().map_or(usize::MAX, |m| m as usize)];
            let pbr = &mat["pbrMetallicRoughness"];
            let f = |v: &Value, d: f32| v.as_f64().map_or(d, |x| x as f32);
            let bcf = pbr["baseColorFactor"].as_array().map(|a| Vec4::new(f(&a[0], 1.0), f(&a[1], 1.0), f(&a[2], 1.0), f(&a[3], 1.0))).unwrap_or(Vec4::ONE);
            let (metal, rough) = (f(&pbr["metallicFactor"], 1.0), f(&pbr["roughnessFactor"], 1.0));
            let emissive = mat["emissiveFactor"].as_array().map(|a| Vec3::new(f(&a[0], 0.0), f(&a[1], 0.0), f(&a[2], 0.0))).unwrap_or(Vec3::ZERO)
                * f(&mat["extensions"]["KHR_materials_emissive_strength"]["emissiveStrength"], 1.0);
            let blend = mat["alphaMode"].as_str() == Some("BLEND");
            let optics = wm.optics_index(read_optics(mat));
            let key = (tex_of(&pbr["baseColorTexture"]), tex_of(&pbr["metallicRoughnessTexture"]), tex_of(&mat["normalTexture"]), tex_of(&mat["occlusionTexture"]));
            let tex = if uv.is_some() && key != (-1, -1, -1, -1) {
                match tex_index.get(&key) {
                    Some(&t) => t,
                    None => {
                        let load = |i: i64| -> Result<Option<Pic>> { if i < 0 { Ok(None) } else { g.picture(i as usize).map(Some) } };
                        let rgb = |p: Option<Pic>| p.map(|(w, h, c, _)| (w, h, c));
                        let base = load(key.0)?;
                        // How solid each pixel is counts only on a see-through material.
                        let alpha = base.as_ref().and_then(|(w, h, _, a)| a.clone().filter(|_| blend).map(|a| (*w, *h, a)));
                        let occlusion = rgb(load(key.3)?).map(|t| (t, f(&mat["occlusionTexture"]["strength"], 1.0)));
                        let set = TexSet::new(rgb(base), rgb(load(key.1)?), rgb(load(key.2)?)).with_alpha(alpha).with_occlusion(occlusion);
                        wm.textures.push(set);
                        let t = (wm.textures.len() - 1) as u32;
                        tex_index.insert(key, t);
                        t
                    }
                }
            } else {
                u32::MAX
            };

            let nm = nw.inverse().transpose();
            let base = wm.positions.len() as u32;
            for v in 0..count {
                let p = Vec3::new(pos[v * 3], pos[v * 3 + 1], pos[v * 3 + 2]);
                let n = nrm.as_ref().map_or(Vec3::Y, |(d, _)| Vec3::new(d[v * 3], d[v * 3 + 1], d[v * 3 + 2]));
                let t4 = tan.as_ref().map_or(Vec4::ZERO, |(d, _)| Vec4::new(d[v * 4], d[v * 4 + 1], d[v * 4 + 2], d[v * 4 + 3]));
                let m = match &skinning {
                    Some((jm, j, w)) => {
                        let mut m = Mat4::ZERO;
                        for k in 0..4 {
                            let wk = w[v * 4 + k];
                            if wk != 0.0 {
                                m += *jm.get(j[v * 4 + k] as usize).unwrap_or(&Mat4::IDENTITY) * wk;
                            }
                        }
                        m
                    }
                    None => nw,
                };
                let mn = if skinning.is_some() { m.inverse().transpose() } else { nm };
                wm.positions.push(m.transform_point3(p));
                wm.normals.push(mn.transform_vector3(n).normalize_or_zero());
                wm.tangents.push(m.transform_vector3(t4.truncate()).normalize_or_zero().extend(t4.w));
                wm.uvs.push(uv.as_ref().map_or(Vec2::ZERO, |(d, k)| Vec2::new(d[v * k], d[v * k + 1])));
                let c = col.as_ref().map_or(Vec3::ONE, |(d, k)| Vec3::new(d[v * k], d[v * k + 1], d[v * k + 2]));
                wm.colors.push(c * bcf.truncate());
                // A picture with alpha holds the opacity; just under 1 still
                // draws the triangle as see-through.
                let tex_alpha = wm.textures.get(tex as usize).is_some_and(|t| t.has_alpha());
                wm.alpha.push(if !blend { 1.0 } else if tex_alpha { bcf.w.min(0.998) } else { bcf.w });
                wm.metallic.push(metal);
                wm.roughness.push(rough);
                wm.glow.push(emissive);
            }
            let ind = match prim["indices"].as_u64() {
                Some(a) => g.indices(a as usize)?,
                None => (0..count as u32).collect(),
            };
            for t in ind.chunks_exact(3) {
                wm.indices.extend(t.iter().map(|i| i + base));
                wm.tri_tex.push(tex);
                wm.tri_optics.push(optics);
            }
        }
    }
    if wm.glow.iter().all(|g| *g == Vec3::ZERO) {
        wm.glow.clear();
    }
    if wm.alpha.iter().all(|&a| a >= 1.0) {
        wm.alpha.clear();
    }
    wm.trim_optics();
    Ok(wm)
}

/// A material of a mesh file, as `meshShape` reads it: its factors and its
/// pictures' file bytes (PNG or JPEG, decoded later).
pub(crate) struct FileMaterial {
    pub base_factor: Vec4,
    pub metallic: f32,
    pub roughness: f32,
    pub normal_scale: f32,
    pub base: Option<Vec<u8>>,
    pub rough_metal: Option<Vec<u8>>,
    pub normal: Option<Vec<u8>>,
}

/// The triangles of a mesh file for `meshShape`: every triangle mesh in the
/// file's default scene (or only under the node `only`), placed by its nodes.
/// A skinned mesh is taken as it is stored (its bind pose).
pub(crate) struct FileMesh {
    pub positions: Vec<Vec3>,
    /// Per corner; zero where the file gives none (worked out later).
    pub normals: Vec<Vec3>,
    pub uvs: Vec<Vec2>,
    /// Linear RGB per corner (`COLOR_0`), when any mesh has them.
    pub colors: Option<Vec<Vec3>>,
    pub triangles: Vec<[u32; 3]>,
    /// Each triangle's material (an index into `materials`).
    pub tri_material: Vec<u32>,
    pub materials: Vec<FileMaterial>,
}

/// Reads a mesh file's triangles and materials (see [`FileMesh`]).
pub(crate) fn read_source(bytes: &[u8], only: Option<&str>) -> Result<FileMesh> {
    let g = parse(bytes)?;
    let (nodes, world, shown) = node_places(&g, only)?;
    let mut out = FileMesh { positions: Vec::new(), normals: Vec::new(), uvs: Vec::new(), colors: None, triangles: Vec::new(), tri_material: Vec::new(), materials: Vec::new() };
    let mut mat_index = std::collections::HashMap::<i64, u32>::new();
    let tex_bytes = |t: &Value| -> Result<Option<Vec<u8>>> {
        let Some(tex) = t["index"].as_u64() else { return Ok(None) };
        let img = g.json["textures"][tex as usize]["source"].as_u64().ok_or_else(|| Error(format!("texture {tex} has no picture")))?;
        let im = &g.json["images"][img as usize];
        let vi = im["bufferView"].as_u64().ok_or_else(|| Error(format!("image {img} is not inside the file (only pictures stored in the .glb are read)")))?;
        Ok(Some(g.view(vi as usize)?.0.to_vec()))
    };
    for (ni, node) in nodes.iter().enumerate() {
        let (Some(mesh), Some(nw)) = (node["mesh"].as_u64(), world[ni]) else { continue };
        if !shown[ni] {
            continue;
        }
        let m = if node["skin"].is_u64() { Mat4::IDENTITY } else { nw };
        let nm = m.inverse().transpose();
        // A mirrored node turns its triangles inside out: put their corners back in order.
        let flip = m.determinant() < 0.0;
        for prim in g.json["meshes"][mesh as usize]["primitives"].as_array().into_iter().flatten() {
            if prim["mode"].as_u64().unwrap_or(4) != 4 {
                continue; // only triangles
            }
            let attr = &prim["attributes"];
            let Some(pa) = attr["POSITION"].as_u64() else { continue };
            let pos = g.floats(pa as usize)?.0;
            let count = pos.len() / 3;
            let get = |k: &str| -> Result<Option<(Vec<f32>, usize)>> { attr[k].as_u64().map(|a| g.floats(a as usize)).transpose() };
            let nrm = get("NORMAL")?;
            let uv = get("TEXCOORD_0")?;
            let col = get("COLOR_0")?;
            let mi = prim["material"].as_i64().unwrap_or(-1);
            let mat_id = match mat_index.get(&mi) {
                Some(&i) => i,
                None => {
                    let mat = &g.json["materials"][if mi < 0 { usize::MAX } else { mi as usize }];
                    let pbr = &mat["pbrMetallicRoughness"];
                    let f = |v: &Value, d: f32| v.as_f64().map_or(d, |x| x as f32);
                    let bcf = pbr["baseColorFactor"].as_array().map(|a| Vec4::new(f(&a[0], 1.0), f(&a[1], 1.0), f(&a[2], 1.0), f(&a[3], 1.0))).unwrap_or(Vec4::ONE);
                    out.materials.push(FileMaterial {
                        base_factor: bcf,
                        metallic: f(&pbr["metallicFactor"], 1.0),
                        roughness: f(&pbr["roughnessFactor"], 1.0),
                        normal_scale: f(&mat["normalTexture"]["scale"], 1.0),
                        base: tex_bytes(&pbr["baseColorTexture"])?,
                        rough_metal: tex_bytes(&pbr["metallicRoughnessTexture"])?,
                        normal: tex_bytes(&mat["normalTexture"])?,
                    });
                    let i = (out.materials.len() - 1) as u32;
                    mat_index.insert(mi, i);
                    i
                }
            };
            let base = out.positions.len() as u32;
            if col.is_some() && out.colors.is_none() {
                out.colors = Some(vec![Vec3::ONE; out.positions.len()]);
            }
            for v in 0..count {
                out.positions.push(m.transform_point3(Vec3::new(pos[v * 3], pos[v * 3 + 1], pos[v * 3 + 2])));
                out.normals.push(nrm.as_ref().map_or(Vec3::ZERO, |(d, _)| nm.transform_vector3(Vec3::new(d[v * 3], d[v * 3 + 1], d[v * 3 + 2])).normalize_or_zero()));
                out.uvs.push(uv.as_ref().map_or(Vec2::ZERO, |(d, k)| Vec2::new(d[v * k], d[v * k + 1])));
                if let Some(cs) = out.colors.as_mut() {
                    cs.push(col.as_ref().map_or(Vec3::ONE, |(d, k)| Vec3::new(d[v * k], d[v * k + 1], d[v * k + 2])));
                }
            }
            let ind = match prim["indices"].as_u64() {
                Some(a) => g.indices(a as usize)?,
                None => (0..count as u32).collect(),
            };
            for t in ind.chunks_exact(3) {
                if t.iter().any(|&i| i as usize >= count) {
                    return Err(Error(format!("mesh {mesh}: a triangle names a point past the {count} it has")));
                }
                let t = [t[0] + base, t[1] + base, t[2] + base];
                out.triangles.push(if flip { [t[0], t[2], t[1]] } else { t });
                out.tri_material.push(mat_id);
            }
        }
    }
    Ok(out)
}

/// Strands stored as lines (see `gltf::strands_node`): each strand's points
/// one after another, `points` per strand (from the node's
/// `extras.codeto3d.hair`; without it each line is a strand of its own), the
/// width of each point in `_WIDTH`. In the world by `m`.
fn strands_of(g: &Glb, prim: &Value, hair: &Value, m: Mat4) -> Result<Option<crate::render::StrandSet>> {
    let attr = &prim["attributes"];
    let Some(pa) = attr["POSITION"].as_u64() else { return Ok(None) };
    let pos = g.floats(pa as usize)?.0;
    let count = pos.len() / 3;
    let widths = match attr["_WIDTH"].as_u64() {
        Some(a) => g.floats(a as usize)?.0,
        None => vec![0.0001; count],
    };
    let scale = (m.x_axis.truncate().length() + m.y_axis.truncate().length() + m.z_axis.truncate().length()) / 3.0;
    let mut points: Vec<Vec3> = (0..count).map(|v| m.transform_point3(Vec3::new(pos[v * 3], pos[v * 3 + 1], pos[v * 3 + 2]))).collect();
    let mut widths: Vec<f32> = widths.iter().take(count).map(|w| w * scale).collect();
    let per = match hair["points"].as_u64() {
        Some(p) if p >= 2 && count % p as usize == 0 => p as usize,
        _ => {
            // Any lines: each a strand of two points.
            let ind = match prim["indices"].as_u64() {
                Some(a) => g.indices(a as usize)?,
                None => (0..count as u32).collect(),
            };
            let (p0, w0) = (points.clone(), widths.clone());
            points = ind.iter().map(|&i| p0[i as usize]).collect();
            widths = ind.iter().map(|&i| w0[i as usize]).collect();
            2
        }
    };
    if points.len() < per {
        return Ok(None);
    }
    let mat = &g.json["materials"][prim["material"].as_u64().map_or(usize::MAX, |m| m as usize)];
    let pbr = &mat["pbrMetallicRoughness"];
    let f = |v: &Value, d: f32| v.as_f64().map_or(d, |x| x as f32);
    let rgb = |v: &Value| v.as_array().filter(|a| a.len() >= 3).map(|a| Vec3::new(f(&a[0], 0.5), f(&a[1], 0.5), f(&a[2], 0.5)));
    let color = rgb(&pbr["baseColorFactor"]).unwrap_or(Vec3::splat(0.5));
    let h = &mat["extras"]["codeto3d"]["hair"];
    let mut look = crate::material::HairLook::default();
    if h.is_object() {
        look.root_color = rgb(&h["rootColor"]);
        look.tip_color = rgb(&h["tipColor"]);
        look.variation = f(&h["variation"], look.variation);
        look.radial_roughness = f(&h["radialRoughness"], look.radial_roughness);
        look.coat = f(&h["coat"], look.coat);
        look.set = true;
    }
    let normals = points.chunks_exact(per).map(|s| (s[1] - s[0]).normalize_or(Vec3::Y)).collect();
    Ok(Some(crate::render::StrandSet { per, points, widths, normals, color, roughness: f(&pbr["roughnessFactor"], 1.0), hair: look }))
}

/// A material's varnish, sheen, see-through, shine and subsurface settings:
/// the KHR material extensions, and our subsurface from its extras.
fn read_optics(mat: &Value) -> crate::material::Optics {
    let mut o = crate::material::Optics::default();
    let ext = &mat["extensions"];
    let f = |v: &Value, d: f32| v.as_f64().map_or(d, |x| x as f32);
    let rgb = |v: &Value, d: Vec3| v.as_array().filter(|a| a.len() == 3).map_or(d, |a| Vec3::new(f(&a[0], d.x), f(&a[1], d.y), f(&a[2], d.z)));
    let cc = &ext["KHR_materials_clearcoat"];
    if cc.is_object() {
        o.clearcoat = f(&cc["clearcoatFactor"], 0.0);
        o.clearcoat_roughness = f(&cc["clearcoatRoughnessFactor"], 0.0);
    }
    let sh = &ext["KHR_materials_sheen"];
    if sh.is_object() {
        o.sheen_color = rgb(&sh["sheenColorFactor"], Vec3::ZERO);
        o.sheen_roughness = f(&sh["sheenRoughnessFactor"], 0.0);
    }
    o.transmission = f(&ext["KHR_materials_transmission"]["transmissionFactor"], 0.0);
    o.ior = f(&ext["KHR_materials_ior"]["ior"], 1.5);
    let vol = &ext["KHR_materials_volume"];
    if vol.is_object() {
        o.thickness = f(&vol["thicknessFactor"], 0.0);
        o.attenuation_color = rgb(&vol["attenuationColor"], Vec3::ONE);
        o.attenuation_distance = f(&vol["attenuationDistance"], f32::INFINITY);
    }
    let sp = &ext["KHR_materials_specular"];
    if sp.is_object() {
        o.specular = f(&sp["specularFactor"], 1.0);
        o.specular_color = rgb(&sp["specularColorFactor"], Vec3::ONE);
    }
    let ss = &mat["extras"]["codeto3d"]["subsurface"];
    if ss.is_object() {
        o.subsurface = f(&ss["weight"], 0.0);
        o.subsurface_color = rgb(&ss["color"], crate::material::SUBSURFACE_COLOR);
        o.subsurface_radius = f(&ss["radius"], crate::material::SUBSURFACE_RADIUS);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Strands written to a .glb come back as they went in: the same points,
    /// widths and strand length, the material's color and its hair look.
    #[test]
    fn strands_come_back_from_the_file() {
        let doc = r##"{"version": 2,
            "materials": {"hair": {"color": "#5a2d1b", "roughness": 0.3, "hair": {"rootColor": "#2e160c", "tipColor": "#7c4529", "variation": 0.25}}},
            "objects": [{"name": "tuft", "transform": {"translate": [0.5, 0, 0]}, "strands": {
                "on": {"op": "sphere", "radius": 0.05}, "count": 300, "points": 8,
                "guides": [[[0, 0.051, 0], [0, 0.07, 0.01], [0, 0.09, 0.03]]], "material": "hair"}}]}"##;
        let scene = crate::parse_scene(doc).unwrap();
        let mats = crate::material::Materials::from_scene(&scene).unwrap();
        let built = crate::build_objects(&scene, &mats).unwrap();
        let made = built[0].strands.clone().unwrap();
        let glb = crate::build_glb(&scene).unwrap();
        let wm = world_mesh(&glb).unwrap();
        assert_eq!(wm.strands.len(), 1);
        let back = &wm.strands[0];
        assert_eq!(back.per, 8);
        assert_eq!(back.count(), 300);
        for (a, b) in made.points.iter().zip(&back.points) {
            // Moved by the object's place.
            assert!((*a + Vec3::new(0.5, 0.0, 0.0) - *b).length() < 1e-5, "{a} {b}");
        }
        for (a, b) in made.widths.iter().zip(&back.widths) {
            assert!((a - b).abs() < 1e-7);
        }
        let look = back.hair;
        assert!(look.set && (look.variation - 0.25).abs() < 1e-6);
        assert!(look.root_color.unwrap().x < look.tip_color.unwrap().x);
        assert!((back.roughness - 0.3).abs() < 0.01);
    }
}
