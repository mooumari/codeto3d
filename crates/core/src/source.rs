//! A shape from a mesh file (`meshShape`): the triangles of a .glb made into
//! a signed distance field, and their pictures read back where our own mesh
//! of the shape is painted.
//!
//! **Distance.** A tree of boxes around the triangles (a bounding volume
//! hierarchy) finds the nearest triangle quickly: about twenty boxes deep for a
//! million triangles.
//!
//! **Inside or outside.** Meshes made by image-to-3D tools are rarely closed:
//! holes, triangles that cross each other, loose shells inside. The side of the
//! nearest triangle (its pseudo-normal) then gives the wrong answer wherever
//! the nearest triangle is a stray one. So the sign comes from the generalized
//! winding number instead (Jacobson et al. 2013): the sum of the solid angles
//! of all triangles seen from the point, divided by 4π. It is 1 inside a
//! closed surface and 0 outside, and it changes smoothly across a hole, so
//! "inside where it is above one half" closes holes along a smooth patch, and
//! stray inner shells and crossings barely move it. Summing a million
//! triangles per point would be far too slow; far boxes of the tree are
//! counted as one dipole each (Barill et al. 2018, "Fast winding numbers"):
//! a box farther than `BETA` times its own radius adds its area-weighted
//! normal seen from the point, near ones are opened, and the nearest triangles
//! are summed exactly. That is a few hundred steps per point.
//!
//! **Faster sign.** Most points asked about lie close to the surface (the
//! mesher's grid, the simplifier's checks), and the full sum costs twice the
//! nearest-triangle search. So winding numbers are kept on a coarse lattice of
//! points over the mesh (worked out the first time one is needed), and a point
//! takes the nearest lattice point's number plus one for every triangle the
//! straight line from there crosses inward (minus one outward): the winding
//! number jumps by exactly one across a triangle and changes smoothly
//! elsewhere. Away from holes that is exact; where the result is near one
//! half (beside a hole), the full sum is used instead.
//!
//! **Bounds.** For a box of points, the distance at its middle, plus and minus
//! half its diagonal, holds every value in it (a distance changes by at most 1
//! per meter). That needs one sign for the whole box: true for a closed mesh
//! (the winding number is a whole number away from the surface), and taken
//! from the middle elsewhere, except where the winding number there is near
//! one half (beside a hole): such boxes are never skipped.
//!
//! **Look.** The file's pictures (base color, metal/roughness, normal map) are
//! read at the nearest point of the source surface, so a remeshed, simplified
//! copy keeps the painted look when it is baked (see `picture::Pictures`).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use glam::{Mat3, Vec2, Vec3, Vec4};

use crate::glb_read::{FileMaterial, FileMesh};
use crate::interval::Interval;
use crate::{Error, Result};

/// Triangles per leaf of the tree.
const LEAF: usize = 4;
/// A box counts as one dipole when the point is farther than this many of
/// its radii from its middle.
const BETA: f32 = 2.0;
/// Below this distance from one half, the winding number at a box's middle
/// does not decide the sign of the whole box.
const UNCLEAR: f32 = 0.3;

/// One box of the tree. A leaf (`count > 0`) holds triangles
/// `first..first + count`; otherwise its children are the next node and `right`.
#[derive(Clone, Copy, Debug, Default)]
struct Node {
    lo: Vec3,
    hi: Vec3,
    /// The area-weighted middle of its triangles, and the radius of a ball
    /// around it that holds them all.
    c: Vec3,
    r: f32,
    /// Its triangles' area-weighted normals summed (half their cross products).
    n: Vec3,
    first: u32,
    count: u32,
    right: u32,
}

/// A picture, with smaller copies (each half the size) for spots that cover
/// many of its pixels. Kept as bytes: a 4096-pixel picture as floats would
/// take a quarter of a gigabyte.
struct Tex {
    levels: Vec<(usize, usize, Vec<[u8; 3]>)>,
}

impl Tex {
    fn decode(bytes: &[u8]) -> Result<Tex> {
        let (w, h, rgb, _) = crate::glb_read::decode(bytes)?;
        let (w, h) = (w as usize, h as usize);
        if w == 0 || h == 0 || rgb.len() < w * h * 3 {
            return Err(Error("a picture in the file is empty".into()));
        }
        let px: Vec<[u8; 3]> = rgb.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect();
        let mut levels = vec![(w, h, px)];
        while levels.last().is_some_and(|l| l.0 > 1 || l.1 > 1) {
            let (lw, lh, lp) = levels.last().unwrap();
            let (nw, nh) = ((lw / 2).max(1), (lh / 2).max(1));
            let get = |x: usize, y: usize| lp[y.min(lh - 1) * lw + x.min(lw - 1)];
            let px = (0..nw * nh)
                .map(|k| {
                    let (x, y) = (k % nw * 2, k / nw * 2);
                    let q = [get(x, y), get(x + 1, y), get(x, y + 1), get(x + 1, y + 1)];
                    [0, 1, 2].map(|c| ((q.iter().map(|p| p[c] as u32).sum::<u32>() + 2) / 4) as u8)
                })
                .collect();
            levels.push((nw, nh, px));
        }
        Ok(Tex { levels })
    }

    fn size(&self) -> (usize, usize) {
        (self.levels[0].0, self.levels[0].1)
    }

    /// Read at `uv` (wrapping, as glTF's default sampler), for a spot `spread`
    /// pixels of the full picture wide, each channel through `lut`.
    fn at(&self, uv: Vec2, spread: f32, lut: &[f32; 256]) -> Vec3 {
        let lod = spread.max(1.0).log2().min((self.levels.len() - 1) as f32);
        let i = lod.floor() as usize;
        let one = |(w, h, px): &(usize, usize, Vec<[u8; 3]>)| {
            let x = uv.x * *w as f32 - 0.5;
            let y = uv.y * *h as f32 - 0.5;
            let (x0, y0) = (x.floor(), y.floor());
            let (fx, fy) = (x - x0, y - y0);
            let get = |i: f32, j: f32| {
                let i = (i as i64).rem_euclid(*w as i64) as usize;
                let j = (j as i64).rem_euclid(*h as i64) as usize;
                let p = px[j * w + i];
                Vec3::new(lut[p[0] as usize], lut[p[1] as usize], lut[p[2] as usize])
            };
            let top = get(x0, y0).lerp(get(x0 + 1.0, y0), fx);
            let bot = get(x0, y0 + 1.0).lerp(get(x0 + 1.0, y0 + 1.0), fx);
            top.lerp(bot, fy)
        };
        let a = one(&self.levels[i]);
        match self.levels.get(i + 1) {
            Some(next) if lod > i as f32 + 1e-3 => a.lerp(one(next), lod - i as f32),
            _ => a,
        }
    }
}

fn lut_linear() -> &'static [f32; 256] {
    static L: OnceLock<[f32; 256]> = OnceLock::new();
    L.get_or_init(|| std::array::from_fn(|i| crate::color::srgb_to_linear(i as f32 / 255.0)))
}

fn lut_unit() -> &'static [f32; 256] {
    static L: OnceLock<[f32; 256]> = OnceLock::new();
    L.get_or_init(|| std::array::from_fn(|i| i as f32 / 255.0))
}

struct SourceMaterial {
    base_factor: Vec3,
    metallic: f32,
    roughness: f32,
    normal_scale: f32,
    base: Option<Tex>,
    rough_metal: Option<Tex>,
    normal: Option<Tex>,
}

/// What the source surface looks like at a point (see `MeshSource::look`).
#[derive(Clone, Copy, Debug)]
pub struct Look {
    /// How far the point is from the source surface (the shape's own meters).
    pub dist: f32,
    /// Linear RGB.
    pub color: Vec3,
    pub roughness: f32,
    pub metallic: f32,
    /// The surface's direction there, with the file's normal map (the shape's own frame).
    pub normal: Vec3,
}

/// What `inspect` says about a source beyond its counts.
#[derive(Clone, Debug, Default)]
pub struct Checks {
    /// Pairs of triangles that cut through each other (not neighbors).
    pub crossings: usize,
    /// Of spots just off the surface on both sides, the share whose winding
    /// number says the wrong side (or near one half): where inside and
    /// outside are unclear.
    pub unclear: f32,
}

/// A mesh file made into a shape (see the module's notes).
pub struct MeshSource {
    /// The file's name (for messages) and the node it was cut to.
    pub name: String,
    pub node: Option<String>,
    /// What the file holds (its id in the scene): equal sources are equal shapes.
    pub digest: String,
    /// Triangles in tree order, their corners (indices into the vertex lists),
    /// their corners welded by position (for edges), and their materials.
    tris: Vec<[Vec3; 3]>,
    corners: Vec<[u32; 3]>,
    welded: Vec<[u32; 3]>,
    tri_material: Vec<u32>,
    /// Texture units per meter on each triangle (how much of the picture a
    /// meter of surface covers, along one side).
    density: Vec<f32>,
    nodes: Vec<Node>,
    normals: Vec<Vec3>,
    uvs: Vec<Vec2>,
    tangents: Vec<Vec4>,
    colors: Option<Vec<Vec3>>,
    materials: Vec<SourceMaterial>,
    pub min: Vec3,
    pub max: Vec3,
    pub vertices: usize,
    /// Edges with one triangle (holes) and with more than two.
    pub open_edges: usize,
    pub odd_edges: usize,
    /// The pictures, as (what, width, height).
    pub pictures: Vec<(&'static str, usize, usize)>,
    /// Seconds spent reading the file, decoding its pictures, and building the tree.
    pub times: [f64; 3],
    checks: OnceLock<Checks>,
    lattice: Lattice,
}

/// Lattice points per side of a block (blocks are made when first needed).
const BLOCK: usize = 8;
/// Not worked out yet (a NaN no sum gives).
const UNKNOWN: u32 = u32::MAX;

/// Winding numbers kept on a coarse lattice of points (see the module's notes).
struct Lattice {
    origin: Vec3,
    step: f32,
    /// Points per side.
    dims: [usize; 3],
    blocks: Vec<OnceLock<Box<[AtomicU32]>>>,
}

impl Lattice {
    fn new(min: Vec3, max: Vec3) -> Lattice {
        let step = ((max - min).length() / 400.0).max(1e-6);
        let origin = min - Vec3::splat(step);
        let dims = [0, 1, 2].map(|a| ((max[a] - min[a]) / step).ceil() as usize + 3);
        let nb = dims.iter().map(|d| d.div_ceil(BLOCK)).product();
        Lattice { origin, step, dims, blocks: (0..nb).map(|_| OnceLock::new()).collect() }
    }

    /// The lattice point nearest `q` (None outside the lattice).
    fn nearest(&self, q: Vec3) -> Option<([usize; 3], Vec3)> {
        let f = (q - self.origin) / self.step;
        let i = [f.x.round(), f.y.round(), f.z.round()];
        if (0..3).any(|a| !(i[a] >= 0.0 && (i[a] as usize) < self.dims[a])) {
            return None;
        }
        let i = i.map(|v| v as usize);
        Some((i, self.origin + Vec3::new(i[0] as f32, i[1] as f32, i[2] as f32) * self.step))
    }

    fn slot(&self, i: [usize; 3]) -> &AtomicU32 {
        let b = [0, 1, 2].map(|a| i[a] / BLOCK);
        let nb = [0, 1, 2].map(|a| self.dims[a].div_ceil(BLOCK));
        let block = self.blocks[(b[2] * nb[1] + b[1]) * nb[0] + b[0]].get_or_init(|| (0..BLOCK * BLOCK * BLOCK).map(|_| AtomicU32::new(UNKNOWN)).collect());
        let l = [0, 1, 2].map(|a| i[a] % BLOCK);
        &block[(l[2] * BLOCK + l[1]) * BLOCK + l[0]]
    }
}

thread_local! {
    /// The triangle nearest the last point asked about on this thread: the
    /// next point is usually close by, and starting from it cuts the search.
    static LAST: std::cell::Cell<(usize, u32)> = const { std::cell::Cell::new((0, 0)) };
}

impl std::fmt::Debug for MeshSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The digest, not the triangles: shape fingerprints print primitives.
        write!(f, "MeshSource({} {:?} {} triangles)", self.digest, self.node, self.tris.len())
    }
}

impl PartialEq for MeshSource {
    fn eq(&self, o: &MeshSource) -> bool {
        self.digest == o.digest && self.node == o.node
    }
}

/// Sources made in this run, by file and node: every command reads the scene
/// several times, and a million triangles take a second to sort.
#[allow(clippy::type_complexity)]
static MADE: Mutex<Vec<((String, Option<String>), Arc<MeshSource>)>> = Mutex::new(Vec::new());

/// The source for the file `digest` (bytes `bytes`, called `name` in
/// messages), cut to `node`: made once per run.
pub fn load(digest: &str, name: &str, bytes: &[u8], node: Option<&str>) -> Result<Arc<MeshSource>> {
    let key = (digest.to_string(), node.map(str::to_string));
    if let Some((_, s)) = MADE.lock().unwrap().iter().find(|(k, _)| *k == key) {
        return Ok(s.clone());
    }
    let s = Arc::new(MeshSource::new(name, digest, bytes, node)?);
    if std::env::var_os("CODETO3D_TIMES").is_some() {
        eprintln!(
            "  mesh file {name}: {} triangles, read in {:.2} s, pictures {:.2} s, tree {:.2} s",
            s.triangles(),
            s.times[0],
            s.times[1],
            s.times[2]
        );
    }
    let mut made = MADE.lock().unwrap();
    if made.len() >= 4 {
        made.remove(0);
    }
    made.push((key, s.clone()));
    Ok(s)
}

impl MeshSource {
    /// What `inspect` reports about the source: its counts, box, pictures,
    /// whether it is closed, and warnings where inside and outside may be
    /// guessed wrong.
    pub fn report(&self) -> serde_json::Value {
        let c = self.checks();
        let r3 = |v: Vec3| v.to_array().map(|x| (x as f64 * 10000.0).round() / 10000.0);
        let mut warnings = Vec::new();
        if self.open_edges > 0 || self.odd_edges > 0 {
            warnings.push(format!(
                "not closed ({} edges with one triangle, {} shared by more than two): inside and outside come from the winding number, which closes holes along a smooth patch",
                self.open_edges, self.odd_edges
            ));
        }
        if c.crossings > 0 {
            warnings.push(format!(
                "{} pairs of triangles cut through each other: where they overlap the solid is what the surface wraps around more than halfway (both parts count as inside)",
                c.crossings
            ));
        }
        if c.unclear > 0.01 {
            warnings.push(format!(
                "at {:.1}% of spots just off the surface, inside and outside are unclear (holes, sheets with no inside, or triangles facing inward): check the shape with render --source field",
                c.unclear * 100.0
            ));
        }
        let mut v = serde_json::json!({
            "file": self.name,
            "triangles": self.triangles(),
            "points": self.vertices,
            "bounds": { "min": r3(self.min), "max": r3(self.max), "size": r3(self.max - self.min) },
            "closed": self.closed(),
            "openEdges": self.open_edges,
            "crossingTriangles": c.crossings,
            "unclearShare": (c.unclear as f64 * 1000.0).round() / 1000.0,
            "pictures": self.pictures.iter().map(|(k, w, h)| serde_json::json!({ "kind": k, "width": w, "height": h })).collect::<Vec<_>>(),
            "look": self.has_look(),
        });
        if let Some(n) = &self.node {
            v["node"] = serde_json::json!(n);
        }
        if self.odd_edges > 0 {
            v["edgesSharedByMore"] = serde_json::json!(self.odd_edges);
        }
        if !warnings.is_empty() {
            v["warnings"] = serde_json::json!(warnings);
        }
        v
    }
}

/// Ranges of the triangle list bigger than this are split between threads.
const PARALLEL: usize = 16384;

/// Nodes a tree over `n` triangles takes (halves split at the middle).
fn node_count(n: usize) -> usize {
    if n <= LEAF {
        1
    } else {
        1 + node_count(n / 2) + node_count(n - n / 2)
    }
}

/// Builds the tree over `order` (triangle numbers, sorted in place) into
/// `nodes` (exactly `node_count(order.len())` of them, the first at `at`).
/// `first`: where `order` starts in the whole list.
fn build(nodes: &mut [Node], at: u32, order: &mut [u32], first: u32, tris: &[[Vec3; 3]], mids: &[Vec3]) {
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for &t in order.iter() {
        for v in &tris[t as usize] {
            lo = lo.min(*v);
            hi = hi.max(*v);
        }
    }
    let n = order.len();
    if n <= LEAF {
        let (mut sn, mut area, mut c) = (Vec3::ZERO, 0.0f32, Vec3::ZERO);
        for &t in order.iter() {
            let [a, b, cc] = tris[t as usize];
            let x = (b - a).cross(cc - a) * 0.5;
            let ar = x.length();
            sn += x;
            area += ar;
            c += mids[t as usize] * ar;
        }
        let c = if area > 0.0 { c / area } else { (lo + hi) * 0.5 };
        let r = order.iter().flat_map(|&t| tris[t as usize]).map(|v| v.distance(c)).fold(0.0f32, f32::max);
        nodes[0] = Node { lo, hi, c, r, n: sn, first, count: n as u32, right: 0 };
        return;
    }
    // Halve along the longest side of the box around the middles.
    let (mut clo, mut chi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for &t in order.iter() {
        clo = clo.min(mids[t as usize]);
        chi = chi.max(mids[t as usize]);
    }
    let ext = chi - clo;
    let axis = if ext.x >= ext.y && ext.x >= ext.z { 0 } else if ext.y >= ext.z { 1 } else { 2 };
    let m = n / 2;
    // Ties by triangle number, so the order never depends on the sort.
    order.select_nth_unstable_by(m, |&x, &y| mids[x as usize][axis].total_cmp(&mids[y as usize][axis]).then(x.cmp(&y)));
    let left_nodes = node_count(m);
    let (this, rest) = nodes.split_at_mut(1);
    let (left, right) = rest.split_at_mut(left_nodes);
    let (lo_order, hi_order) = order.split_at_mut(m);
    let right_at = at + 1 + left_nodes as u32;
    if n > PARALLEL {
        crate::par::join(
            || build(left, at + 1, lo_order, first, tris, mids),
            || build(right, right_at, hi_order, first + m as u32, tris, mids),
        );
    } else {
        build(left, at + 1, lo_order, first, tris, mids);
        build(right, right_at, hi_order, first + m as u32, tris, mids);
    }
    let (a, b) = (left[0], right[0]);
    let (wa, wb) = (a.n.length().max(1e-30), b.n.length().max(1e-30));
    // The area-weighted middle (by the length of the summed normals: close
    // enough, and the radius below holds whatever middle is picked).
    let c = (a.c * wa + b.c * wb) / (wa + wb);
    let by_children = (a.c.distance(c) + a.r).max(b.c.distance(c) + b.r);
    // The farthest corner of the box from the middle.
    let by_box = (c - lo).abs().max((hi - c).abs()).length();
    this[0] = Node { lo, hi, c, r: by_children.min(by_box), n: a.n + b.n, first: 0, count: 0, right: right_at };
}

/// The solid angle of triangle abc seen from the origin, signed (positive
/// when the origin is behind it: on the side its normal points away from).
#[inline]
fn solid_angle(a: Vec3, b: Vec3, c: Vec3) -> f32 {
    let (la, lb, lc) = (a.length(), b.length(), c.length());
    let det = a.dot(b.cross(c));
    let den = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
    2.0 * det.atan2(den)
}

impl MeshSource {
    fn new(name: &str, digest: &str, bytes: &[u8], node: Option<&str>) -> Result<MeshSource> {
        let t = crate::Watch::start();
        let FileMesh { positions, mut normals, uvs, colors, triangles, tri_material, materials } = crate::glb_read::read_source(bytes, node)?;
        if positions.iter().any(|p| !p.is_finite()) {
            return Err(Error("the file has points that are not finite numbers".into()));
        }
        // Drop triangles with no area: they add nothing and only cost.
        let keep: Vec<usize> = (0..triangles.len())
            .filter(|&i| {
                let [a, b, c] = triangles[i].map(|k| positions[k as usize]);
                (b - a).cross(c - a).length_squared() > 0.0
            })
            .collect();
        if keep.is_empty() {
            return Err(Error(match node {
                Some(n) => format!("the node {n:?} has no triangles"),
                None => "the file has no triangles (no mesh in its scene)".into(),
            }));
        }
        let tri_idx: Vec<[u32; 3]> = keep.iter().map(|&i| triangles[i]).collect();
        let tri_mat: Vec<u32> = keep.iter().map(|&i| tri_material[i]).collect();
        let tri_pos: Vec<[Vec3; 3]> = tri_idx.iter().map(|t| t.map(|k| positions[k as usize])).collect();
        // Corners with no normal in the file: the area-weighted normals of their triangles.
        if normals.iter().any(|n| *n == Vec3::ZERO) {
            let mut acc = vec![Vec3::ZERO; positions.len()];
            for (t, p) in tri_idx.iter().zip(&tri_pos) {
                let n = (p[1] - p[0]).cross(p[2] - p[0]);
                for &k in t {
                    acc[k as usize] += n;
                }
            }
            for (n, a) in normals.iter_mut().zip(acc) {
                if *n == Vec3::ZERO {
                    *n = a.normalize_or(Vec3::Y);
                }
            }
        }
        // Tangents from the texture coordinates (for the normal map).
        let mut tan = vec![Vec3::ZERO; positions.len()];
        let mut bit = vec![Vec3::ZERO; positions.len()];
        let mut density = Vec::with_capacity(tri_idx.len());
        for (t, p) in tri_idx.iter().zip(&tri_pos) {
            let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
            let uv = t.map(|k| uvs[k as usize]);
            let (d1, d2) = (uv[1] - uv[0], uv[2] - uv[0]);
            let det = d1.x * d2.y - d2.x * d1.y;
            let area = e1.cross(e2).length();
            density.push(if area > 0.0 { (det.abs() / area).sqrt() } else { 0.0 });
            if det.abs() < 1e-20 {
                continue;
            }
            let r = 1.0 / det;
            let tv = (e1 * d2.y - e2 * d1.y) * r;
            let bv = (e2 * d1.x - e1 * d2.x) * r;
            for &k in t {
                tan[k as usize] += tv;
                bit[k as usize] += bv;
            }
        }
        let tangents: Vec<Vec4> = (0..positions.len())
            .map(|i| {
                let n = normals[i];
                let t = (tan[i] - n * n.dot(tan[i])).normalize_or_zero();
                let t = if t == Vec3::ZERO { n.any_orthonormal_vector() } else { t };
                let w = if n.cross(t).dot(bit[i]) < 0.0 { -1.0 } else { 1.0 };
                t.extend(w)
            })
            .collect();
        // Edges, with corners welded by position (a seam in the pictures
        // splits a point in two, but not the surface).
        let mut weld_of = std::collections::HashMap::<[u32; 3], u32>::with_capacity(positions.len());
        let weld: Vec<u32> = positions
            .iter()
            .map(|p| {
                let n = weld_of.len() as u32;
                *weld_of.entry(p.to_array().map(f32::to_bits)).or_insert(n)
            })
            .collect();
        let welded_idx: Vec<[u32; 3]> = tri_idx.iter().map(|t| t.map(|k| weld[k as usize])).collect();
        let (open_edges, odd_edges) = {
            let mut edges: Vec<u64> = Vec::with_capacity(welded_idx.len() * 3);
            for t in &welded_idx {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    if a != b {
                        edges.push(((a.min(b) as u64) << 32) | a.max(b) as u64);
                    }
                }
            }
            edges.sort_unstable();
            let (mut open, mut odd, mut i) = (0, 0, 0);
            while i < edges.len() {
                let mut j = i + 1;
                while j < edges.len() && edges[j] == edges[i] {
                    j += 1;
                }
                match j - i {
                    1 => open += 1,
                    2 => {}
                    _ => odd += 1,
                }
                i = j;
            }
            (open, odd)
        };
        let t_read = t.secs();

        // The pictures, decoded side by side.
        let t = crate::Watch::start();
        let mut pictures = Vec::new();
        let decode = |b: &Option<Vec<u8>>| -> Result<Option<Tex>> { b.as_deref().map(Tex::decode).transpose() };
        let mut mats = Vec::new();
        for m in &materials {
            let FileMaterial { base_factor, metallic, roughness, normal_scale, .. } = *m;
            let (base, (rough_metal, normal)) = crate::par::join(|| decode(&m.base), || crate::par::join(|| decode(&m.rough_metal), || decode(&m.normal)));
            let (base, rough_metal, normal) = (base?, rough_metal?, normal?);
            for (what, tx) in [("baseColor", &base), ("metallicRoughness", &rough_metal), ("normal", &normal)] {
                if let Some(tx) = tx {
                    let (w, h) = tx.size();
                    pictures.push((what, w, h));
                }
            }
            mats.push(SourceMaterial { base_factor: base_factor.truncate(), metallic, roughness, normal_scale, base, rough_metal, normal });
        }
        let t_pics = t.secs();

        // The tree.
        let t = crate::Watch::start();
        let mids: Vec<Vec3> = tri_pos.iter().map(|p| (p[0] + p[1] + p[2]) / 3.0).collect();
        let mut order: Vec<u32> = (0..tri_pos.len() as u32).collect();
        let mut nodes = vec![Node::default(); node_count(order.len())];
        build(&mut nodes, 0, &mut order, 0, &tri_pos, &mids);
        fn pick<T: Copy>(order: &[u32], v: &[T]) -> Vec<T> {
            order.iter().map(|&i| v[i as usize]).collect()
        }
        let tris = pick(&order, &tri_pos);
        let corners = pick(&order, &tri_idx);
        let welded = pick(&order, &welded_idx);
        let tri_material = pick(&order, &tri_mat);
        let density = pick(&order, &density);
        let t_tree = t.secs();
        let (min, max) = (nodes[0].lo, nodes[0].hi);
        Ok(MeshSource {
            name: name.to_string(),
            node: node.map(str::to_string),
            digest: digest.to_string(),
            tris,
            corners,
            welded,
            tri_material,
            density,
            nodes,
            normals,
            uvs,
            tangents,
            colors,
            materials: mats,
            min,
            max,
            vertices: weld_of.len(),
            open_edges,
            odd_edges,
            pictures,
            times: [t_read, t_pics, t_tree],
            checks: OnceLock::new(),
            lattice: Lattice::new(min, max),
        })
    }

    pub fn triangles(&self) -> usize {
        self.tris.len()
    }

    /// Whether the surface is closed: every edge has exactly two triangles.
    pub fn closed(&self) -> bool {
        self.open_edges == 0 && self.odd_edges == 0
    }

    /// Whether it has a look of its own to carry over: pictures, corner
    /// colors, or a material color other than white.
    pub fn has_look(&self) -> bool {
        self.colors.is_some() || self.materials.iter().any(|m| m.base.is_some() || m.rough_metal.is_some() || m.normal.is_some() || m.base_factor != Vec3::ONE)
    }

    /// The nearest triangle to `q` among those `ok` accepts: its squared
    /// distance, its place in the tree's order and the nearest point's
    /// weights on its corners. None when `ok` accepts none.
    fn nearest_by(&self, q: Vec3, ok: impl Fn(usize) -> bool) -> Option<(f32, usize, [f32; 3])> {
        self.nearest_from(q, ok, None)
    }

    /// `nearest_by`, starting from triangle `start` (any triangle `ok`
    /// accepts): the same answer, found sooner when it is near.
    fn nearest_from(&self, q: Vec3, ok: impl Fn(usize) -> bool, start: Option<usize>) -> Option<(f32, usize, [f32; 3])> {
        let box_d2 = |n: &Node| (n.lo - q).max(q - n.hi).max(Vec3::ZERO).length_squared();
        let mut best: Option<(f32, usize, [f32; 3])> = None;
        let mut best_d2 = f32::INFINITY;
        if let Some(k) = start.filter(|&k| k < self.tris.len()) {
            let t = &self.tris[k];
            let (p, w) = crate::prim::closest_on_triangle(q, t[0], t[1], t[2]);
            best_d2 = p.distance_squared(q);
            best = Some((best_d2, k, w));
        }
        // Each box waiting with its distance, so none is measured twice.
        let mut stack = [(0u32, 0.0f32); 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let (at, bd) = stack[top];
            if bd >= best_d2 {
                continue;
            }
            let n = &self.nodes[at as usize];
            if n.count > 0 {
                for k in n.first as usize..(n.first + n.count) as usize {
                    if !ok(k) {
                        continue;
                    }
                    let t = &self.tris[k];
                    let (p, w) = crate::prim::closest_on_triangle(q, t[0], t[1], t[2]);
                    let d2 = p.distance_squared(q);
                    // Ties go to the lower number, whichever was found first.
                    if d2 < best_d2 || (d2 == best_d2 && best.is_some_and(|b| k < b.1)) {
                        best_d2 = d2;
                        best = Some((d2, k, w));
                    }
                }
            } else {
                let (c0, c1) = (at + 1, n.right);
                let (d0, d1) = (box_d2(&self.nodes[c0 as usize]), box_d2(&self.nodes[c1 as usize]));
                let ((near, dn), (far, df)) = if d0 <= d1 { ((c0, d0), (c1, d1)) } else { ((c1, d1), (c0, d0)) };
                if top + 2 <= stack.len() {
                    if df < best_d2 {
                        stack[top] = (far, df);
                        top += 1;
                    }
                    if dn < best_d2 {
                        stack[top] = (near, dn);
                        top += 1;
                    }
                }
            }
        }
        best
    }

    /// Distance from `q` to the nearest triangle.
    pub fn unsigned(&self, q: Vec3) -> f32 {
        let id = self as *const MeshSource as usize;
        let start = LAST.with(|l| {
            let (who, k) = l.get();
            (who == id).then_some(k as usize)
        });
        let b = self.nearest_from(q, |_| true, start).expect("a source has triangles");
        LAST.with(|l| l.set((id, b.1 as u32)));
        b.0.sqrt()
    }

    /// The winding number at `q`, from the lattice when it can be (see the
    /// module's notes): the lattice point's number plus the triangles crossed
    /// on the way.
    pub fn winding_fast(&self, q: Vec3) -> f32 {
        let Some((i, g)) = self.lattice.nearest(q) else { return self.winding(q) };
        let slot = self.lattice.slot(i);
        let wg = match slot.load(Ordering::Relaxed) {
            UNKNOWN => {
                let w = self.winding(g);
                slot.store(w.to_bits(), Ordering::Relaxed);
                w
            }
            b => f32::from_bits(b),
        };
        let w = wg + self.crossed(g, q);
        if (w - 0.5).abs() > UNCLEAR {
            w
        } else {
            self.winding(q)
        }
    }

    /// The triangles the segment from `a` to `b` passes through, counted +1
    /// going in (against the triangle's normal) and -1 going out.
    fn crossed(&self, a: Vec3, b: Vec3) -> f32 {
        let d = b - a;
        if d == Vec3::ZERO {
            return 0.0;
        }
        let inv = d.recip();
        let mut sum = 0i32;
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let i = stack[top] as usize;
            let n = &self.nodes[i];
            // The segment's stretch inside the box (slabs), within 0..1.
            let t0 = (n.lo - a) * inv;
            let t1 = (n.hi - a) * inv;
            let near = t0.min(t1).max_element().max(0.0);
            let far = t0.max(t1).min_element().min(1.0);
            if !(near <= far) {
                continue;
            }
            if n.count > 0 {
                for t in &self.tris[n.first as usize..(n.first + n.count) as usize] {
                    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
                    let p = d.cross(e2);
                    let det = e1.dot(p);
                    if det == 0.0 {
                        continue;
                    }
                    let o = a - t[0];
                    let u = o.dot(p) / det;
                    if !(0.0..=1.0).contains(&u) {
                        continue;
                    }
                    let qv = o.cross(e1);
                    let v = d.dot(qv) / det;
                    if v < 0.0 || u + v > 1.0 {
                        continue;
                    }
                    let s = e2.dot(qv) / det;
                    if (0.0..1.0).contains(&s) {
                        // det = e1 . (d x e2) = -d . (e1 x e2): positive going in.
                        sum += if det > 0.0 { 1 } else { -1 };
                    }
                }
            } else if top + 2 <= stack.len() {
                stack[top] = n.right;
                stack[top + 1] = i as u32 + 1;
                top += 2;
            }
        }
        sum as f32
    }

    /// The generalized winding number at `q`: 1 inside a closed surface, 0
    /// outside, in between near a hole (see the module's notes).
    pub fn winding(&self, q: Vec3) -> f32 {
        let mut w = 0.0f32;
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let i = stack[top] as usize;
            let n = &self.nodes[i];
            let d = n.c - q;
            let l2 = d.length_squared();
            if l2 > (BETA * n.r) * (BETA * n.r) {
                // Far: one dipole for the whole box.
                w += d.dot(n.n) / (l2 * l2.sqrt());
                continue;
            }
            if n.count > 0 {
                for t in &self.tris[n.first as usize..(n.first + n.count) as usize] {
                    w += solid_angle(t[0] - q, t[1] - q, t[2] - q);
                }
            } else if top + 2 <= stack.len() {
                stack[top] = n.right;
                stack[top + 1] = i as u32 + 1;
                top += 2;
            }
        }
        w / (4.0 * std::f32::consts::PI)
    }

    /// The signed distance at `q`: negative inside.
    pub fn dist(&self, q: Vec3) -> f32 {
        let u = self.unsigned(q);
        if self.winding_fast(q) > 0.5 {
            -u
        } else {
            u
        }
    }

    /// A range holding the signed distance everywhere in a box of points
    /// (see the module's notes).
    pub fn interval(&self, b: [Interval; 3]) -> Interval {
        let c = Vec3::new(b[0].mid(), b[1].mid(), b[2].mid());
        let r = Vec3::new(b[0].radius(), b[1].radius(), b[2].radius()).length();
        let u = self.unsigned(c);
        let w = self.winding_fast(c);
        if (w - 0.5).abs() > UNCLEAR {
            let d = if w > 0.5 { -u } else { u };
            Interval::new(d - r, d + r)
        } else {
            Interval::new(-(u + r), u + r)
        }
    }

    /// The nearest point of the source surface to `q` (the shape's own
    /// frame), preferring triangles that face along `n` (a stray shell
    /// facing the other way just under the skin is passed over), and how it
    /// looks there. `foot`: how wide the spot is (meters), for reading the
    /// pictures at the right size.
    pub fn look(&self, q: Vec3, n: Vec3, foot: f32) -> Look {
        let face = |k: usize| {
            let t = &self.tris[k];
            (t[1] - t[0]).cross(t[2] - t[0])
        };
        let any = self.nearest_by(q, |_| true).expect("a source has triangles");
        let (d2, k, w) = if n != Vec3::ZERO && face(any.1).dot(n) < 0.0 {
            let reach = any.0.sqrt() + foot * 4.0 + (self.max - self.min).length() * 1e-4;
            match self.nearest_by(q, |k| face(k).dot(n) > 0.0) {
                Some(f) if f.0.sqrt() <= reach => f,
                _ => any,
            }
        } else {
            any
        };
        let c = self.corners[k];
        let mix2 = |v: &[Vec2]| v[c[0] as usize] * w[0] + v[c[1] as usize] * w[1] + v[c[2] as usize] * w[2];
        let mix3 = |v: &[Vec3]| v[c[0] as usize] * w[0] + v[c[1] as usize] * w[1] + v[c[2] as usize] * w[2];
        let uv = mix2(&self.uvs);
        let mut normal = mix3(&self.normals).normalize_or(face(k).normalize_or(Vec3::Y));
        let mat = &self.materials[self.tri_material[k] as usize];
        let mut color = mat.base_factor;
        if let Some(cs) = &self.colors {
            color *= mix3(cs);
        }
        let (mut roughness, mut metallic) = (mat.roughness, mat.metallic);
        // How many picture pixels the spot covers, per pixel of picture size.
        let spread = foot * self.density[k];
        if let Some(t) = &mat.base {
            color *= t.at(uv, spread * t.size().0 as f32, lut_linear());
        }
        if let Some(t) = &mat.rough_metal {
            let v = t.at(uv, spread * t.size().0 as f32, lut_unit());
            roughness *= v.y;
            metallic *= v.z;
        }
        if let Some(t) = &mat.normal {
            let v = t.at(uv, spread * t.size().0 as f32, lut_unit()) * 2.0 - Vec3::ONE;
            let tg = c.map(|i| self.tangents[i as usize]);
            let tv = (tg[0].truncate() * w[0] + tg[1].truncate() * w[1] + tg[2].truncate() * w[2]).normalize_or_zero();
            let tt = (tv - normal * normal.dot(tv)).normalize_or_zero();
            if tt != Vec3::ZERO {
                let bt = normal.cross(tt) * tg[0].w;
                let frame = Mat3::from_cols(tt, bt, normal);
                let ts = Vec3::new(v.x * mat.normal_scale, v.y * mat.normal_scale, v.z.max(0.05));
                normal = (frame * ts).normalize_or(normal);
            }
        }
        Look { dist: d2.sqrt(), color, roughness: roughness.clamp(0.0, 1.0), metallic: metallic.clamp(0.0, 1.0), normal }
    }

    /// Triangles that cut through each other, and where inside and outside
    /// are unclear (worked out once, when asked: `inspect`).
    pub fn checks(&self) -> &Checks {
        self.checks.get_or_init(|| Checks { crossings: self.crossings(), unclear: self.unclear_share() })
    }

    /// Pairs of triangles (not sharing a corner) that cut through each other.
    fn crossings(&self) -> usize {
        let n = self.tris.len();
        let chunks: Vec<usize> = (0..n.div_ceil(4096)).collect();
        let counts = crate::par::par_map(&chunks, |&c| {
            let mut count = 0;
            let mut stack = [0u32; 64];
            for i in c * 4096..((c + 1) * 4096).min(n) {
                let t = self.tris[i];
                let (lo, hi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
                let wi = self.welded[i];
                let mut top = 1;
                stack[0] = 0;
                while top > 0 {
                    top -= 1;
                    let at = stack[top] as usize;
                    let nd = &self.nodes[at];
                    if nd.lo.cmpgt(hi).any() || nd.hi.cmplt(lo).any() {
                        continue;
                    }
                    if nd.count > 0 {
                        for j in nd.first as usize..(nd.first + nd.count) as usize {
                            // Each pair once, and never neighbors (they meet at a shared corner).
                            if j <= i || self.welded[j].iter().any(|v| wi.contains(v)) {
                                continue;
                            }
                            if tris_cross(&t, &self.tris[j]) {
                                count += 1;
                            }
                        }
                    } else if top + 2 <= stack.len() {
                        stack[top] = nd.right;
                        stack[top + 1] = at as u32 + 1;
                        top += 2;
                    }
                }
            }
            count
        });
        counts.iter().sum()
    }

    /// Of spots a little off the surface on both sides of evenly picked
    /// triangles, the share whose winding number does not clearly say the
    /// side they are on.
    fn unclear_share(&self) -> f32 {
        let n = self.tris.len();
        let spots = n.min(4096);
        let off = (self.max - self.min).length() * 2e-3;
        let picks: Vec<usize> = (0..spots).map(|i| i * n / spots).collect();
        let bad = crate::par::par_map(&picks, |&k| {
            let t = self.tris[k];
            let nn = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
            let mid = (t[0] + t[1] + t[2]) / 3.0;
            // Only where the point just off the surface is nearer this
            // triangle than any other (not in a fold or crease).
            let mut wrong = 0;
            for (s, want_inside) in [(1.0f32, false), (-1.0, true)] {
                let q = mid + nn * (off * s);
                if (self.unsigned(q) - off).abs() > off * 0.05 {
                    continue;
                }
                let w = self.winding(q);
                if (w > 0.5 + UNCLEAR) != want_inside || (w - 0.5).abs() <= UNCLEAR {
                    wrong += 1;
                }
            }
            wrong
        });
        let total: usize = bad.iter().sum();
        total as f32 / (2 * spots) as f32
    }
}

/// Whether two triangles cut through each other: an edge of one passes
/// through the other (touching along a shared plane is not counted).
fn tris_cross(a: &[Vec3; 3], b: &[Vec3; 3]) -> bool {
    let through = |s: Vec3, e: Vec3, t: &[Vec3; 3]| -> bool {
        let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
        let d = e - s;
        let p = d.cross(e2);
        let det = e1.dot(p);
        if det.abs() < 1e-20 {
            return false;
        }
        let inv = 1.0 / det;
        let o = s - t[0];
        let u = o.dot(p) * inv;
        if !(0.0..=1.0).contains(&u) {
            return false;
        }
        let q = o.cross(e1);
        let v = d.dot(q) * inv;
        if v < 0.0 || u + v > 1.0 {
            return false;
        }
        let tt = e2.dot(q) * inv;
        (0.0..=1.0).contains(&tt)
    };
    (0..3).any(|i| through(a[i], a[(i + 1) % 3], b) || through(b[i], b[(i + 1) % 3], a))
}

/// A mesh file of the scene, decoded: what it is called and its bytes.
#[derive(Clone)]
pub struct FileBytes {
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
}

impl std::fmt::Debug for FileBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FileBytes({}, {} bytes)", self.name, self.bytes.len())
    }
}

/// The scene's mesh files, decoded from base64 once per run (by id: the id
/// is the file's digest, see `parse_scene_for`).
pub fn file_bytes(id: &str, data: &str) -> Result<Arc<Vec<u8>>> {
    static DECODED: Mutex<Vec<(String, usize, Arc<Vec<u8>>)>> = Mutex::new(Vec::new());
    if let Some((_, _, b)) = DECODED.lock().unwrap().iter().find(|(i, n, _)| i == id && *n == data.len()) {
        return Ok(b.clone());
    }
    let b = Arc::new(crate::picture::base64_decode(data).ok_or_else(|| Error("the file's bytes are not valid base64".into()))?);
    let mut d = DECODED.lock().unwrap();
    if d.len() >= 4 {
        d.remove(0);
    }
    d.push((id.to_string(), data.len(), b.clone()));
    Ok(b)
}

/// The id a mesh file gets in the scene: a digest of what it holds, so
/// everything kept between commands follows the file's bytes, not its name.
pub fn digest(data: &str) -> String {
    use std::hash::{Hash, Hasher};
    let h = |salt: u8| {
        let mut s = std::collections::hash_map::DefaultHasher::new();
        salt.hash(&mut s);
        data.hash(&mut s);
        s.finish()
    };
    format!("mesh:{:016x}{:016x}", h(1), h(2))
}
