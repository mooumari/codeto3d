//! Machine-readable report about a built scene, so agents can check their work without seeing it.

use glam::{Mat3, Mat4, Vec3};
use serde_json::{json, Value};

use crate::bounds::Aabb;
use crate::material::Materials;
use crate::{transform_matrix, BuiltObject};

/// CODETO3D_TIMES: how long each part of one object's report took, printed
/// as one line when the report is done.
struct Laps {
    on: bool,
    watch: crate::Watch,
    total: crate::Watch,
    laps: Vec<(&'static str, f64)>,
}

impl Laps {
    fn new() -> Self {
        Self { on: std::env::var_os("CODETO3D_TIMES").is_some(), watch: crate::Watch::start(), total: crate::Watch::start(), laps: Vec::new() }
    }

    /// The time since the last lap goes to `what`.
    fn lap(&mut self, what: &'static str) {
        if self.on {
            let t = self.watch.secs();
            if t >= 0.005 {
                self.laps.push((what, t));
            }
            self.watch = crate::Watch::start();
        }
    }

    fn print(&self, path: &str) {
        if self.on {
            let parts: Vec<String> = self.laps.iter().map(|(w, t)| format!("{w} {t:.2}")).collect();
            eprintln!("inspect  {:6.2} s  {path}  ({})", self.total.secs(), parts.join(", "));
        }
    }
}

fn r(v: f32) -> f64 {
    ((v as f64) * 10_000.0).round() / 10_000.0
}

fn v3(v: Vec3) -> Value {
    json!([r(v.x), r(v.y), r(v.z)])
}

/// Four significant digits: small lengths like voxel sizes keep their detail.
/// How far the mesh strays from the exact shape (object space), when that is
/// more than twice its tolerance and more than a cell: what a triangle budget
/// forced. Read at a few spots of every triangle.
fn budget_strain(obj: &BuiltObject) -> Option<f32> {
    let m = &obj.mesh;
    let mut probe = obj.field.probe();
    let mut worst = 0.0f32;
    // Shells laid into each other (thin parts, tubes and drawings made on
    // their own) run inside the rest where they meet: only points outside
    // the shape count there.
    let shells = !obj.joined.is_empty();
    for t in m.indices.chunks_exact(3) {
        let q = [0, 1, 2].map(|k| glam::Vec3::from(m.positions[t[k] as usize]));
        let mid = (q[0] + q[1] + q[2]) / 3.0;
        for p in [mid, (q[0] + q[1]) * 0.5, (q[1] + q[2]) * 0.5, (q[2] + q[0]) * 0.5] {
            let d = probe.sample(p).d;
            worst = worst.max(if shells { d } else { d.abs() });
        }
    }
    (worst > 2.0 * obj.tolerance && worst > obj.field.cell_size()).then_some(worst)
}

/// A length for people: millimeters under a centimeter, else centimeters.
fn length(m: f32) -> String {
    if m < 0.01 { format!("{:.1} mm", m * 1000.0) } else { format!("{:.1} cm", m * 100.0) }
}

pub(crate) fn sig(v: f32) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v as f64;
    }
    let scale = 10f64.powi(3 - (v.abs() as f64).log10().floor() as i32);
    ((v as f64) * scale).round() / scale
}

fn r3(v: Vec3) -> [f64; 3] {
    [r(v.x), r(v.y), r(v.z)]
}

fn bounds_json(b: &Aabb) -> Value {
    if b.is_empty() {
        return Value::Null;
    }
    json!({ "min": v3(b.min), "max": v3(b.max), "size": v3(b.size()), "center": v3(b.center()) })
}

/// Parts of a shape tree too thin for the voxel grid: walls under 2 voxels get
/// ragged edges and holes, round parts under 1 voxel across vanish or break.
/// Walks the IR generically, so every op with children is covered.
/// `textured`: paint goes into baked pictures, so thin painted lines are fine.
/// `thin_walls`: whether the built shape has walls under 1.5 cells. A box thin
/// by its written size need not make a thin plate: a cutter (the slab that cuts
/// text letters to depth), or a plate sunk half into a board, leaves only a low
/// bump; its warning is kept only when such walls are there.
pub fn thin_details(
    shape: &crate::ir::Node,
    defs: &std::collections::BTreeMap<String, crate::ir::Node>,
    voxel: f32,
    textured: bool,
    thin_walls: impl FnOnce() -> bool,
) -> Vec<String> {
    #[allow(clippy::too_many_arguments)]
    fn walk(v: &Value, defs: &Value, scale: [f32; 3], name: Option<&str>, voxel: f32, out: &mut Vec<String>, depth: u32, paint: bool, tip: bool) {
        if depth > 64 {
            return;
        }
        match v {
            Value::Array(a) => a.iter().for_each(|x| walk(x, defs, scale, name, voxel, out, depth + 1, paint, tip)),
            Value::Object(o) => {
                let name = o.get("name").and_then(|n| n.as_str()).or(name);
                let op = o.get("op").and_then(|x| x.as_str()).unwrap_or("");
                let f = |k: &str| o.get(k).and_then(|x| x.as_f64()).map(|x| x as f32);
                let vec3 = |k: &str| {
                    o.get(k).and_then(|x| x.as_array()).filter(|a| a.len() == 3).map(|a| {
                        let g = |i: usize| a[i].as_f64().unwrap_or(1.0) as f32;
                        [g(0), g(1), g(2)]
                    })
                };
                // The stretch of the thinnest axis: a round part is only as thick
                // as its most squashed direction.
                let least = scale.iter().fold(f32::INFINITY, |a, b| a.min(*b));
                let at = || name.map(|n| format!(" in part {n:?}")).unwrap_or_default();
                // (what, size across as written, size across after scaling, minimum in voxels)
                let round = |what: &'static str, d: f32, min: f32| (what, d, d * least, min);
                let per_axis = |what: &'static str, s: [f32; 3], k: f32, min: f32| {
                    let written = s.iter().fold(f32::INFINITY, |a, b| a.min(*b)) * k;
                    let real = (0..3).map(|i| s[i] * k * scale[i]).fold(f32::INFINITY, f32::min);
                    (what, written, real, min)
                };
                let check: Option<(&str, f32, f32, f32)> = match op {
                    "shell" => f("thickness").map(|t| round("shell wall", t, 2.0)),
                    // A tapered capsule ends in a point on purpose (a claw, a horn):
                    // only its thick end has to show. The pieces of a tube that
                    // tapers to a point are all let off when the tube's thick
                    // end shows (`tip`).
                    "capsule" if tip => None,
                    "capsule" => f("radius").map(|r| round("width (twice the radius)", r.max(f("radiusEnd").unwrap_or(0.0)) * 2.0, 1.0)),
                    "sphere" | "cylinder" => f("radius").map(|r| round("width (twice the radius)", r * 2.0, 1.0)),
                    "torus" => f("minorRadius").map(|r| round("torus tube", r * 2.0, 1.0)),
                    // A thin box is a plate: under 1.5 voxels it comes out ragged,
                    // with dark blotches (a 1-voxel plate keeps 2 000 triangles).
                    "box" => vec3("size").map(|s| per_axis("box side", s, 1.0, 1.5)),
                    "ellipsoid" => vec3("radii").map(|r| per_axis("ellipsoid", r, 2.0, 1.0)),
                    _ => None,
                };
                // The size told is the one after scaling, with the written one beside it.
                let told = |size: f32, real: f32| {
                    if (real - size).abs() > size * 0.01 {
                        format!("{} after scaling ({} as written)", sig(real), sig(size))
                    } else {
                        sig(size).to_string()
                    }
                };
                if let (true, Some((what, size, real, _))) = (paint, check) {
                    // A painted line only needs to cross a grid cell to show.
                    let across = real / voxel;
                    if across < 1.0 && size > 0.0 {
                        out.push(format!(
                            "paint region {op}{}: {what} {} is {:.1} voxels across (voxel {}); painted lines thinner than a voxel break up or vanish in places. Make them at least 1.5 voxels wide, or lower this object's voxelSize",
                            at(),
                            told(size, real),
                            across,
                            sig(voxel),
                        ));
                    }
                } else if let Some((what, size, real, min)) = check {
                    let across = real / voxel;
                    if across < min && size > 0.0 {
                        out.push(format!(
                            "{op}{}: {what} {} is {:.1} voxels across (voxel {}); {}",
                            at(),
                            told(size, real),
                            across,
                            sig(voxel),
                            if op == "shell" {
                                "walls this thin get ragged edges and holes. Keep walls at least 2 voxels thick: thicken, or lower this object's voxelSize"
                            } else if op == "box" {
                                "a plate this thin gets ragged edges, holes and dark blotches. Make it at least 2 voxels thick, or lower this object's voxelSize"
                            } else {
                                "it may vanish or break up. Make it bigger, or lower this object's voxelSize"
                            }
                        ));
                    }
                }
                // Scales multiply axis by axis. A turn mixes the axes, so past
                // one the outer stretch counts as its least on every axis.
                let scale = if op == "transform" {
                    let turned = vec3("rotate").is_some_and(|r| r.iter().any(|a| a.rem_euclid(360.0) > 1e-3));
                    let outer = if turned { [least; 3] } else { scale };
                    let own = vec3("scale").unwrap_or([1.0; 3]);
                    [outer[0] * own[0].abs(), outer[1] * own[1].abs(), outer[2] * own[2].abs()]
                } else {
                    scale
                };
                // A tube (a union of capsules end to end) that tapers: its thin
                // end is a point on purpose when its thick end shows.
                let tip = tip
                    || (op == "union"
                        && o.get("children").and_then(|c| c.as_array()).is_some_and(|cs| {
                            let caps: Vec<(f32, Option<f32>)> = cs
                                .iter()
                                .filter(|c| c.get("op").and_then(|x| x.as_str()) == Some("capsule"))
                                .filter_map(|c| {
                                    let g = |k: &str| c.get(k).and_then(|x| x.as_f64()).map(|x| x as f32);
                                    Some((g("radius")?, g("radiusEnd")))
                                })
                                .collect();
                            caps.len() == cs.len()
                                && caps.len() >= 2
                                && caps.iter().any(|c| c.1.is_some())
                                && caps.iter().map(|c| c.0.max(c.1.unwrap_or(0.0))).fold(0.0, f32::max) * 2.0 * scale.iter().fold(f32::INFINITY, |a, b| a.min(*b)) >= voxel
                        }));
                if op == "ref" {
                    if let Some(d) = o.get("def").and_then(|d| d.as_str()).and_then(|d| defs.get(d)) {
                        walk(d, defs, scale, name, voxel, out, depth + 1, paint, tip);
                    }
                }
                for (k, x) in o {
                    // A paint region only colors the surface: it is checked as lines.
                    if k != "name" {
                        walk(x, defs, scale, name, voxel, out, depth + 1, paint || ((op == "paint" || op == "picture") && k == "region"), tip);
                    }
                }
            }
            _ => {}
        }
    }
    let (Ok(v), Ok(d)) = (serde_json::to_value(shape), serde_json::to_value(defs)) else { return Vec::new() };
    let mut out = Vec::new();
    walk(&v, &d, [1.0; 3], None, voxel, &mut out, 0, false, false);
    if textured {
        out.retain(|w| !w.starts_with("paint region"));
    }
    if out.iter().any(|w| w.starts_with("box")) && !thin_walls() {
        out.retain(|w| !w.starts_with("box"));
    }
    out.sort();
    out.dedup();
    if out.len() > 5 {
        let more = out.len() - 5;
        out.truncate(5);
        out.push(format!("... and {more} more parts thinner than the voxel grid can show"));
    }
    out
}

/// One connected piece of a mesh.
struct Piece {
    triangles: usize,
    /// World-space bounds.
    bounds: Aabb,
    /// Signed volume in world space: negative for a closed surface facing
    /// inward, a hollow space sealed inside the solid.
    volume: f64,
    /// Some of its surface is see-through (a hollow space behind glass can be seen).
    see_through: bool,
    /// The point of its surface nearest the middle of its bounds (to say which
    /// part it is on; the middle itself may be in the air, like a ring's).
    spot: Vec3,
    /// A few of its corners, spread over it (world space).
    samples: Vec<Vec3>,
}

/// A triangle's share of a closed surface's volume: the tetrahedron it makes
/// with `origin`. Measured from a point near the object and in double
/// precision: from the world's middle, small things far away lose all their
/// digits (1.2 cm letters 3 m out came out 200 times too big, or negative).
fn signed_volume(a: Vec3, b: Vec3, c: Vec3, origin: Vec3) -> f64 {
    let (a, b, c) = ((a - origin).as_dvec3(), (b - origin).as_dvec3(), (c - origin).as_dvec3());
    a.dot(b.cross(c)) / 6.0
}

/// Connected pieces of a mesh, largest first. `wpos` are world-space positions;
/// `flip` is -1 when the world transform mirrors (reversing triangle winding).
/// `clear`: per vertex, whether its material is see-through.
fn components(indices: &[u32], wpos: &[Vec3], flip: f64, clear: &[bool], joined: &[[u32; 2]]) -> Vec<Piece> {
    let mut parent: Vec<u32> = (0..wpos.len() as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    for t in indices.chunks_exact(3).chain(joined.iter().map(|j| &j[..])) {
        let a = find(&mut parent, t[0]);
        for &o in &t[1..] {
            let b = find(&mut parent, o);
            if a != b {
                parent[b as usize] = a;
            }
        }
    }
    let mut pieces: std::collections::HashMap<u32, Piece> = std::collections::HashMap::new();
    let origin = Aabb::from_points(wpos.iter().copied()).center();
    for t in indices.chunks_exact(3) {
        let (a, b, c) = (wpos[t[0] as usize], wpos[t[1] as usize], wpos[t[2] as usize]);
        let p = pieces.entry(find(&mut parent, t[0])).or_insert(Piece { triangles: 0, bounds: Aabb::EMPTY, volume: 0.0, see_through: false, spot: Vec3::splat(f32::INFINITY), samples: Vec::new() });
        p.triangles += 1;
        p.see_through |= t.iter().any(|&i| clear.get(i as usize).copied().unwrap_or(false));
        p.bounds = p.bounds.union(&Aabb::from_points([a, b, c]));
        p.volume += signed_volume(a, b, c, origin) * flip;
    }
    let mut corners: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for t in indices.chunks_exact(3) {
        let root = find(&mut parent, t[0]);
        corners.entry(root).or_default().extend_from_slice(t);
        if let Some(p) = pieces.get_mut(&root) {
            let c = p.bounds.center();
            for &i in t {
                let v = wpos[i as usize];
                if v.distance_squared(c) < p.spot.distance_squared(c) {
                    p.spot = v;
                }
            }
        }
    }
    for (root, p) in pieces.iter_mut() {
        let c = &corners[root];
        let step = (c.len() / 24).max(1);
        p.samples = c.iter().step_by(step).map(|&i| wpos[i as usize]).collect();
    }
    let mut list: Vec<Piece> = pieces.into_values().collect();
    list.sort_by(|a, b| b.triangles.cmp(&a.triangles).then(a.bounds.min.x.total_cmp(&b.bounds.min.x)));
    list
}

/// (open edges, non-manifold edges, the open edges' end vertices). A closed,
/// clean surface has neither.
fn edge_stats(indices: &[u32]) -> (usize, usize, Vec<u32>) {
    let mut edges: std::collections::HashMap<(u32, u32), u32> = std::collections::HashMap::new();
    for t in indices.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    let open = edges.values().filter(|&&c| c == 1).count();
    let non_manifold = edges.values().filter(|&&c| c > 2).count();
    let mut ends: Vec<u32> = edges.iter().filter(|(_, &c)| c == 1).flat_map(|(&(a, b), _)| [a, b]).collect();
    ends.sort_unstable();
    ends.dedup();
    (open, non_manifold, ends)
}

/// Groups points that lie within `r` of each other (chains count), as lists of indices.
fn clusters(pts: &[Vec3], r: f32) -> Vec<Vec<usize>> {
    let cell = |p: Vec3| (p / r).floor().as_ivec3();
    let mut grid: std::collections::HashMap<glam::IVec3, Vec<usize>> = std::collections::HashMap::new();
    for (i, p) in pts.iter().enumerate() {
        grid.entry(cell(*p)).or_default().push(i);
    }
    let mut seen = vec![false; pts.len()];
    let mut out = Vec::new();
    for s in 0..pts.len() {
        if seen[s] {
            continue;
        }
        seen[s] = true;
        let mut list = vec![s];
        let mut k = 0;
        while k < list.len() {
            let (i, c) = (list[k], cell(pts[list[k]]));
            k += 1;
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        for &j in grid.get(&(c + glam::IVec3::new(dx, dy, dz))).map(|v| v.as_slice()).unwrap_or(&[]) {
                            if !seen[j] && pts[j].distance_squared(pts[i]) <= r * r {
                                seen[j] = true;
                                list.push(j);
                            }
                        }
                    }
                }
            }
        }
        out.push(list);
    }
    out
}

/// "around [center] size [size] in part "name"" for the 3 biggest groups (largest
/// first) of vertex indices into `pos` (object space), plus how many more there are.
fn places<'a>(groups: &[Vec<usize>], pos: &[Vec3], world: &Mat4, part_at: &dyn Fn(Vec3) -> Option<&'a str>) -> String {
    places_n(groups, pos, world, part_at, 3)
}

/// The same for the `n` biggest groups.
fn places_n<'a>(groups: &[Vec<usize>], pos: &[Vec3], world: &Mat4, part_at: &dyn Fn(Vec3) -> Option<&'a str>, n: usize) -> String {
    let mut order: Vec<&Vec<usize>> = groups.iter().collect();
    order.sort_by_key(|g| std::cmp::Reverse(g.len()));
    let list: Vec<String> = order
        .iter()
        .take(n)
        .map(|g| {
            let b = Aabb::from_points(g.iter().map(|&i| world.transform_point3(pos[i])));
            // A vertex of the group (on the surface), nearest the middle.
            let spot = g
                .iter()
                .map(|&i| world.transform_point3(pos[i]))
                .min_by(|p, q| p.distance_squared(b.center()).total_cmp(&q.distance_squared(b.center())))
                .unwrap_or(b.center());
            let at = part_at(spot).map(|n| format!(" in part {n:?}")).unwrap_or_default();
            format!("around {:?} size {:?}{at}", r3(b.center()), r3(b.size()))
        })
        .collect();
    let more = if groups.len() > n { format!(" and {} more", groups.len() - n) } else { String::new() };
    format!("{}{more}", list.join("; "))
}

/// Walls thinner than about 1.5 voxels, wherever they come from (a cup made by
/// subtracting a slightly smaller cylinder): from each vertex, step into the
/// solid along the normal and see whether the other side comes first. Returns the
/// thin areas (vertex lists) and, per area, how thick the wall is there (its
/// middle value).
pub(crate) fn thin_areas(m: &crate::mesh::Mesh, field: &crate::mesh::Field, h: f32) -> Vec<(Vec<usize>, f32)> {
    const STEPS: usize = 6;
    if m.positions.is_empty() || m.normals.len() != m.positions.len() {
        return Vec::new();
    }
    let mut pts = Vec::with_capacity(m.positions.len() * STEPS);
    for (p, n) in m.positions.iter().zip(&m.normals) {
        let (p, n) = (Vec3::from(*p), Vec3::from(*n).normalize_or_zero());
        for k in 1..=STEPS {
            pts.push(p - n * (h * 1.5 * k as f32 / STEPS as f32));
        }
    }
    let mut d = vec![0.0f32; pts.len()];
    field.probe().eval_many(&pts, &mut d);
    // Thin where, past the first step, the field turns positive again (outside).
    let step = h * 1.5 / STEPS as f32;
    let exits: Vec<Option<(Vec3, f32)>> = m
        .positions
        .iter()
        .zip(&m.normals)
        .enumerate()
        .map(|(i, (p, n))| {
            let g = &d[i * STEPS..(i + 1) * STEPS];
            if g[0] >= 0.0 {
                return None;
            }
            let k = (2..STEPS).find(|&k| g[k] > 0.0)?;
            // Where the field crosses zero between the two steps: the far side.
            let s = step * (k as f32 + g[k - 1] / (g[k - 1] - g[k]));
            Some((Vec3::from(*p) - Vec3::from(*n).normalize_or_zero() * s, s))
        })
        .collect();
    // A wall's far side faces straight back (its normal is opposite this one). Where
    // the far side leans away by more than ~10 degrees, the two sides meet at an
    // angle: a sharp edge or tip, which the mesher just blunts a little.
    let e = h * 0.25;
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    let gpts: Vec<Vec3> = exits.iter().flatten().flat_map(|(x, _)| axes.iter().flat_map(move |a| [*x + *a * e, *x - *a * e])).collect();
    let mut gd = vec![0.0f32; gpts.len()];
    field.probe().eval_many(&gpts, &mut gd);
    let mut gi = 0;
    let thin: Vec<bool> = exits
        .iter()
        .zip(&m.normals)
        .map(|(x, n)| {
            if x.is_none() {
                return false;
            }
            let g = &gd[gi * 6..gi * 6 + 6];
            gi += 1;
            let far = Vec3::new(g[0] - g[1], g[2] - g[3], g[4] - g[5]).normalize_or_zero();
            far.dot(-Vec3::from(*n).normalize_or_zero()) > 0.985
        })
        .collect();
    // Tips and sharp edges are thin only in a narrow band, and the mesher just blunts
    // them a little. Holes come from walls thin over an area: keep a thin vertex only
    // when every vertex near it on the same side (within 2 voxels) is thin too.
    let pos: Vec<Vec3> = m.positions.iter().map(|p| Vec3::from(*p)).collect();
    let nrm: Vec<Vec3> = m.normals.iter().map(|n| Vec3::from(*n).normalize_or_zero()).collect();
    let r = h * 2.0;
    let cell = |p: Vec3| (p / r).floor().as_ivec3();
    let mut grid: std::collections::HashMap<glam::IVec3, Vec<u32>> = std::collections::HashMap::new();
    for (i, p) in pos.iter().enumerate() {
        grid.entry(cell(*p)).or_default().push(i as u32);
    }
    let near = |i: usize, f: &mut dyn FnMut(usize)| {
        let c = cell(pos[i]);
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    for &j in grid.get(&(c + glam::IVec3::new(dx, dy, dz))).map(|v| v.as_slice()).unwrap_or(&[]) {
                        let j = j as usize;
                        if j != i && pos[j].distance_squared(pos[i]) <= r * r {
                            f(j);
                        }
                    }
                }
            }
        }
    };
    let core: Vec<bool> = (0..pos.len())
        .map(|i| {
            if !thin[i] {
                return false;
            }
            let mut ok = true;
            near(i, &mut |j| ok &= thin[j] || nrm[j].dot(nrm[i]) < 0.5);
            ok
        })
        .collect();
    // Group the thin vertices that are near each other, so each thin area gets its own place.
    let kept: Vec<usize> = (0..pos.len()).filter(|&i| core[i]).collect();
    let mut areas: Vec<Vec<usize>> = clusters(&kept.iter().map(|&i| pos[i]).collect::<Vec<_>>(), r)
        .into_iter()
        .map(|a| a.into_iter().map(|k| kept[k]).collect())
        .collect();
    areas.retain(|a| a.len() >= 12);
    areas.sort_by_key(|a| std::cmp::Reverse(a.len()));
    areas
        .into_iter()
        .map(|a| {
            let mut s: Vec<f32> = a.iter().filter_map(|&i| exits[i].map(|e| e.1)).collect();
            // The thinnest real wall (a tapered edge's thinnest bits ask too much).
            let t = if s.is_empty() { h } else { crate::mesh::wall_thickness(&mut s) };
            (a, t)
        })
        .collect()
}

/// Walls thinner than 1.5 cells of `h`, and gaps between two parts narrower than
/// that (stacked plates 5 mm apart): from points spread over the surface, step
/// into the solid (and out of it) along the normal and see whether a surface
/// facing back comes first. Points, not the mesh's corners: a simplified flat
/// plate keeps only a few. Returns (walls, gaps): areas as points on the
/// surface, each with the outward normal there and how thick (or wide) it is.
#[allow(clippy::type_complexity)]
pub(crate) fn thin_and_gaps(m: &crate::mesh::Mesh, field: &crate::mesh::Field, h: f32) -> [Vec<(Vec<(Vec3, Vec3)>, f32)>; 2] {
    const STEPS: usize = 8;
    const N: usize = 20000;
    let pts = crate::sanity::surface_points(&m.positions, &m.indices, N);
    if pts.is_empty() {
        return [Vec::new(), Vec::new()];
    }
    let mut probe = field.probe();
    let grad = |probe: &mut crate::mesh::Probe, at: &[Vec3], e: f32| -> Vec<Vec3> {
        let g: Vec<Vec3> = at.iter().flat_map(|p| [Vec3::X, Vec3::Y, Vec3::Z].into_iter().flat_map(move |a| [*p + a * e, *p - a * e])).collect();
        let mut d = vec![0.0f32; g.len()];
        probe.eval_many(&g, &mut d);
        d.chunks_exact(6).map(|v| Vec3::new(v[0] - v[1], v[2] - v[3], v[4] - v[5]).normalize_or_zero()).collect()
    };
    let nrm = grad(&mut probe, &pts, h * 0.1);
    // (Walls under 1.5 cells are what automatic detail goes finer for.)
    let reach = h * 1.5;
    let step = reach / STEPS as f32;
    // How far each area may spread between neighboring points.
    let area: f32 = m
        .indices
        .chunks_exact(3)
        .map(|t| {
            let v = |i: u32| Vec3::from(m.positions[i as usize]);
            (v(t[1]) - v(t[0])).cross(v(t[2]) - v(t[0])).length() * 0.5
        })
        .sum();
    let spacing = (area / pts.len() as f32).sqrt();
    let mut out = [Vec::new(), Vec::new()];
    for (kind, sign) in [(0usize, -1.0f32), (1, 1.0)] {
        let mut q = Vec::with_capacity(pts.len() * STEPS);
        for (p, n) in pts.iter().zip(&nrm) {
            for k in 1..=STEPS {
                q.push(*p + *n * (sign * step * k as f32));
            }
        }
        let mut d = vec![0.0f32; q.len()];
        probe.eval_many(&q, &mut d);
        // Into the solid (a wall): inside first, then out again; out of it (a
        // gap): outside first, then into another part.
        let hits: Vec<Option<(Vec3, f32)>> = (0..pts.len())
            .map(|i| {
                let g = &d[i * STEPS..(i + 1) * STEPS];
                let first_in = g[0] * sign > 0.0;
                if nrm[i] == Vec3::ZERO || !first_in {
                    return None;
                }
                let k = (1..STEPS).find(|&k| g[k] * sign < 0.0)?;
                let s = step * (k as f32 + g[k - 1] / (g[k - 1] - g[k]));
                Some((pts[i] + nrm[i] * (sign * s), s))
            })
            .collect();
        let at: Vec<Vec3> = hits.iter().flatten().map(|x| x.0).collect();
        let far = grad(&mut probe, &at, h * 0.25);
        let mut fi = 0;
        let mut kept: Vec<(Vec3, Vec3, f32)> = Vec::new();
        for (i, x) in hits.iter().enumerate() {
            let Some((_, s)) = x else { continue };
            let f = far[fi];
            fi += 1;
            // The far side faces straight back (a tip or an inner corner,
            // whose sides meet at an angle, is neither).
            if f.dot(-nrm[i]) > 0.95 {
                kept.push((pts[i], nrm[i], *s));
            }
        }
        let groups = clusters(&kept.iter().map(|k| k.0).collect::<Vec<_>>(), h.max(spacing * 1.8));
        let mut areas: Vec<(Vec<(Vec3, Vec3)>, f32)> = groups
            .into_iter()
            .filter(|g| g.len() >= 4)
            .map(|g| {
                let mut w: Vec<f32> = g.iter().map(|&k| kept[k].2).collect();
                w.sort_by(f32::total_cmp);
                (g.iter().map(|&k| (kept[k].0, kept[k].1)).collect(), w[w.len() / 2])
            })
            .collect();
        areas.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
        out[kind] = areas;
    }
    out
}

/// Where the thin walls and narrow gaps (thinner than 2 cells of `h`) are, in
/// words, naming the parts: what made an object's cells smaller.
fn thin_places<'a>(m: &crate::mesh::Mesh, field: &crate::mesh::Field, h: f32, world: &Mat4, part_at: &dyn Fn(Vec3) -> Option<&'a str>) -> String {
    let [walls, gaps] = thin_and_gaps(m, field, h);
    let scale = world.x_axis.truncate().length();
    let say = |areas: &[(Vec<(Vec3, Vec3)>, f32)], gap: bool| -> Option<String> {
        if areas.is_empty() {
            return None;
        }
        // The thinnest first: it is what set the cells (a 6 mm floor was
        // hidden in "and 3 more" behind larger 2 cm walls).
        let mut areas: Vec<&(Vec<(Vec3, Vec3)>, f32)> = areas.iter().collect();
        areas.sort_by(|x, y| x.1.total_cmp(&y.1));
        let list: Vec<String> = areas
            .iter()
            .take(3)
            .map(|(a, w)| {
                // The point nearest the middle of the area, and the one across.
                let b = Aabb::from_points(a.iter().map(|x| x.0));
                let &(p, n) = a.iter().min_by(|x, y| x.0.distance_squared(b.center()).total_cmp(&y.0.distance_squared(b.center()))).unwrap_or(&a[0]);
                let across = if gap { p + n * *w } else { p - n * *w };
                let (p, q) = (world.transform_point3(p), world.transform_point3(across));
                // (A wall's far side may lie against another part: only a gap's
                // two sides are two parts.)
                let names = match (part_at(p), part_at(q).filter(|_| gap)) {
                    (Some(x), Some(y)) if x != y => format!(" between parts {x:?} and {y:?}"),
                    (Some(x), _) | (_, Some(x)) => format!(" {} part {x:?}", if gap { "at" } else { "in" }),
                    _ => String::new(),
                };
                let size = crate::spatial::fmt_len(*w * scale);
                if gap {
                    format!("a gap of {size}{names} around {:?}", r3(p))
                } else {
                    format!("a wall {size} thick{names} around {:?}", r3(p))
                }
            })
            .collect();
        let more = if areas.len() > 3 { format!(" and {} more", areas.len() - 3) } else { String::new() };
        Some(format!("{}{more}", list.join("; ")))
    };
    [say(&walls, false), say(&gaps, true)].into_iter().flatten().collect::<Vec<_>>().join("; ")
}

/// Thin walls found from the field alone (see `Field::thin_spots`), grouped
/// into areas: a wall too thin for the grid breaks into a string of beads,
/// whose mesh has no wall left to measure (13 rib flanges 1.2 cm thick at
/// 2 cm cells showed as "1 area, 14 vertices"). Each area: its spots, and how
/// thick the wall is there (the middle value).
pub(crate) fn thin_field_areas(field: &crate::mesh::Field, m: &crate::mesh::Mesh) -> Vec<(Vec<Vec3>, f32)> {
    let h = field.cell_size();
    // Seeds: a lattice over the blocks near the surface, and the mesh's
    // vertices (at most about 300 000 of them, evenly).
    let every = (m.positions.len() / 300_000).max(1);
    let seeds: Vec<Vec3> = m.positions.iter().step_by(every).map(|p| Vec3::from(*p)).collect();
    let mut found = field.thin_spots_fine(8, 2_000_000);
    found.extend(field.thin_spots_from(&seeds, h * 2.0));
    // (A wall right at 1.5 cells, a hull of 3 cm at 2 cm cells, holds: only
    // clearly thinner ones.)
    let spots: Vec<(Vec3, f32)> = found.into_iter().filter(|s| s.1 < h * 1.25).collect();
    if spots.len() < 4 {
        return Vec::new();
    }
    // The spots lie on a lattice up to 4 cells apart, and a wall broken into
    // beads leaves gaps between them: join spots up to 10 cells apart.
    let pts: Vec<Vec3> = spots.iter().map(|s| s.0).collect();
    // One wall can still come in several groups (a ring's beads, the two
    // sides of a flange): groups whose boxes overlap are one area.
    let mut groups: Vec<(Vec<usize>, Aabb)> = clusters(&pts, h * 10.0)
        .into_iter()
        .map(|g| {
            let b = Aabb::from_points(g.iter().map(|&i| pts[i]));
            (g, b)
        })
        .collect();
    let mut joined = true;
    while joined {
        joined = false;
        'outer: for i in 0..groups.len() {
            for j in i + 1..groups.len() {
                let (a, b) = (groups[i].1.expand(h * 5.0), groups[j].1);
                if a.min.cmple(b.max).all() && b.min.cmple(a.max).all() {
                    let (g, bb) = groups.swap_remove(j);
                    groups[i].0.extend(g);
                    groups[i].1 = Aabb::new(groups[i].1.min.min(bb.min), groups[i].1.max.max(bb.max));
                    joined = true;
                    break 'outer;
                }
            }
        }
    }
    let mut out: Vec<(Vec<Vec3>, f32)> = groups
        .into_iter()
        .map(|(g, _)| g)
        .filter_map(|g| {
            let b = Aabb::from_points(g.iter().map(|&i| pts[i]));
            let mut t: Vec<f32> = g.iter().map(|&i| spots[i].1).collect();
            let thick = crate::mesh::wall_thickness(&mut t);
            // A wall spreads over an area; a few spots close together are a
            // corner's noise or a crumb (left to the crumb check).
            (g.len() >= 4 && b.size().max_element() >= (h * 3.0).min(thick * 6.0)).then(|| (g.iter().map(|&i| pts[i]).collect(), thick))
        })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    out
}

/// Whether thin spots (each a place and how thick it is there) are the end of
/// a tapering part: the thickness grows steadily one way across them (it
/// follows a straight slope closely, and changes by at least half its middle
/// value over the spots). A wall of even thickness, or one broken into beads,
/// varies at random.
pub(crate) fn tapering(spots: &[(Vec3, f32)]) -> bool {
    let n = spots.len();
    if n < 8 {
        return false;
    }
    let c = spots.iter().map(|s| s.0).sum::<Vec3>() / n as f32;
    let tm = spots.iter().map(|s| s.1).sum::<f32>() / n as f32;
    // Least squares: t = tm + g . (p - c).
    let mut a = glam::Mat3::ZERO;
    let mut b = Vec3::ZERO;
    let mut vt = 0.0f32;
    for &(p, t) in spots {
        let d = p - c;
        a += glam::Mat3::from_cols(d * d.x, d * d.y, d * d.z);
        b += d * (t - tm);
        vt += (t - tm) * (t - tm);
    }
    if vt <= 0.0 {
        return false;
    }
    let tr = a.x_axis.x + a.y_axis.y + a.z_axis.z;
    let a = a + glam::Mat3::from_diagonal(Vec3::splat(tr * 1e-4 + 1e-12));
    if a.determinant().abs() < 1e-30 {
        return false;
    }
    let g = a.inverse() * b;
    let fit: f32 = spots.iter().map(|&(p, t)| (t - tm - g.dot(p - c)).powi(2)).sum();
    let r2 = 1.0 - fit / vt;
    let (lo, hi) = spots.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), s| {
        let x = g.dot(s.0 - c);
        (l.min(x), h.max(x))
    });
    let mut t: Vec<f32> = spots.iter().map(|s| s.1).collect();
    let mid = crate::mesh::wall_thickness(&mut t);
    r2 >= 0.5 && hi - lo >= mid * 0.5
}

/// The thin walls of an object's mesh (`thin_areas`) and those its field
/// sees (`thin_field_areas`), in the object's own space.
type ThinFound = (Vec<(Vec<usize>, f32)>, Vec<(Vec<Vec3>, f32)>);

/// Thin walls found once per mesh in one report: copies sharing a mesh wait
/// for the first (14 pines of 3 shapes each took 1.5 s on every copy).
#[derive(Default)]
pub(crate) struct ThinCache(std::sync::Mutex<std::collections::HashMap<usize, std::sync::Arc<std::sync::OnceLock<std::sync::Arc<ThinFound>>>>>);

/// `ThinFound` for `obj`: from the copies sharing its mesh, from disk (kept
/// with the object's surface), or worked out.
fn thin_found(obj: &BuiltObject, cache: &ThinCache) -> std::sync::Arc<ThinFound> {
    let cell = cache.0.lock().unwrap().entry(std::sync::Arc::as_ptr(&obj.field) as usize).or_default().clone();
    cell.get_or_init(|| {
        // (Thin parts made on their own are measured against their own cells.)
        let h = obj.fine_voxel.unwrap_or(obj.voxel_size);
        let at = obj.kept.as_ref().and_then(|k| crate::kept::key(&[b"thin walls", k.to_string_lossy().as_bytes(), &h.to_le_bytes(), &[obj.fine_voxel.is_some() as u8]]));
        if let Some(f) = at.as_deref().and_then(crate::kept::load_bytes).and_then(|b| thin_from_bytes(&b)) {
            return std::sync::Arc::new(f);
        }
        let found = thin_areas(&obj.mesh, &obj.field, h);
        // The field sees walls the mesh lost (beads). Its cells are the object's
        // own (a thin part made finer on its own is measured by the mesh only).
        let by_field = if obj.fine_voxel.is_none() { thin_field_areas(&obj.field, &obj.mesh) } else { Vec::new() };
        let f = (found, by_field);
        if let Some(at) = &at {
            crate::kept::save_bytes(at, &thin_to_bytes(&f));
        }
        std::sync::Arc::new(f)
    })
    .clone()
}

fn thin_to_bytes((found, by_field): &ThinFound) -> Vec<u8> {
    let mut w = Vec::new();
    let n = |w: &mut Vec<u8>, x: usize| w.extend_from_slice(&(x as u32).to_le_bytes());
    n(&mut w, found.len());
    for (ids, t) in found {
        n(&mut w, ids.len());
        ids.iter().for_each(|&i| n(&mut w, i));
        w.extend_from_slice(&t.to_le_bytes());
    }
    n(&mut w, by_field.len());
    for (pts, t) in by_field {
        n(&mut w, pts.len());
        pts.iter().flat_map(|p| p.to_array()).for_each(|x| w.extend_from_slice(&x.to_le_bytes()));
        w.extend_from_slice(&t.to_le_bytes());
    }
    w
}

fn thin_from_bytes(b: &[u8]) -> Option<ThinFound> {
    let mut at = 0;
    let mut word = || -> Option<[u8; 4]> {
        let w = b.get(at..at + 4)?.try_into().ok()?;
        at += 4;
        Some(w)
    };
    let mut found = Vec::new();
    for _ in 0..u32::from_le_bytes(word()?) {
        let n = u32::from_le_bytes(word()?) as usize;
        let ids = (0..n).map(|_| Some(u32::from_le_bytes(word()?) as usize)).collect::<Option<Vec<_>>>()?;
        found.push((ids, f32::from_le_bytes(word()?)));
    }
    let mut by_field = Vec::new();
    for _ in 0..u32::from_le_bytes(word()?) {
        let n = u32::from_le_bytes(word()?) as usize;
        let pts = (0..n).map(|_| Some(Vec3::new(f32::from_le_bytes(word()?), f32::from_le_bytes(word()?), f32::from_le_bytes(word()?)))).collect::<Option<Vec<_>>>()?;
        by_field.push((pts, f32::from_le_bytes(word()?)));
    }
    (at == b.len()).then_some((found, by_field))
}

fn thin_walls<'a>(obj: &'a BuiltObject, world: &Mat4, part_at: &dyn Fn(Vec3) -> Option<&'a str>, cache: &ThinCache) -> Option<String> {
    let h = obj.fine_voxel.unwrap_or(obj.voxel_size);
    let both = thin_found(obj, cache);
    let (mut found, mut by_field) = (both.0.clone(), both.1.clone());
    // The thin end of a tapering part (a grass blade's tip, a horn) is thin on
    // purpose: it gets steadily thicker further on. Not a wall.
    let tip = |pts: &[Vec3]| tapering(&obj.field.thin_spots_from(pts, h * 0.5));
    by_field.retain(|a| !tip(&a.0));
    found.retain(|a| !tip(&a.0.iter().map(|&i| Vec3::from(obj.mesh.positions[i])).collect::<Vec<_>>()));
    if by_field.len() > found.len() {
        let pos: Vec<Vec3> = by_field.iter().flat_map(|a| a.0.iter().copied()).collect();
        let mut at = 0;
        let areas: Vec<Vec<usize>> = by_field
            .iter()
            .map(|a| {
                at += a.0.len();
                (at - a.0.len()..at).collect()
            })
            .collect();
        let scale = world.x_axis.truncate().length();
        let mut t: Vec<f32> = by_field.iter().map(|a| a.1).collect();
        let thick = crate::mesh::wall_thickness(&mut t);
        return Some(format!(
            "walls thinner than about 1.5 voxels in {} area(s), about {} thick (voxel {}): {}. Walls this thin break up into ragged bits, holes or a string of beads. Make them at least 2 voxels thick ({}), or lower this object's voxelSize",
            areas.len(),
            crate::spatial::fmt_len(thick * scale),
            sig(h * scale),
            places_n(&areas, &pos, world, part_at, 6),
            sig(h * 2.0 * scale),
        ));
    }
    if found.is_empty() {
        return None;
    }
    // The thinnest first, each with how thick it is: the thinnest is what
    // needs the small cells (a 6 mm floor listed after 2 cm walls was missed).
    let mut found = found;
    found.sort_by(|a, b| a.1.total_cmp(&b.1));
    let scale = world_scale(world);
    let thick: Vec<String> = found.iter().take(3).map(|a| crate::spatial::fmt_len(a.1 * scale)).collect();
    let areas: Vec<Vec<usize>> = found.into_iter().map(|a| a.0).collect();
    let pos: Vec<Vec3> = obj.mesh.positions.iter().map(|p| Vec3::from(*p)).collect();
    let total: usize = areas.iter().map(|a| a.len()).sum();
    let fix = if obj.auto_detail.is_some() {
        format!("This is after automatic detail (cells of {}); tapered edges (a blade) stay thin anyway. Make the walls thicker, or set voxelSize on the object", sig(h))
    } else {
        format!("Make them at least 2 voxels thick ({}), or lower this object's voxelSize", sig(h * 2.0))
    };
    Some(format!(
        "walls thinner than about 1.5 voxels in {} area(s) ({} vertices), the thinnest first: {}. Thin walls get ragged edges and holes. {fix}",
        areas.len(),
        total,
        {
            let mut list: Vec<String> = areas.iter().zip(&thick).map(|(a, t)| format!("{t} thick {}", places(std::slice::from_ref(a), &pos, world, part_at))).collect();
            if areas.len() > 3 {
                list.push(format!("and {} more", areas.len() - 3));
            }
            list.join("; ")
        },
    ))
}

/// A part under this share of the other's volume, touching it only along a
/// line or at a point, rests on it on purpose (a sack's tie: 0.6%). A log on
/// a box is 10%, a post on a box's corner 15%: those are said.
const SMALL_ON_LARGE: f32 = 0.05;
/// So does a sparse part (filling under `SPARSE_FILL` of its box: an aloe's
/// leaves, 2%, against a log's 79%) under this share.
const SPARSE_ON_LARGE: f32 = 0.15;
const SPARSE_FILL: f32 = 0.1;

/// Joined parts that only touch along a line or at a point (a log lying on a
/// box, two cylinders side by side, two boxes edge to edge): nothing holds
/// them together there. Judged on the true shapes (not the mesh, where a
/// round part's many-sided prism may dip a hair into the box or stop a hair
/// short of it, so one log came out one piece and the same log turned two).
/// `pts` are points on the surface, `e` how near counts as on it. Each:
/// where, and the two parts' names. Not a small part on a much larger one
/// (see `SMALL_ON_LARGE`, `SPARSE_ON_LARGE`).
fn line_touches(shape: &crate::sdf::Sdf, pts: &[Vec3], e: f32, world: &Mat4) -> Vec<(Vec3, String, String)> {
    use crate::sdf::Sdf;
    // A part under its transforms, as a shape of its own.
    fn wrap(chain: &[&Sdf], child: &Sdf) -> Sdf {
        let mut out = child.clone();
        for t in chain.iter().rev() {
            if let Sdf::Transform { t, rot, inv_rot, s, s_min, .. } = t {
                out = Sdf::Transform { t: *t, rot: *rot, inv_rot: *inv_rot, s: *s, s_min: *s_min, child: Box::new(out) };
            }
        }
        out
    }
    // What to call a part: its name, or what it is ("a cylinder", "a box
    // with a cut", "a group of 3 parts").
    fn label(s: &Sdf) -> String {
        fn noun(s: &Sdf) -> String {
            match s {
                Sdf::Named { name, .. } => format!("{name:?}"),
                Sdf::Transform { child, .. }
                | Sdf::Mirror { child, .. }
                | Sdf::Round { child, .. }
                | Sdf::Shell { child, .. }
                | Sdf::Displace { child, .. }
                | Sdf::Band { child, .. }
                | Sdf::Twist { child, .. }
                | Sdf::Bend { child, .. }
                | Sdf::Lift { child, .. }
                | Sdf::Warp { child, .. }
                | Sdf::Slice { child, .. } => noun(child),
                Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => noun(base),
                Sdf::Prim { prim, .. } => {
                    let d = format!("{prim:?}");
                    d.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("part").to_lowercase()
                }
                Sdf::Union { children, k } if *k > 0.0 => format!("blend of {} parts", children.len()),
                Sdf::Union { children, .. } => format!("group of {} parts", children.len()),
                Sdf::Subtract { base, .. } => format!("{} with a cut", noun(base)),
                _ => "part".into(),
            }
        }
        let n = noun(s);
        if n.starts_with('"') {
            n
        } else {
            format!("{} {n}", if n.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" })
        }
    }
    // Each group of parts, with the name of the nearest named part around it
    // (so two unnamed boxes can still be found).
    // Each group also with the parts around it (the other children of the
    // unions it is in, under their transforms): a pine's tiers that only touch
    // each other are held by the trunk through them all.
    type Outer<'a> = Vec<(Vec<&'a Sdf>, &'a Sdf)>;
    type Groups<'a> = Vec<(Vec<&'a Sdf>, &'a [Sdf], Option<&'a str>, Outer<'a>)>;
    fn unions<'a>(s: &'a Sdf, chain: &mut Vec<&'a Sdf>, within: Option<&'a str>, outer: &mut Outer<'a>, out: &mut Groups<'a>) {
        match s {
            Sdf::Named { child, name, .. } => unions(child, chain, Some(name.as_str()), outer, out),
            Sdf::Transform { child, .. } => {
                chain.push(s);
                unions(child, chain, within, outer, out);
                chain.pop();
            }
            Sdf::Union { children, k } => {
                if *k == 0.0 && children.len() > 1 && children.len() <= 16 {
                    out.push((chain.clone(), children, within, outer.clone()));
                }
                for (i, c) in children.iter().enumerate() {
                    let at = outer.len();
                    if children.len() <= 64 {
                        outer.extend(children.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, o)| (chain.clone(), o)));
                    }
                    unions(c, chain, within, outer, out);
                    outer.truncate(at);
                }
            }
            Sdf::Subtract { base, .. } => unions(base, chain, within, outer, out),
            Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => unions(base, chain, within, outer, out),
            _ => {}
        }
    }
    let mut list = Vec::new();
    unions(shape, &mut Vec::new(), None, &mut Vec::new(), &mut list);
    let mut found = Vec::new();
    for (chain, children, within, outer) in list {
        let parts: Vec<Sdf> = children.iter().map(|c| wrap(&chain, c)).collect();
        let boxes: Vec<_> = parts.iter().map(crate::bounds::bounds).collect();
        // An unnamed part is told by its size and where it is ("a box (84 x
        // 40 x 2 cm, middle at [..]) in "lid""), so it can be found.
        let label = |k: usize| {
            let l = label(&children[k]);
            if l.starts_with('"') {
                return l;
            }
            let b = if boxes[k].is_empty() { boxes[k] } else { Aabb::from_points(boxes[k].corners().map(|p| world.transform_point3(p))) };
            let l = if b.is_empty() {
                l
            } else {
                let z = b.size();
                let c = b.center();
                format!(
                    "{l} ({} x {} x {}, middle at [{}, {}, {}])",
                    crate::spatial::fmt_len(z.x),
                    crate::spatial::fmt_len(z.y),
                    crate::spatial::fmt_len(z.z),
                    r(c.x),
                    r(c.y),
                    r(c.z)
                )
            };
            match within {
                Some(n) => format!("{l} in {n:?}"),
                _ => l,
            }
        };
        let grad = |p: &Sdf, q: Vec3| {
            let h = e * 0.25;
            Vec3::new(
                p.dist(q + Vec3::X * h) - p.dist(q - Vec3::X * h),
                p.dist(q + Vec3::Y * h) - p.dist(q - Vec3::Y * h),
                p.dist(q + Vec3::Z * h) - p.dist(q - Vec3::Z * h),
            )
            .normalize_or_zero()
        };
        let sizes: Vec<f32> = boxes.iter().map(|b| b.size().min_element()).collect();
        // Which parts hold fast to which (overlap or a face), and which only
        // touch along a line or at a point. A brow touching the hair at one
        // point is fine when both sit firmly in the head.
        let mut group: Vec<usize> = (0..parts.len()).collect();
        fn top(g: &mut [usize], mut i: usize) -> usize {
            while g[i] != i {
                g[i] = g[g[i]];
                i = g[i];
            }
            i
        }
        let mut weak = Vec::new();
        for i in 0..parts.len() {
            for j in i + 1..parts.len() {
                // Near is near for these two: a leaf thinner than what counts
                // as near for the whole shop would be all near.
                let small = sizes[i].min(sizes[j]);
                let e = e.min(small * 0.1);
                // Only where the two parts' boxes meet.
                let both_box = boxes[i].expand(e).intersect(&boxes[j].expand(e));
                if both_box.is_empty() {
                    continue;
                }
                let (a, b) = (&parts[i], &parts[j]);
                let inside = |q: Vec3| q.cmpge(both_box.min).all() && q.cmple(both_box.max).all();
                let near: Vec<usize> = (0..pts.len())
                    .filter(|&k| inside(pts[k]) && a.dist(pts[k]).abs() <= e && b.dist(pts[k]).abs() <= e)
                    .collect();
                if near.is_empty() {
                    continue;
                }
                let step = 0.2 * small;
                let every = (near.len() / 64).max(1);
                let (mut overlap, mut face) = (false, false);
                for &k in near.iter().step_by(every) {
                    let c = pts[k];
                    // Into both at once: the parts overlap (a real join).
                    let (na, nb) = (grad(a, c), grad(b, c));
                    let inward = -(na + nb).normalize_or_zero();
                    // (Tried at a few depths: a pin let half a millimetre into a
                    // 1 mm plate is joined, though less than `e` in.)
                    if inward != Vec3::ZERO
                        && [0.25, 0.5, 1.0, 2.0].iter().any(|t| {
                            let q = c + inward * (e * t);
                            a.dist(q) < -e * 0.05 && b.dist(q) < -e * 0.05
                        })
                    {
                        overlap = true;
                        break;
                    }
                    // Where two faces press flat together, the shared patch is
                    // inside the shape: the surface only shows its rim. So look
                    // around the point for places on both parts, facing each
                    // other, and see which ways the contact goes on from there
                    // (a face: two ways across each other).
                    let onto_a = |mut q: Vec3| {
                        for _ in 0..8 {
                            q -= grad(a, q) * a.dist(q);
                        }
                        q
                    };
                    // Faces that lie flat together match to a hair; near a
                    // round part the gap stays small for a way on each side of
                    // its line too, so this is kept tight.
                    // (and kept to the step's scale: a log squashed flat stays
                    // near for a long way).
                    let tight = (e * 0.1).min(step * 0.002);
                    let both = |q: Vec3| a.dist(q).abs() <= tight && b.dist(q).abs() <= tight;
                    let mut seeds = vec![c];
                    for r in [0.5, 1.0] {
                        for x in -1..=1 {
                            for y in -1..=1 {
                                for z in -1..=1 {
                                    if (x, y, z) != (0, 0, 0) {
                                        let off = Vec3::new(x as f32, y as f32, z as f32).normalize() * (step * r);
                                        seeds.push(onto_a(c + off));
                                    }
                                }
                            }
                        }
                    }
                    for q in seeds.into_iter().filter(|&q| both(q)) {
                        let na = grad(a, q);
                        if na.dot(grad(b, q)) > -0.9 {
                            continue;
                        }
                        let u = na.any_orthonormal_vector();
                        let v = na.cross(u);
                        // Where each step really lands: one past an edge falls
                        // back onto the edge, which may be the contact line.
                        let on: Vec<Vec3> = (0..8)
                            .filter_map(|s| {
                                let ang = s as f32 * std::f32::consts::FRAC_PI_4;
                                let to = onto_a(q + (u * ang.cos() + v * ang.sin()) * step);
                                (both(to) && (to - q).length() > step * 0.5).then(|| (to - q).normalize())
                            })
                            .collect();
                        // Two ways at about a right angle: a strip along a
                        // flat log can let a slanted step through too.
                        if on.iter().any(|x| on.iter().any(|y| x.cross(*y).length() > 0.9)) {
                            face = true;
                            break;
                        }
                    }
                    if face {
                        break;
                    }
                }
                if overlap || face {
                    let (ti, tj) = (top(&mut group, i), top(&mut group, j));
                    group[ti] = tj;
                } else {
                    weak.push((i, j, pts[near[near.len() / 2]]));
                }
            }
        }
        // How much room a part fills, sampled on a grid in its box, and
        // what share of its box that is.
        let volume = |k: usize| -> (f32, f32) {
            let b = boxes[k];
            if b.is_empty() {
                return (0.0, 0.0);
            }
            const N: usize = 32;
            let z = b.size() / N as f32;
            let mut n = 0usize;
            for x in 0..N {
                for y in 0..N {
                    for w in 0..N {
                        let q = b.min + z * Vec3::new(x as f32 + 0.5, y as f32 + 0.5, w as f32 + 0.5);
                        n += (parts[k].dist(q) < 0.0) as usize;
                    }
                }
            }
            (n as f32 * z.x * z.y * z.z, n as f32 / (N * N * N) as f32)
        };
        for (i, j, at) in weak {
            if top(&mut group, i) != top(&mut group, j) {
                // A small part resting on a much larger one (a sack's tie),
                // or a small sparse one (an aloe's leaves on the soil of its
                // pot) is set there on purpose: not said. A log on a box (a
                // tenth of it, but solid) is.
                let ((vi, fi), (vj, fj)) = (volume(i), volume(j));
                let (small, fill) = if vi <= vj { (vi, fi) } else { (vj, fj) };
                let large = vi.max(vj);
                if small < large * SMALL_ON_LARGE || (small < large * SPARSE_ON_LARGE && fill < SPARSE_FILL) {
                    continue;
                }
                // Both set firmly in one part around them (a trunk through
                // two tiers of branches): held together through it.
                let held = outer.iter().take(64).any(|(ch, o)| {
                    let o = wrap(ch, o);
                    let ob = crate::bounds::bounds(&o);
                    sunk_in(&parts[i], &boxes[i], &o, &ob) && sunk_in(&parts[j], &boxes[j], &o, &ob)
                });
                if held {
                    continue;
                }
                found.push((at, label(i), label(j)));
            }
        }
    }
    found
}

/// Whether `a` and `b` share some room (both solid at once, sampled on a grid
/// over where their boxes meet): one is set into the other.
fn sunk_in(a: &crate::sdf::Sdf, ab: &Aabb, b: &crate::sdf::Sdf, bb: &Aabb) -> bool {
    let both = ab.intersect(bb);
    if both.is_empty() {
        return false;
    }
    const N: usize = 12;
    let z = both.size() / N as f32;
    let e = z.min_element().max(both.size().max_element() * 1e-3) * 0.25;
    for x in 0..N {
        for y in 0..N {
            for w in 0..N {
                let q = both.min + z * Vec3::new(x as f32 + 0.5, y as f32 + 0.5, w as f32 + 0.5);
                if a.dist(q) < -e && b.dist(q) < -e {
                    return true;
                }
            }
        }
    }
    false
}

/// Paint regions that do nothing useful, found on the mesh: one that touches
/// none of the surface it paints (a gravel strip turned about the origin
/// instead of its own middle, off in the air), and a thin one whose lines
/// mostly cross faces but which in places lies flat along a face (a mortar
/// joint slab exactly on a wall's side face paints that whole face in
/// stripes). Only paints under plain transforms are looked at.
fn paint_notes(obj: &BuiltObject, mats: &Materials, world: &Mat4) -> Vec<String> {
    use crate::sdf::Sdf;
    let m = &obj.mesh;
    if m.indices.is_empty() {
        return Vec::new();
    }
    fn walk<'a>(s: &'a Sdf, chain: &mut Vec<&'a Sdf>, out: &mut Vec<(Vec<&'a Sdf>, &'a Sdf, &'a Sdf, f32)>) {
        if out.len() >= 200 {
            return;
        }
        match s {
            Sdf::Named { child, .. } | Sdf::Round { child, .. } | Sdf::Displace { child, .. } | Sdf::Band { child, .. } | Sdf::Shell { child, .. } => walk(child, chain, out),
            Sdf::Transform { child, .. } => {
                chain.push(s);
                walk(child, chain, out);
                chain.pop();
            }
            Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().for_each(|c| walk(c, chain, out)),
            Sdf::Subtract { base, .. } | Sdf::Picture { base, .. } => walk(base, chain, out),
            Sdf::Paint { base, region, k, .. } => {
                out.push((chain.clone(), base, region, *k));
                walk(base, chain, out);
            }
            _ => {}
        }
    }
    fn sticker(s: &Sdf) -> bool {
        match s {
            Sdf::Prim { prim: crate::prim::Prim::Sticker { .. }, .. } => true,
            Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().any(sticker),
            Sdf::Subtract { base, cut, .. } => sticker(base) || sticker(cut),
            other => crate::bounds::single_child(other).is_some_and(sticker),
        }
    }
    fn wrap(chain: &[&Sdf], child: &Sdf) -> Sdf {
        let mut out = child.clone();
        for t in chain.iter().rev() {
            if let Sdf::Transform { t, rot, inv_rot, s, s_min, .. } = t {
                out = Sdf::Transform { t: *t, rot: *rot, inv_rot: *inv_rot, s: *s, s_min: *s_min, child: Box::new(out) };
            }
        }
        out
    }
    let mut paints = Vec::new();
    walk(&obj.shape, &mut Vec::new(), &mut paints);
    if paints.is_empty() {
        return Vec::new();
    }
    let h = obj.voxel_size;
    let mut pts = crate::sanity::surface_points(&m.positions, &m.indices, 20000);
    let every = (m.positions.len() / 200_000).max(1);
    pts.extend(m.positions.iter().step_by(every).map(|p| Vec3::from(*p)));
    let size = Aabb::from_points(pts.iter().copied()).size().max_element();
    let grad = |f: &Sdf, p: Vec3| {
        let e = h * 0.25;
        Vec3::new(f.dist(p + Vec3::X * e) - f.dist(p - Vec3::X * e), f.dist(p + Vec3::Y * e) - f.dist(p - Vec3::Y * e), f.dist(p + Vec3::Z * e) - f.dist(p - Vec3::Z * e)).normalize_or_zero()
    };
    let mut out = Vec::new();
    for (chain, base, region, k) in paints {
        if sticker(region) {
            continue;
        }
        // Meant to cover the faces it lies on (`paint(region, { cover: true })`):
        // only whether it touches the surface at all is looked at.
        let cover = matches!(region, Sdf::Named { name, .. } if name == crate::sdf::COVER_PAINT);
        let (rw, bw) = (wrap(&chain, region), wrap(&chain, base));
        let rb = crate::bounds::bounds(&rw);
        if rb.is_empty() {
            continue;
        }
        let what = {
            let mi = region.sample(crate::bounds::bounds(region).center()).m;
            match mats.list.get(mi as usize) {
                Some(x) if mi != crate::sdf::KEEP_MATERIAL => format!("paint region (material {:?})", x.name),
                _ => "paint region".to_string(),
            }
        };
        let near = rb.expand(h * 2.0 + k);
        let paints_at = |p: &Vec3| p.cmpge(near.min).all() && p.cmple(near.max).all() && rw.dist(*p) <= k + h * 0.5 && bw.dist(*p).abs() <= h * 1.5;
        let inside: Vec<Vec3> = pts.iter().copied().filter(paints_at).collect();
        // Spots spread over the whole surface miss a small region (gauge
        // ticks 4 mm wide on a 2 m backhead): the triangles near it are
        // looked at closely before saying it touches nothing.
        if inside.is_empty() && !points_near(m, &near, h * 0.5, 200_000).iter().any(paints_at) {
            let wb = Aabb::from_points(rb.corners().map(|c| world.transform_point3(c)));
            let all = Aabb::from_points(pts.iter().map(|&p| world.transform_point3(p)));
            out.push(format!(
                "{what} at {:?} size {:?} touches none of the surface it paints, so it paints nothing (the surface lies within {:?} to {:?}). Check its move and rotate: rotate turns about the origin [0, 0, 0], so turn the region while its middle is there and move it after",
                r3(wb.center()),
                r3(wb.size()),
                r3(all.min),
                r3(all.max)
            ));
            continue;
        }
        if cover || inside.is_empty() {
            continue;
        }
        // Thin across where it paints: lines, not a patch.
        let (mut across, mut along) = (0usize, Vec::new());
        for &p in &inside {
            let n = grad(&bw, p);
            // (A face right in a slab's middle sees no slope there: looked at
            // just off the face.)
            let g = match grad(&rw, p) {
                g if g.length_squared() > 0.25 => g,
                _ => grad(&rw, p + n * (h * 0.3)),
            };
            if g == Vec3::ZERO || n == Vec3::ZERO {
                continue;
            }
            let d0 = -rw.dist(p).min(0.0);
            let reach = (h * 6.0).min(size * 0.05);
            let steps: Vec<f32> = [0.5f32, 1.0, 2.0, 4.0, 6.0].iter().map(|f| d0 + h * f).filter(|&t| t <= reach + d0).collect();
            let Some(k) = steps.iter().position(|&t| rw.dist(p - g * t) > 0.0) else {
                continue;
            };
            // A slab: thin across, but going on along it. A ball's middle
            // (a koi's spot) or a corner is thin across too, and ends
            // around it: not a slab. Looked at from the slab's middle: half
            // way between where it starts (d0 out from here) and where it
            // ends (found between the last step inside and the first out).
            let t = steps[k];
            let (mut lo, mut hi) = (if k == 0 { 0.0 } else { steps[k - 1] }, t);
            for _ in 0..12 {
                let m = (lo + hi) * 0.5;
                if rw.dist(p - g * m) > 0.0 { hi = m } else { lo = m }
            }
            let mid = p - g * ((lo - d0) * 0.5);
            let w1 = g.any_orthonormal_vector();
            let w2 = g.cross(w1);
            let far = t * 2.0 + h;
            let goes_on = (0..8)
                .filter(|&i| {
                    let a = i as f32 * std::f32::consts::FRAC_PI_4;
                    rw.dist(mid + (w1 * a.cos() + w2 * a.sin()) * far) < 0.0
                })
                .count();
            if goes_on < 3 {
                continue;
            }
            let c = g.dot(n).abs();
            if c < 0.3 {
                across += 1;
            } else if c > 0.95 {
                along.push(p);
            }
        }
        let lines = across + along.len();
        if along.len() >= 12 && across * 3 >= lines && along.len() * 30 >= lines {
            let mut patches: Vec<Vec<usize>> = clusters(&along, h * 3.0).into_iter().filter(|c| c.len() >= 8).collect();
            patches.sort_by_key(|c| std::cmp::Reverse(c.len()));
            if patches.is_empty() {
                continue;
            }
            let said: Vec<String> = patches
                .iter()
                .take(3)
                .map(|c| {
                    let b = Aabb::from_points(c.iter().map(|&i| world.transform_point3(along[i])));
                    format!("around {:?} size {:?}", r3(b.center()), r3(b.size()))
                })
                .collect();
            let more = if patches.len() > 3 { format!(" and {} more", patches.len() - 3) } else { String::new() };
            out.push(format!(
                "{what}: its thin slabs mostly cross the surface as lines, but in {} place(s) a slab lies flat along a face (the face is inside the slab), so it paints a whole patch there, not a line: {}{more}. Shift the slabs by more than their thickness so none lies on a face, or cut the region away there. If it is meant to cover those faces (tape, a decal, a stripe laid on a face), say so: shape.paint(region, {{ cover: true }})",
                patches.len(),
                said.join("; ")
            ));
        }
    }
    out
}

/// The cuts (`subtract`) and shells of a shape, each with what it is and its
/// bounds in the world: what may have made a sealed hollow.
fn hollow_makers(shape: &crate::sdf::Sdf, world: &Mat4) -> Vec<(String, Aabb)> {
    use crate::sdf::Sdf;
    fn wrap(chain: &[&Sdf], child: &Sdf) -> Sdf {
        let mut out = child.clone();
        for t in chain.iter().rev() {
            if let Sdf::Transform { t, rot, inv_rot, s, s_min, .. } = t {
                out = Sdf::Transform { t: *t, rot: *rot, inv_rot: *inv_rot, s: *s, s_min: *s_min, child: Box::new(out) };
            }
        }
        out
    }
    fn noun(s: &Sdf) -> String {
        match s {
            Sdf::Named { name, .. } => format!("{name:?}"),
            Sdf::Prim { prim, .. } => {
                let d = format!("{prim:?}");
                d.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("part").to_lowercase()
            }
            Sdf::Union { children, .. } if children.len() == 1 => noun(&children[0]),
            Sdf::Union { children, .. } => format!("group of {} parts", children.len()),
            other => crate::bounds::single_child(other).map_or_else(|| "part".to_string(), noun),
        }
    }
    fn walk<'a>(s: &'a Sdf, chain: &mut Vec<&'a Sdf>, world: &Mat4, out: &mut Vec<(String, Aabb)>) {
        if out.len() >= 400 {
            return;
        }
        let mut at = |what: String, part: &Sdf| {
            let b = crate::bounds::bounds(&wrap(chain, part));
            if !b.is_empty() && b.min.is_finite() && b.max.is_finite() {
                out.push((what, Aabb::from_points(b.corners().map(|c| world.transform_point3(c)))));
            }
        };
        match s {
            Sdf::Transform { child, .. } => {
                chain.push(s);
                walk(child, chain, world, out);
                chain.pop();
            }
            Sdf::Subtract { base, cut, .. } => {
                at(format!("the cut ({})", noun(cut)), cut);
                walk(base, chain, world, out);
            }
            Sdf::Shell { child, .. } => {
                at(format!("the shell of {}", noun(child)), s);
                walk(child, chain, world, out);
            }
            Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().for_each(|c| walk(c, chain, world, out)),
            Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => walk(base, chain, world, out),
            other => {
                if let Some(c) = crate::bounds::single_child(other) {
                    walk(c, chain, world, out)
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(shape, &mut Vec::new(), world, &mut out);
    out
}

/// What likely sealed the hollow with world bounds `hb` (see
/// `hollow_makers`): a cut that reaches into it but stops short of the
/// outside, or the shell it lies in.
fn hollow_cause(hb: &Aabb, makers: &[(String, Aabb)]) -> String {
    let overlaps = |b: &Aabb, k: usize| b.min[k] <= hb.max[k] && b.max[k] >= hb.min[k];
    // Cuts reaching into the hollow's box (on all three axes): each stops
    // somewhere inside the wall around it.
    let mut said = Vec::new();
    for (what, b) in makers.iter().filter(|(w, _)| w.starts_with("the cut")) {
        if !(0..3).all(|k| overlaps(b, k)) {
            continue;
        }
        said.push(format!("{what} at {:?} size {:?} reaches into it but does not open it to the outside: make it reach on through the wall", r3(b.center()), r3(b.size())));
        if said.len() >= 2 {
            break;
        }
    }
    if said.is_empty() {
        if let Some((what, b)) = makers.iter().find(|(w, b)| w.starts_with("the shell") && (0..3).all(|k| b.min[k] <= hb.min[k] && b.max[k] >= hb.max[k])) {
            said.push(format!("it is the inside of {what} at {:?} size {:?}, closed all round: cut an opening through its wall", r3(b.center()), r3(b.size())));
        }
    }
    if said.is_empty() {
        String::new()
    } else {
        format!(" ({})", said.join("; "))
    }
}

/// Points on the triangles of `m` that reach into `area`, about `step`
/// apart (at most `most`), inside `area`.
fn points_near(m: &crate::mesh::Mesh, area: &Aabb, step: f32, most: usize) -> Vec<Vec3> {
    let mut out = Vec::new();
    for t in m.indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
        let tb = Aabb::from_points([a, b, c]);
        if tb.max.cmplt(area.min).any() || tb.min.cmpgt(area.max).any() {
            continue;
        }
        let long = a.distance(b).max(b.distance(c)).max(c.distance(a));
        let n = ((long / step.max(1e-9)).ceil() as usize).clamp(1, 64);
        for i in 0..=n {
            for j in 0..=(n - i) {
                let (u, v) = (i as f32 / n as f32, j as f32 / n as f32);
                let p = a + (b - a) * u + (c - a) * v;
                if p.cmpge(area.min).all() && p.cmple(area.max).all() {
                    out.push(p);
                    if out.len() >= most {
                        return out;
                    }
                }
            }
        }
    }
    out
}

/// How much a world matrix scales lengths (the mean of its axes).
fn world_scale(world: &Mat4) -> f32 {
    (world.x_axis.truncate().length() + world.y_axis.truncate().length() + world.z_axis.truncate().length()) / 3.0
}

/// A small loose bit at `at` (object space) that is still joined to the rest
/// in the true shape, where a part is thinner than the grid can show: the shape
/// runs on from it to the rest of the mesh (`pos`, leaving out the bit's own
/// box `own`) with no air between. None when it is apart on purpose (an eye).
/// Some(true) when it is the point of a tapering part (a cone's tip, a claw, a
/// spike: thicker further on), which is meant.
fn thin_bit(shape: &crate::sdf::Sdf, at: Vec3, pos: &[Vec3], own: Option<&Aabb>, voxel: f32) -> Option<bool> {
    let outside = |p: &Vec3| own.is_none_or(|b| !(p.cmpge(b.min).all() && p.cmple(b.max).all()));
    let near = |p: &Vec3| p.distance_squared(at) > (voxel * 2.0).powi(2);
    let to = pos.iter().filter(|p| outside(p) && (own.is_some() || near(p))).min_by(|a, b| a.distance_squared(at).total_cmp(&b.distance_squared(at))).copied()?;
    let len = (to - at).length();
    if len > voxel * 20.0 || len <= 0.0 {
        return None;
    }
    const K: usize = 16;
    let depth: Vec<f32> = (0..=K).map(|k| -shape.dist(at.lerp(to, k as f32 / K as f32))).collect();
    // Never out in the air (to within half a cell: the line need not run
    // down the middle of a bent point), and thinner than the grid at the bit.
    let at_bit = depth[..=K / 4].iter().copied().fold(f32::MIN, f32::max);
    if depth.iter().any(|&d| d < -voxel * 0.5) || at_bit > voxel * 0.75 {
        return None;
    }
    // Further on, past where it broke off: a point gets thicker.
    let dir = (to - at) / len;
    let further = (1..=8).map(|k| -shape.dist(to + dir * (voxel * k as f32))).fold(f32::MIN, f32::max);
    Some(further > at_bit + voxel * 0.4)
}

/// Every object under `obj` (itself first, then each child's subtree in turn)
/// with its world matrix: the order the report lists them in.
fn flatten<'a>(obj: &'a BuiltObject, parent: Mat4, out: &mut Vec<(&'a BuiltObject, Mat4)>) {
    let world = parent * transform_matrix(&obj.transform);
    out.push((obj, world));
    for c in &obj.children {
        flatten(c, world, out);
    }
}

/// The sibling-pair notes of `obj`'s children and below, on the reports from
/// `*at` on (`obj`'s own first, in `flatten` order).
fn pairs_below(obj: &BuiltObject, reports: &mut [Value], at: &mut usize) {
    *at += 1;
    let first = *at;
    for c in &obj.children {
        pairs_below(c, reports, at);
    }
    // The parent's middle: its own mesh's, or (a group) its children's together.
    let m = &obj.mesh;
    let own_mid = if m.positions.is_empty() {
        let b = obj.children.iter().fold(Aabb::EMPTY, |b, c| b.union(&subtree_bounds(c, Mat4::IDENTITY)));
        (!b.is_empty()).then(|| b.center().x)
    } else {
        Some(Aabb::from_points(m.positions.iter().map(|p| Vec3::from(*p))).center().x)
    };
    sibling_pairs(&obj.children, own_mid, &mut reports[first..*at]);
}

/// Notes about copies: copies whose baked pictures cannot be shared (said on
/// the first copy), and objects that are mostly many copies made with
/// `repeat` (which would share one mesh as objects of their own).
type Plans = std::collections::HashMap<crate::gltf::PrepKey, crate::gltf::Plan>;

/// Why a textured object keeps its own baked pictures in the file (they
/// depend on where it stands and no look-alike copy shares them), as the
/// file writer plans it.
fn own_pictures_why(obj: &BuiltObject, world: Mat4, mats: &Materials, plans: &Plans) -> Option<String> {
    let plan = plans.get(&crate::gltf::prep_key(obj, world))?;
    if plan.share.is_some() {
        return None;
    }
    crate::bake_depends_on_place(obj, plan.mats.as_deref().unwrap_or(mats))
}

fn copy_notes(all: &[(&BuiltObject, Mat4)], mats: &Materials, plans: &Plans, list: &mut [Value]) {
    let mut copies: std::collections::HashMap<*const crate::mesh::Field, usize> = Default::default();
    for (o, _) in all {
        if !o.mesh.is_empty() {
            *copies.entry(std::sync::Arc::as_ptr(&o.field)).or_default() += 1;
        }
    }
    // Copies keeping their own pictures, by field: how many, and why (the first's).
    let mut own: std::collections::HashMap<*const crate::mesh::Field, (usize, String)> = Default::default();
    for &(o, world) in all {
        if let Some(why) = own_pictures_why(o, world, mats, plans) {
            own.entry(std::sync::Arc::as_ptr(&o.field)).or_insert((0, why)).0 += 1;
        }
    }
    let mut said = std::collections::HashSet::new();
    for ((o, _), entry) in all.iter().zip(list.iter_mut()) {
        if o.mesh.is_empty() {
            continue;
        }
        let mut notes = Vec::new();
        let key = std::sync::Arc::as_ptr(&o.field);
        let n = copies[&key];
        if n > 1 && o.textured && said.insert(key) {
            if let Some((k, why)) = own.get(&key) {
                let some = if *k == n { format!("{n} copies of this shape share one mesh in the .glb but each get") } else { format!("{n} copies of this shape share one mesh in the .glb; {k} of them get") };
                notes.push(format!(
                    "{some} their own baked pictures, because {why} and they look different there. Copies share one set of pictures when their materials have only part-space patterns, or when what is baked where they stand looks alike"
                ));
            }
        }
        if let Some(w) = repeat_hint(o) {
            notes.push(w);
        }
        if let Some(w) = moved_parts_hint(o) {
            notes.push(w);
        }
        if let Some(l) = entry["warnings"].as_array_mut() {
            l.extend(notes.into_iter().map(Value::from));
        }
    }
    // Objects meshed apart that are one shape, only moved or turned inside
    // each one's own shape (`object(name, gun.move(x, y, z))`): look-alikes
    // share a mesh only when the move is the object's own (`.position`).
    // Or the very same shape, meshed apart for another reason: said as it is
    // (fish set into different lines were told to move their shapes).
    let mut groups: std::collections::BTreeMap<u64, Vec<usize>> = Default::default();
    let mut firsts = std::collections::HashSet::new();
    for (k, (o, _)) in all.iter().enumerate() {
        // One per mesh: copies sharing one already are fine.
        if o.mesh.is_empty() || !firsts.insert(std::sync::Arc::as_ptr(&o.field)) {
            continue;
        }
        groups.entry(moved_key(&o.shape).unwrap_or_else(|| shape_hash(&o.shape))).or_default().push(k);
    }
    for g in groups.values().filter(|g| g.len() >= 2) {
        // One plain primitive each, made straight from its flat sides (a
        // beam turned by .aim(...)): no grid and no simplifying, so a mesh
        // of its own costs nothing.
        if g.iter().all(|&k| all[k].0.exact && one_primitive(&all[k].0.shape)) {
            continue;
        }
        let names: Vec<String> = g.iter().take(4).map(|&k| all[k].0.path.clone()).collect();
        let tris: Vec<String> = g.iter().take(4).map(|&k| (all[k].0.mesh.indices.len() / 3).to_string()).collect();
        let more = if g.len() > 4 { format!(" and {} more", g.len() - 4) } else { String::new() };
        let who = format!("{} objects ({}{more})", g.len(), names.join(", "));
        let tris = format!("{} triangles{}", tris.join(", "), if g.len() > 4 { ", ..." } else { "" });
        let same = {
            let h = shape_hash(&all[g[0]].0.shape);
            g.iter().all(|&k| shape_hash(&all[k].0.shape) == h)
        };
        let w = if same {
            format!("{who} are the same shape but each is made and meshed on its own ({tris}): {}", apart_reason(g.iter().map(|&k| all[k].0)))
        } else {
            format!(
                "{who} are the same shape, only moved or turned inside each one's own shape (shape.move(...), .rotate(...) or .aim(...) in object(...)), so each is made and meshed on its own ({tris}), and each stays in the .glb. Give the object the shape at the origin and place it with object(name, shape).position(x, y, z) (and .rotate(...)): it is then made once and every copy shares one mesh"
            )
        };
        if let Some(l) = list[g[0]]["warnings"].as_array_mut() {
            l.push(Value::from(w));
        }
    }
}

/// Whether a shape is one primitive under moves, turns, names and paint.
fn one_primitive(s: &crate::sdf::Sdf) -> bool {
    use crate::sdf::Sdf;
    match s {
        Sdf::Prim { .. } => true,
        Sdf::Transform { child, .. } | Sdf::Named { child, .. } => one_primitive(child),
        _ => false,
    }
}

/// Why objects of the very same shape were meshed apart: the settings that
/// differ (each changes the mesh), or what they take from their parents.
fn apart_reason<'a>(objs: impl Iterator<Item = &'a BuiltObject>) -> String {
    let objs: Vec<&BuiltObject> = objs.collect();
    if let Some(o) = objs.iter().find(|o| o.alike.is_none()) {
        return format!(
            "{} has a skeleton, bends with its parent's skin or has children on its bones, and such objects are always made on their own",
            o.path
        );
    }
    let maps: Vec<serde_json::Map<String, Value>> = objs.iter().filter_map(|o| serde_json::from_str(o.alike.as_deref()?).ok()).collect();
    let mut fields: Vec<String> = Vec::new();
    for m in &maps {
        for (k, v) in m {
            if k != "shape" && !fields.contains(k) && maps.iter().any(|n| n.get(k) != Some(v)) {
                fields.push(k.clone());
            }
        }
    }
    // The same shape, written differently in the scene (shared pieces kept
    // under other names in defs, by a scene written by hand or another tool).
    if fields.is_empty() && maps.windows(2).any(|w| w[0].get("shape") != w[1].get("shape")) {
        return "their shapes are written differently in the scene (the same pieces kept under other names in its defs), though they come out the same. Write the shape once and use it for each, and they share one mesh".to_string();
    }
    if fields.is_empty() {
        "their parent groups give them different sizes, cells or tolerance (scale, voxelSize or tolerance on a group above them). Give them the same, or move them under one parent, and they share one mesh".to_string()
    } else {
        format!(
            "their settings differ ({}), and each changes the mesh. Give them the same {} and they are made once, every copy sharing one mesh (setInto, layered, pieces, children and where each sits do not matter)",
            fields.join(", "),
            if fields.len() == 1 { "setting" } else { "settings" }
        )
    }
}

/// A fingerprint of a shape with its outer moves and turns taken off (none
/// when it has none, or is scaled: a stretched copy meshes differently).
fn moved_key(s: &crate::sdf::Sdf) -> Option<u64> {
    use crate::sdf::Sdf;
    let mut node = s;
    let mut moved = false;
    loop {
        match node {
            Sdf::Transform { s, child, .. } if (*s - glam::Vec3::ONE).abs().max_element() < 1e-6 => {
                moved = true;
                node = child;
            }
            _ => break,
        }
    }
    moved.then(|| shape_hash(node))
}

/// A hash of a shape's whole tree (its debug text, streamed).
fn shape_hash(s: &crate::sdf::Sdf) -> u64 {
    use std::hash::Hasher;
    struct W(std::collections::hash_map::DefaultHasher);
    impl std::fmt::Write for W {
        fn write_str(&mut self, t: &str) -> std::fmt::Result {
            self.0.write(t.as_bytes());
            Ok(())
        }
    }
    let mut w = W(Default::default());
    let _ = std::fmt::Write::write_fmt(&mut w, format_args!("{s:?}"));
    w.0.finish()
}

/// Many parts of one object that are one shape moved or turned (a row of
/// cannons in one union): as objects of their own they would be made once.
fn moved_parts_hint(o: &BuiltObject) -> Option<String> {
    const HEAVY: usize = 20_000;
    let tris = o.mesh.indices.len() / 3;
    if tris < HEAVY {
        return None;
    }
    let parts = crate::union_parts(&o.shape);
    if parts.len() < 4 || parts.len() > 2000 {
        return None;
    }
    // Only parts clear of the rest (rivets on a boiler, fused into it, cannot
    // be objects of their own).
    let boxes: Vec<Aabb> = parts.iter().map(crate::bounds::bounds).collect();
    let mut count: std::collections::HashMap<u64, usize> = Default::default();
    for (i, p) in parts.iter().enumerate() {
        if boxes.iter().enumerate().any(|(j, b)| j != i && overlaps(b, &boxes[i])) {
            continue;
        }
        if let Some(h) = moved_key(p) {
            *count.entry(h).or_default() += 1;
        }
    }
    let n = count.values().copied().max()?;
    // A handful or more; thousands (cobbles) are better as one.
    if !(4..=500).contains(&n) {
        return None;
    }
    Some(format!(
        "{tris} triangles, with {n} parts that are the same shape only moved or turned (shape.move(...) in one union): inside one object each is meshed again and stays in the .glb {n} times. Make each its own object of the shape at the origin, placed with object(name, shape).position(x, y, z) (and .rotate(...)): it is then made once and every copy shares one mesh"
    ))
}

/// When a heavy object is mostly a `repeat` of a small shape: suggest making
/// each copy its own object (made once, simplified once, one mesh in the file).
fn repeat_hint(o: &BuiltObject) -> Option<String> {
    use crate::sdf::Sdf;
    const HEAVY: usize = 20_000;
    let tris = o.mesh.indices.len() / 3;
    if tris < HEAVY {
        return None;
    }
    // The most copies of one repeat reached through unions, moves and paint
    // (not one inside a cut: those make holes, not copies). Copies fused into
    // another shape (rivets on a helmet's bowl: a union with something they
    // overlap, or a smooth one) cannot be objects of their own.
    fn most(s: &Sdf) -> f32 {
        match s {
            Sdf::Repeat { count, child, .. } => (count.x.max(1.0) * count.y.max(1.0) * count.z.max(1.0)).max(most(child)),
            Sdf::RadialRepeat { count, child, .. } => count.max(most(child)),
            Sdf::Union { children, k } => {
                let boxes: Vec<Aabb> = children.iter().map(crate::bounds::bounds).collect();
                let fused = |i: usize| *k > 0.0 || boxes.iter().enumerate().any(|(j, b)| j != i && overlaps(b, &boxes[i]));
                children.iter().enumerate().map(|(i, c)| if fused(i) { 0.0 } else { most(c) }).fold(0.0, f32::max)
            }
            Sdf::Paint { base: c, .. } | Sdf::Picture { base: c, .. } | Sdf::Subtract { base: c, .. } => most(c),
            Sdf::Named { child, .. } | Sdf::Transform { child, .. } | Sdf::Mirror { child, .. } | Sdf::Round { child, .. } | Sdf::Lift { child, .. } | Sdf::Warp { child, .. } => most(child),
            _ => 0.0,
        }
    }
    let n = most(&o.shape).round() as usize;
    // A handful is not worth it; thousands (cobbles, planks) are better as one.
    if !(4..=500).contains(&n) {
        return None;
    }
    Some(format!(
        "{tris} triangles, mostly {n} copies made with repeat(...): copies inside one object stay in the file {n} times (and copies that touch or come within two cells of each other are meshed together, each one again: slow). Make each copy its own object of the same shape (object(name, shape).position(...)): the shape is made once and every copy shares one mesh in the .glb"
    ))
}

/// Whether two boxes share some space (not only a face).
fn overlaps(a: &Aabb, b: &Aabb) -> bool {
    !a.is_empty() && !b.is_empty() && a.min.cmplt(b.max).all() && b.min.cmplt(a.max).all()
}

/// One object's report (without its children's), and its world bounds.
fn object_report(obj: &BuiltObject, mats: &Materials, placed: &[crate::bake::Placed], plans: &Plans, world: Mat4, scene_words: &std::collections::BTreeSet<String>, thin: &ThinCache) -> (Value, Aabb, Vec<Vec<Vec3>>) {
    let mut laps = Laps::new();
    let m = &obj.mesh;
    let local = Aabb::from_points(m.positions.iter().map(|p| Vec3::from(*p)));
    let wpos: Vec<Vec3> = m.positions.iter().map(|p| world.transform_point3(Vec3::from(*p))).collect();
    let wb = Aabb::from_points(wpos.iter().copied());

    // A mirrored object (negative determinant) has its triangles' winding reversed in
    // world space; undo that so its volume stays positive.
    let mut volume = 0.0f64;
    for t in m.indices.chunks_exact(3) {
        let (a, b, c) = (wpos[t[0] as usize], wpos[t[1] as usize], wpos[t[2] as usize]);
        volume += signed_volume(a, b, c, wb.center());
    }

    let mut warnings = Vec::new();
    let to_local_m = world.inverse();
    let clear: Vec<bool> = m.materials.iter().map(|&i| mats.list.get(i as usize).is_some_and(|m| m.opacity < 0.999)).collect();
    let pieces = components(&m.indices, &wpos, world.determinant().signum() as f64, &clear, &obj.joined);
    let (open_edges, non_manifold_edges, open_ends) = edge_stats(&m.indices);
    laps.lap("pieces");
    if m.is_empty() && (!obj.children.is_empty() || obj.strands.is_some()) {
        // A pure group, or strands only; nothing to warn about.
    } else if m.is_empty() {
        warnings.push("object has no surface (empty shape, everything subtracted, or smaller than a voxel)".to_string());
    }
    // The smallest named part around a point, to say where a piece is.
    let part_bounds: Vec<(&str, Aabb)> = obj
        .parts
        .iter()
        .filter(|(_, b)| !b.is_empty())
        .map(|(n, b)| (n.as_str(), Aabb::from_points(b.corners().map(|p| world.transform_point3(p)))))
        .collect();
    // Each part's own field, to tell which part's surface a point is really on
    // (bounds overlap, and a rotated part's bounds are loose).
    let part_fields: std::collections::HashMap<&str, crate::sdf::Sdf> = part_bounds
        .iter()
        .filter_map(|(n, _)| crate::rig::part_field(&obj.shape, &[n.to_string()]).map(|f| (*n, f)))
        .collect();
    laps.lap("part fields");
    let to_local = world.inverse();
    let part_at = |p: Vec3| -> Option<&str> {
        let g = Vec3::splat(obj.voxel_size);
        let local = to_local.transform_point3(p);
        // Nearest surface first (to within a voxel); among parts on the same
        // surface (one inside another), the smallest.
        let mut near: Vec<(&str, f32, f32)> = part_bounds
            .iter()
            .filter(|(_, b)| p.cmpge(b.min - g).all() && p.cmple(b.max + g).all())
            .map(|(n, b)| {
                let d = part_fields.get(n).map(|f| f.dist(local).abs()).unwrap_or(f32::MAX);
                (*n, (d / obj.voxel_size).floor(), b.size().length())
            })
            // Only a part whose surface is close by: a far one says nothing.
            .filter(|&(_, d, _)| d <= 4.0)
            .collect();
        near.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
        near.first().map(|(n, _, _)| *n)
    };
    if open_edges > 0 {
        let pos: Vec<Vec3> = open_ends.iter().map(|&i| Vec3::from(m.positions[i as usize])).collect();
        warnings.push(format!(
            "mesh has {open_edges} open edges (holes in the surface): {}",
            places(&clusters(&pos, obj.voxel_size * 3.0), &pos, &world, &part_at)
        ));
    }
    laps.lap("open edges");
    let describe = |p: &Piece| -> String {
        let at = format!("{} triangles at {:?} size {:?}", p.triangles, r3(p.bounds.center()), r3(p.bounds.size()));
        match part_at(p.spot) {
            Some(n) => format!("{at} (in part {n:?})"),
            None => at,
        }
    };
    let (solid, hollow): (Vec<&Piece>, Vec<&Piece>) = pieces.iter().partition(|p| p.volume >= 0.0);
    // Bits broken off the point of a tapering part (a cone's tip, a claw) where
    // it gets thinner than the grid: the point is meant, and the bit is still
    // part of it. Not counted as pieces.
    let local_pos: Vec<Vec3> = m.positions.iter().map(|p| Vec3::from(*p)).collect();
    let biggest = solid.iter().map(|p| p.triangles).max().unwrap_or(0);
    // (bits still joined in the shape: where, and whether a point.)
    let mut broken: Vec<(Vec3, bool)> = Vec::new();
    let many = solid.len() > 300;
    let solid: Vec<&Piece> = solid
        .into_iter()
        .filter(|p| {
            // (Many bits: not looked at one by one, it would take long.)
            if p.triangles == biggest || many || p.bounds.size().max_element() > obj.voxel_size * 6.0 * world_scale(&world) {
                return true;
            }
            let own = Aabb::from_points(p.bounds.corners().map(|c| to_local_m.transform_point3(c))).expand(obj.voxel_size * 0.5);
            match thin_bit(&obj.shape, to_local_m.transform_point3(p.spot), &local_pos, Some(&own), obj.voxel_size) {
                Some(tip) => {
                    broken.push((p.spot, tip));
                    false
                }
                None => true,
            }
        })
        .collect();
    // A space behind glass can be seen: not a hidden one.
    let hollow: Vec<&Piece> = hollow.into_iter().filter(|p| !p.see_through).collect();
    // A mirrored shape with one piece on each side (a pair of headlights made
    // with .mirror("x")) is meant to be apart.
    fn mirror_copies(s: &crate::sdf::Sdf) -> Option<usize> {
        use crate::sdf::Sdf;
        match s {
            Sdf::Named { child, .. } | Sdf::Transform { child, .. } => mirror_copies(child),
            Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => mirror_copies(base),
            Sdf::Mirror { axes, .. } => Some(1 << axes.iter().filter(|&&a| a).count()),
            _ => None,
        }
    }
    // A drawing (carved lettering, a pierced screen, an ornament) is made of
    // many bits on purpose, like text: as many pieces as it makes are expected.
    fn has_drawing(s: &crate::sdf::Sdf) -> bool {
        use crate::sdf::Sdf;
        match s {
            Sdf::Prim { prim: crate::prim::Prim::Drawing { .. }, .. } => true,
            Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().any(has_drawing),
            Sdf::Subtract { base, cut, .. } => has_drawing(base) || has_drawing(cut),
            other => crate::bounds::single_child(other).is_some_and(has_drawing),
        }
    }
    let drawn = obj.expected_pieces.is_none() && has_drawing(&obj.shape);
    // A name in the plural ("sparks", "coals_glow", "roof_planks") says the
    // pieces are many on purpose.
    // (A mirrored shape still expects its own count: two lights a side is news.)
    let many_named = obj.expected_pieces.is_none() && mirror_copies(&obj.shape).is_none() && crate::sanity::plural_name(&obj.name);
    let expected = obj
        .expected_pieces
        .map(|n| n as usize)
        .or_else(|| mirror_copies(&obj.shape).filter(|&n| n == solid.len()))
        .or_else(|| (drawn || many_named).then_some(solid.len()));
    let fits = |n: usize| if obj.pieces_up_to { solid.len() <= n } else { solid.len() == n };
    // The pieces' corners, when they are warned about: if each one sits on
    // another object (rivets on a boiler), the scene holds them (see `report`).
    let mut piece_samples = Vec::new();
    if solid.len() > 1 && expected.is_none_or(|n| !fits(n)) {
        if solid.len() <= 2000 {
            piece_samples = solid.iter().map(|p| p.samples.clone()).collect();
        }
        let list: Vec<String> = solid.iter().take(6).map(|p| describe(p)).collect();
        let more = if solid.len() > 6 { format!("; and {} more", solid.len() - 6) } else { String::new() };
        warnings.push(format!(
            "{PIECES_WARNING}{} separate pieces that do not touch, or touch only along a line or at a point{}: {}{more}. If they are meant to be apart (a pair of eyes), say so with pieces({}) or a name in the plural (\"sparks\", \"roof_planks\"); otherwise move or grow parts until they overlap",
            solid.len(),
            expected.map(|n| format!(" (expected {n})")).unwrap_or_default(),
            list.join("; "),
            solid.len()
        ));
    } else if let Some(n) = expected.filter(|&n| !fits(n)) {
        warnings.push(format!("object is one piece, but pieces({n}) says it should be {n}"));
    }
    // One piece, but parts joined only along a line or at a point.
    if solid.len() == 1 && !m.indices.is_empty() {
        let size = local.size().max_element();
        let e = (obj.voxel_size * 0.5).max(size * 0.002);
        // Spread points, and the mesh's corners too: where two parts touch at
        // a point, there are corners but too little area to be sampled.
        let mut pts = crate::sanity::surface_points(&m.positions, &m.indices, 20000);
        let every = (m.positions.len() / 20000).max(1);
        pts.extend(m.positions.iter().step_by(every).map(|p| Vec3::from(*p)));
        for (at, a, b) in line_touches(&obj.shape, &pts, e, &world).into_iter().take(4) {
            warnings.push(format!(
                "{a} and {b} only touch along a line or at a point, at {:?}: nothing holds them together there (a printed or real one breaks apart). Let one go a little into the other, or keep them apart",
                r3(world.transform_point3(at))
            ));
        }
    }
    laps.lap("line touches");
    if !hollow.is_empty() && !obj.cloth {
        let cuts = hollow_makers(&obj.shape, &world);
        let list: Vec<String> = hollow.iter().take(4).map(|p| format!("{}{}", describe(p), hollow_cause(&p.bounds, &cuts))).collect();
        warnings.push(format!(
            "{} hollow space(s) sealed inside the solid, which no one can see but cost triangles: {}. Usually a cut that sits fully inside or stops short of the outside, or a part inside another that was subtracted",
            hollow.len(),
            list.join("; ")
        ));
    }
    warnings.extend(obj.thin.iter().cloned());
    warnings.extend(paint_notes(obj, mats, &world));
    // Crumbs off the point of a tapering part are meant (see `tip_bit`).
    let crumbs: Vec<Vec3> = obj.crumbs.iter().copied().filter(|c| obj.crumbs.len() > 300 || thin_bit(&obj.shape, *c, &local_pos, None, obj.voxel_size) != Some(true)).collect();
    // Bits that came apart only in the mesh, where a part (not a point) is
    // thinner than the grid: not pieces of their own, but detail lost.
    let lost: Vec<Vec3> = broken.iter().filter(|b| !b.1).map(|b| b.0).collect();
    let spots = |ps: &mut dyn Iterator<Item = Vec3>, n: usize, most: usize| -> String {
        let list: Vec<String> = ps
            .take(most)
            .map(|p| {
                let at = part_at(p).map(|n| format!(" (in part {n:?})")).unwrap_or_default();
                format!("{:?}{at}", r3(p))
            })
            .collect();
        let more = if n > most { format!(" and {} more", n - most) } else { String::new() };
        format!("{}{more}", list.join(", "))
    };
    let bits = |n: usize| format!("{n} small bit(s) came apart from the rest (in the shape they are joined, so they are not counted as pieces)");
    if obj.cloth {
    } else if !crumbs.is_empty() {
        let also = if lost.is_empty() { String::new() } else { format!("; and {}, at {}", bits(lost.len()), spots(&mut lost.iter().copied(), lost.len(), 3)) };
        warnings.push(format!(
            "removed {} loose crumb(s) smaller than 2 voxels, at {}{also}: a part there is thinner than the grid can show (make it thicker or use a smaller voxelSize)",
            crumbs.len(),
            spots(&mut crumbs.iter().map(|c| world.transform_point3(*c)), crumbs.len(), 6)
        ));
    } else if !lost.is_empty() {
        warnings.push(format!(
            "{}, at {}: a part there is thinner than the grid can show. Make it thicker or lower voxelSize if it should hold together",
            bits(lost.len()),
            spots(&mut lost.iter().copied(), lost.len(), 4)
        ));
    }
    laps.lap("pieces and crumbs");
    // A cloth is thin on purpose, and made from its own surface at a cell
    // sized for its thickness: nothing to say, and measuring it on its fine
    // cells took 13 to 17 s a banner.
    if !obj.cloth && !obj.exact && !obj.thin.iter().any(|w| w.contains("shell wall")) {
        // (Made exactly: no cells to be thin against.)
        if let Some(w) = thin_walls(obj, &world, &part_at, thin) {
            warnings.push(w);
        }
    }
    laps.lap("thin walls");
    if let Some(max) = obj.max_triangles {
        if m.triangle_count() > max as usize {
            warnings.push(format!(
                "{} triangles, over the maxTriangles budget of {max}: simplifying further would break the surface",
                m.triangle_count()
            ));
        } else if let Some(off) = budget_strain(obj) {
            // The budget made simplification go past its tolerance: say how far.
            warnings.push(format!(
                "maxTriangles({max}) pushed the mesh up to {} off the exact shape (its tolerance is {}): flat faces show dents and wedges there, in the mesh and in its baked pictures. Raise maxTriangles, or leave it out to see how many triangles the shape needs at its tolerance",
                length(off),
                length(obj.tolerance)
            ));
        }
    }
    if obj.voxel_size > obj.requested_voxel * 1.001 {
        warnings.push(format!(
            "voxel size {} would need more than 4096 cells along a side or over a billion in all (1024 cubed); meshed with {} instead (coarser). Split the object or raise voxelSize",
            sig(obj.requested_voxel),
            sig(obj.voxel_size)
        ));
    }
    // The whole object thinner than 2 voxels (named thin parts are reported above).
    let min_side = if local.is_empty() { 0.0 } else { local.size().min_element() };
    if !m.is_empty() && !obj.exact && obj.thin.is_empty() && obj.too_thin.is_none() && min_side < obj.voxel_size * 1.5 {
        warnings.push(format!(
            "thinnest side ({}) is under 1.5 voxels ({}; one voxel is {}); it may break up, {}",
            sig(min_side),
            sig(obj.voxel_size * 1.5),
            sig(obj.voxel_size),
            if obj.auto_detail.is_some() {
                "even after automatic detail: make it thicker, or set voxelSize on the object"
            } else {
                "lower voxelSize"
            }
        ));
    }

    // Triangles per material, in material table order.
    let mut per_mat = vec![0usize; mats.list.len()];
    for m in m.triangle_materials() {
        per_mat[m as usize] += 1;
    }
    let mut materials = serde_json::Map::new();
    for (i, n) in per_mat.iter().enumerate() {
        if *n > 0 {
            materials.insert(mats.list[i].name.clone(), json!(n));
            // Varnish, sheen, see-through and subsurface settings that do
            // nothing or fight each other.
            for w in mats.list[i].optics_warnings() {
                warnings.push(format!("material {:?}: {w}", mats.list[i].name));
            }
        }
    }

    // Named parts. Repeated names get an index so every entry is distinct.
    let mut totals = std::collections::HashMap::new();
    for (n, _) in &obj.parts {
        *totals.entry(n.as_str()).or_insert(0usize) += 1;
    }
    let mut counters = std::collections::HashMap::new();
    let parts: Vec<Value> = obj
        .parts
        .iter()
        .map(|(n, b)| {
            let label = if totals[n.as_str()] > 1 {
                let c = counters.entry(n.as_str()).or_insert(0usize);
                *c += 1;
                format!("{n}[{}]", *c - 1)
            } else {
                n.clone()
            };
            let wb = if b.is_empty() {
                Aabb::EMPTY
            } else {
                Aabb::from_points(b.corners().map(|p| world.transform_point3(p)))
            };
            json!({ "name": label, "worldBounds": bounds_json(&wb) })
        })
        .collect();

    // Where a list of vertices lies, grouped into nearby areas.
    let loose_places = |ids: &[u32]| -> String {
        let pos: Vec<Vec3> = ids.iter().map(|&i| Vec3::from(m.positions[i as usize])).collect();
        places(&clusters(&pos, obj.voxel_size * 3.0), &pos, &world, &part_at)
    };
    // Some of the surface with no material among parts that have one: a part
    // left out of .material() comes out the plain default (a white blob).
    // A part with its own .color() but no material is fine: only the ones left
    // the default gray-white with no material count.
    let tm = m.triangle_materials();
    let is_plain = |t: &[u32], mt: u32| {
        mt == crate::material::DEFAULT_MATERIAL
            && t.iter().all(|&i| {
                m.colors
                    .get(i as usize)
                    .map_or(true, |c| Vec3::from(*c).distance(crate::color::DEFAULT_COLOR) < 0.02)
            })
    };
    let plain = m.indices.chunks_exact(3).zip(&tm).filter(|(t, &mt)| is_plain(t, mt)).count();
    let total: usize = per_mat.iter().sum();
    let some_material = per_mat.first().copied().unwrap_or(0) < total;
    if plain > 0 && some_material {
        let mut ids: Vec<u32> = m
            .indices
            .chunks_exact(3)
            .zip(&tm)
            .filter(|(t, &mt)| is_plain(t, mt))
            .flat_map(|(t, _)| t.iter().copied())
            .collect();
        // Grouped by touch: big flat triangles' corners are far apart.
        let longest = m
            .indices
            .chunks_exact(3)
            .zip(&tm)
            .filter(|(t, &mt)| is_plain(t, mt))
            .map(|(t, _)| {
                let p = |k: usize| Vec3::from(m.positions[t[k] as usize]);
                p(0).distance(p(1)).max(p(1).distance(p(2))).max(p(2).distance(p(0)))
            })
            .fold(0.0f32, f32::max);
        ids.sort_unstable();
        ids.dedup();
        let pos: Vec<Vec3> = ids.iter().map(|&i| Vec3::from(m.positions[i as usize])).collect();
        warnings.push(format!(
            "{plain} of its {total} triangles have no material (they come out plain white), while the rest do: a part left out of .material()? At {}",
            places(&clusters(&pos, (obj.voxel_size * 3.0).max(longest * 1.01)), &pos, &world, &part_at)
        ));
    }
    laps.lap("materials");
    let skeleton = obj.rig.as_ref().map(|rig| {
        let stats = weight_stats(&rig.joints, &rig.weights, rig.bones.len());
        let any_parts = rig.bones.iter().any(|b| !b.parts.is_empty());
        // A small blend makes parts stiff (what a machine wants: the README's
        // `skeleton(...).blend(0.005)`). Said only where the surface runs on
        // from that bone's part to another bone's, which then snaps from one
        // to the other within a cell instead of bending.
        let dominant_of = |v: usize| -> Option<usize> {
            let (j, w) = (rig.joints.get(v)?, rig.weights.get(v)?);
            let k = (0..w.len()).max_by(|&a, &b| w[a].total_cmp(&w[b]))?;
            Some(j[k] as usize)
        };
        let seam = |bone: usize| -> usize {
            m.indices
                .chunks_exact(3)
                .filter(|t| {
                    let d: Vec<Option<usize>> = t.iter().map(|&v| dominant_of(v as usize)).collect();
                    d.contains(&Some(bone)) && d.iter().any(|x| x.is_some() && *x != Some(bone))
                })
                .count()
        };
        if let Some((b, n)) = rig.bones.iter().enumerate().filter(|(_, b)| b.blend < obj.voxel_size).map(|(i, b)| (b, seam(i))).find(|(_, n)| *n > 0) {
            warnings.push(format!(
                "bone {:?}: blend {} is under one voxel ({}), and its surface runs on into another bone's ({n} triangles where they meet): there the skin snaps from one bone to the other within a cell instead of bending. Right for a machine's stiff parts; for skin that should bend there, raise blend or lower voxelSize",
                b.name,
                sig(b.blend),
                sig(obj.voxel_size)
            ));
        }
        let dominant = &stats.dominant;
        let bones: Vec<Value> = rig
            .bones
            .iter()
            .zip(dominant)
            .enumerate()
            .map(|(i, (b, &n))| {
                let axes = [b.rest * Vec3::X, b.rest * Vec3::Y, b.rest * Vec3::Z]
                    .map(|a| v3(world.transform_vector3(a).normalize_or_zero()));
                // Control bones (no parts while others have some) move only their
                // children and attached objects, so they are expected to own no vertices.
                let control = b.parts.is_empty() && any_parts;
                let carries = obj.children.iter().any(|c| c.attach.as_deref() == Some(b.name.as_str()));
                if n == 0 && !m.is_empty() && !control && !carries {
                    warnings.push(format!("bone {:?} is not the main influence of any vertex", b.name));
                }
                json!({
                    "name": b.name,
                    "parent": b.parent.map(|p| rig.bones[p].name.clone()),
                    "head": v3(world.transform_point3(b.head)),
                    "tail": v3(world.transform_point3(b.tail)),
                    "parts": b.parts,
                    "orient": b.orient,
                    // The bone's own X, Y, Z axes in world space (pose rotations use them).
                    "axes": axes,
                    // Vertices this bone moves most, and all vertices it moves at all.
                    "vertices": n,
                    "touches": stats.touches[i],
                })
            })
            .collect();
        for c in &rig.crowded {
            let (b, by) = (&rig.bones[c.bone], &rig.bones[c.by]);
            warnings.push(format!(
                "bone {:?} moves only {} of the {} vertices nearest to it (its parts: {}); bone {:?} moves more of them, because its parts ({}) cover that area. The {:?} bone will barely bend its area: keep its parts from sinking inside {:?}'s parts, give the overlap to it, or raise its strength (that only helps where its own parts reach the surface, and a stronger bone also takes skin from the parts around it: posed, a limb set too strong can push into the body or drag the body's skin with it, so check a posed render)",
                b.name,
                c.own,
                c.near,
                b.parts.join(", "),
                by.name,
                by.parts.join(", "),
                b.name,
                by.name
            ));
        }
        for n in &rig.ik_notes {
            warnings.push(n.clone());
        }
        for w in limbs_through_body(&m, rig) {
            warnings.push(w);
        }
        // Outside every part is fine where the weights still change smoothly
        // (a skirt or cape follows the nearest bones); only where they jump
        // from one bone to another across one edge does the mesh tear when posed.
        let blends: Vec<f32> = rig.bones.iter().map(|b| b.blend).collect();
        let (torn, pairs) = weight_jumps(m, &rig.joints, &rig.weights, &blends, &rig.unbound_vertices);
        if !torn.is_empty() {
            let bone = |i: usize| rig.bones.get(i).map_or_else(|| format!("bone {i}"), |b| format!("{:?}", b.name));
            warnings.push(format!(
                "{} vertices are outside every bone's parts and their weights jump from one bone to another between neighbors ({}){}: the mesh tears or stretches there when posed. Give those places to a bone's parts, or raise those bones' blend",
                torn.len(),
                loose_places(&torn),
                jump_bones(&pairs, bone)
            ));
        }
        json!({
            "bones": bones,
            "poses": rig.poses.keys().collect::<Vec<_>>(),
            "maxInfluences": stats.max_influences,
            "sharedVertices": stats.shared,
            // Weighted by distance to the bones only (no warning while smooth).
            "outsideParts": rig.unbound_vertices.len(),
        })
    });
    let follow = obj.follow.as_ref().map(|f| {
        let (torn, pairs) = weight_jumps(m, &f.joints, &f.weights, &f.blends, &f.unbound_vertices);
        if !torn.is_empty() {
            warnings.push(format!(
                "followSkin: {} vertices are outside every bone's parts (up to {} from the parent's surface) and their weights jump from one bone to another between neighbors ({}){}: the mesh tears or stretches there when posed. Raise those bones' blend, or bring that part closer to the body",
                torn.len(),
                sig(f.unbound_distance),
                loose_places(&torn),
                jump_bones(&pairs, |i| f.bone_names.get(i).map_or_else(|| format!("bone {i}"), |n| format!("{n:?}")))
            ));
        }
        let stats = weight_stats(&f.joints, &f.weights, usize::MAX);
        json!({
            "maxInfluences": stats.max_influences,
            "sharedVertices": stats.shared,
            "outsideParts": f.unbound_vertices.len(),
            "outsidePartsUpTo": sig(f.unbound_distance),
        })
    });

    laps.lap("skeleton");
    let mut report = json!({
        "path": obj.path,
        "vertices": m.positions.len(),
        "triangles": m.triangle_count(),
        "voxelSize": sig(obj.voxel_size),
        "localBounds": bounds_json(&local),
        "worldBounds": bounds_json(&wb),
        // Four significant digits: a 10 mm bead is 5.2e-7, not 0.
        "volume": sig((volume * world.determinant().signum() as f64) as f32),
        "pieces": solid.len(),
        "hollowSpaces": hollow.len(),
        "pieceList": pieces.iter().take(20).map(|p| {
            let mut v = json!({ "triangles": p.triangles, "worldBounds": bounds_json(&p.bounds) });
            if p.volume < 0.0 { v["hollow"] = json!(true); }
            if let Some(n) = part_at(p.spot) { v["part"] = json!(n); }
            v
        }).collect::<Vec<_>>(),
        "openEdges": open_edges,
        "nonManifoldEdges": non_manifold_edges,
        "materials": materials,
        // Materials on the surface that own no triangles (with textures, thin
        // paints live only in the pictures).
        "paints": obj.surface_materials.iter().filter(|&&i| per_mat.get(i as usize).copied().unwrap_or(0) == 0).map(|&i| mats.list[i as usize].name.clone()).collect::<Vec<_>>(),
        "parts": parts,
        "warnings": warnings,
    });
    if let Some(st) = &obj.strands {
        let (v, w) = strands_report(st, mats, world);
        report["strands"] = v;
        report["warnings"].as_array_mut().unwrap().extend(w.into_iter().map(Value::from));
    }
    // A look-alike (only moved or turned) built once: the mesh it shares, and
    // whether its pictures, baked where it stands, are its own in the file.
    if let Some(of) = &obj.copy_of {
        report["sameMeshAs"] = json!(of);
        if let Some(why) = own_pictures_why(obj, world, mats, plans) {
            {
                report["ownPicturesInFile"] = json!(format!("its pictures are baked where it stands ({why}), so the file keeps its own pictures (the mesh is shared)"));
            }
        }
    }
    if let Some((t, need, by_budget)) = obj.too_thin {
        // Which limit stopped it: the cells on its surface, or the guard against
        // cells over 1000 times finer than the scene's.
        let limit = if by_budget { "more than about 4 million over its surface" } else { "over 1000 times finer than the scene's cells" };
        let w = if t == 0.0 && m.indices.is_empty() {
            format!(
                "it came out empty even with automatic detail (cells of {}): its walls are too thin to find. Make them thicker, or set voxelSize on the object",
                sig(need)
            )
        } else if t == 0.0 {
            format!(
                "it is too small or thin even for automatic detail (it needs cells of about {}, {limit}): it may have holes or be missing. Make it bigger or thicker, or set voxelSize on the object",
                sig(need)
            )
        } else {
            // Where: the walls thinner than two of the cells it was made with.
            let found = thin_areas(m, &obj.field, obj.fine_voxel.unwrap_or(obj.voxel_size));
            let areas: Vec<Vec<usize>> = found.into_iter().map(|a| a.0).collect();
            let pos: Vec<Vec3> = m.positions.iter().map(|p| Vec3::from(*p)).collect();
            let at = if areas.is_empty() { String::new() } else { format!(", {}", places(&areas, &pos, &world, &part_at)) };
            format!(
                "walls about {} thick are too thin even for automatic detail (they need cells of about {}, {limit}){at}: they may have holes or be missing. Make them thicker, or set voxelSize on the object (a small part of its own can have small cells)",
                sig(t),
                sig(need)
            )
        };
        report["warnings"].as_array_mut().unwrap().push(json!(w));
    }
    if let Some(fine) = obj.fine_voxel {
        report["autoDetail"] = json!(format!(
            "thin parts made on their own with cells of {} (the rest with cells of {}), so they keep no holes and the rest needs no small cells. Set voxelSize on this object to choose yourself",
            sig(fine),
            sig(obj.voxel_size)
        ));
    } else if let Some(from) = obj.auto_detail {
        report["autoDetail"] = json!(format!(
            "thin walls: meshed with smaller cells ({} instead of {}) so they keep no holes. Set voxelSize on this object to choose yourself",
            sig(obj.voxel_size),
            sig(from)
        ));
        // Where the walls (or gaps) thinner than the first cells are.
        let at = thin_places(m, &obj.field, from, &world, &part_at);
        if !at.is_empty() {
            let s = report["autoDetail"].as_str().unwrap_or_default().to_string();
            report["autoDetail"] = json!(format!("{s}. Thinner than 1.5 of the first cells: {at}"));
        }
        // The whole object made much finer for a few thin bits (a sliver of
        // stone left between two cuts) is slow and heavy: say where they are.
        if from >= obj.voxel_size * 2.0 {
            // A small thing (a gem in a hoard) gets cells for its size.
            let mid = {
                let mut v = local.size().to_array();
                v.sort_by(f32::total_cmp);
                v[1]
            };
            let w = if mid < from * 3.0 {
                format!(
                    "the whole object was made with cells of {} instead of {} ({:.0} times as many), because it is small: its middle side ({}) is under 3 cells of {}. That is usually right; set voxelSize on it (or on a group around it) to choose yourself",
                    sig(obj.voxel_size),
                    sig(from),
                    (from / obj.voxel_size).powi(2),
                    sig(mid),
                    sig(from)
                )
            } else {
                let at = if at.is_empty() { String::new() } else { format!(" They are: {at}.") };
                format!(
                    "the whole object was made with cells of {} instead of {} (up to {:.0} times as many; on a big mesh, flat stretches get bigger cells again), because some walls, or gaps between two parts, are thinner than 1.5 cells of {}.{at} If those are not meant (a sliver left between two cuts, two plates a few millimeters apart), thicken or remove them, let the parts overlap or move them further apart; or give them an object of their own, or set voxelSize on this one",
                    sig(obj.voxel_size),
                    sig(from),
                    (from / obj.voxel_size).powi(2),
                    sig(from)
                )
            };
            report["warnings"].as_array_mut().unwrap().push(json!(w));
        }
    }
    laps.lap("thin areas");
    if !obj.lods.is_empty() {
        report["lods"] = json!(obj.lods.iter().map(|l| l.triangle_count()).collect::<Vec<_>>());
    }
    if obj.lods_asked > 0 && m.triangle_count() > 0 {
        if obj.rig.is_some() || obj.follow.is_some() {
            report["warnings"].as_array_mut().unwrap().push(json!(
                "lods: none made, the mesh bends with a skeleton (its weights follow the full mesh)"
            ));
        } else if obj.lods.len() < obj.lods_asked {
            // A level that could not get a fifth smaller within its error.
            report["lodsDropped"] = json!(obj.lods_asked - obj.lods.len());
        }
    }
    if let Some(why) = obj.collision_skipped {
        report["warnings"].as_array_mut().unwrap().push(json!(format!("collision: none made, {why}")));
    }
    if let Some(c) = &obj.collider {
        let written = crate::collide::written(c, world);
        report["collision"] = json!({ "shape": written.name(), "fill": sig(c.fill) });
        if written.name() != c.shape.name() {
            report["collision"]["fitted"] = json!(c.shape.name());
            report["warnings"].as_array_mut().unwrap().push(json!(format!(
                "collision {} became a hull: the object is stretched unevenly (a stretched {} is no longer one). Stretch the shape itself instead of the object's scale to keep it",
                c.shape.name(), c.shape.name()
            )));
        }
        if world.determinant() < 0.0 {
            report["warnings"].as_array_mut().unwrap().push(json!(
                "collision: the object is mirrored (a negative scale); some physics engines turn mirrored shapes inside out. Mirror the shape itself instead of the scale"
            ));
        }
        if c.fill < 0.5 && !matches!(c.shape, crate::collide::Shape::Mesh { .. }) {
            report["warnings"].as_array_mut().unwrap().push(json!(format!(
                "collision {} is much bigger than the object (the object fills {:.0}% of it): a hollow or bent thing (a cup, a chair) collides as its outside. Give its parts their own objects with collision, or use \"mesh\" for something that stays still",
                c.shape.name(),
                c.fill * 100.0
            )));
        }
    }
    // Real-world size, by what the name says the thing is: the object with its
    // children, along its own axes (a sword lying at 45 degrees is as long as
    // standing), without what it holds (children attached to a bone, or named as
    // a thing of their own: a person's spear).
    let own = held_out_bounds(obj, Mat4::IDENTITY);
    if !own.is_empty() {
        let scale = Vec3::new(world.x_axis.truncate().length(), world.y_axis.truncate().length(), world.z_axis.truncate().length());
        let longest = (own.size() * scale).max_element();
        // Only what the name is on its own: not a part of a bigger thing (a
        // camera's "bed"), not a color ("leaves_orange").
        let parents: Vec<&str> = obj.path.split('/').collect();
        let parents = &parents[..parents.len().saturating_sub(1)];
        let how = crate::sanity::reading(&obj.name, parents, scene_words);
        if let Some((thing, lo, hi)) = crate::sanity::usual_size(&obj.name).filter(|_| how == crate::sanity::Reading::Whole) {
            report["realSize"] = json!({ "thing": thing, "longest": sig(longest), "usual": [sig(lo), sig(hi)] });
        }
        if let Some((_, _, _, msg)) = crate::sanity::size_warning_as(&obj.name, longest, how) {
            report["warnings"].as_array_mut().unwrap().push(json!(msg));
        }
    }
    laps.lap("collision and size");
    // Left and right: part pairs, and the whole mesh mirrored (rigged objects in
    // their rest pose).
    if !m.indices.is_empty() {
        let size = local.size().max_element();
        let tol = (obj.voxel_size * 0.5).max(size * 0.002);
        let pts = crate::sanity::surface_points(&m.positions, &m.indices, 6000);
        let dist = |p: Vec3| obj.shape.dist(p);
        // The middle is x = 0 (where a model is usually built around) or the
        // middle of its bounds, whichever is more mirror-same.
        let mut best = (0.0f32, crate::sanity::mirror_match(&pts, &dist, 0.0, tol));
        let c = local.center().x;
        if c.abs() > tol {
            let other = crate::sanity::mirror_match(&pts, &dist, c, tol);
            if other.0 > best.1 .0 {
                best = (c, other);
            }
        }
        let (mid, (same, bad)) = best;
        // Named pairs find their own middle (a one-sided sword moves the mesh's).
        let pair_mid = crate::sanity::pair_middle(&obj.parts, Some(mid).filter(|m| *m != 0.0));
        let pairs = crate::sanity::pair_differences(&obj.parts, pair_mid, obj.voxel_size * 0.5);
        // Information only: a one-sided bit (a handle, a cap, a label) is usually
        // meant, so it is not a warning. Named pairs below are.
        let mut sym = json!({ "middle": sig(mid), "same": sig(same) });
        if same >= 0.9 {
            let pos: Vec<Vec3> = bad.iter().map(|b| b.0).collect();
            let groups = clusters(&pos, (obj.voxel_size * 3.0).max(size * 0.06));
            if !groups.is_empty() {
                sym["sticksOutAt"] = json!(places(&groups, &pos, &world, &part_at));
            }
        }
        report["symmetry"] = sym;
        for d in &pairs {
            report["warnings"].as_array_mut().unwrap().push(json!(format!("symmetry: {d}")));
        }
    }
    laps.lap("symmetry");
    let layers = layer_coverage(obj, mats, &world, placed);
    if !layers.is_empty() {
        report["layers"] = json!(layers);
    }
    laps.lap("layers");
    if let Some(sk) = skeleton {
        report["skeleton"] = sk;
    }
    if let Some(bone) = &obj.attach {
        report["attach"] = json!(bone);
    }
    if let Some(f) = follow {
        report["followSkin"] = f;
    }
    if crate::quality::wanted() && !m.indices.is_empty() && !obj.cloth {
        report["quality"] = crate::quality::object(obj, world, Some(mats)).json();
    }
    laps.lap("quality");
    laps.print(&obj.path);
    (report, wb, piece_samples)
}

/// Left/right pairs among sibling objects ("eye_l" and "eye_r"): measured in their
/// parent's space, mirrored across its x = 0, the middle of the parent's own mesh
/// (`parent_mid`) or where the pairs agree. The note goes on the left one.
fn sibling_pairs(objs: &[BuiltObject], parent_mid: Option<f32>, reports: &mut [Value]) {
    let mut parts: Vec<(String, Aabb)> = objs.iter().map(|o| (o.name.clone(), subtree_bounds(o, Mat4::IDENTITY))).collect();
    // A pair riding on different bones (a locomotive's rods on cranks set 90
    // degrees apart) is set where its bones are at rest, not mirrored: left out.
    for (l, r) in crate::sanity::pairs(&parts) {
        if objs[l].attach != objs[r].attach {
            parts[l].1 = Aabb::EMPTY;
            parts[r].1 = Aabb::EMPTY;
        }
    }
    let voxel = objs.iter().map(|o| o.voxel_size).fold(f32::INFINITY, f32::min);
    if parts.len() < 2 || !voxel.is_finite() {
        return;
    }
    let mid = crate::sanity::pair_middle(&parts, parent_mid);
    for d in crate::sanity::pair_differences(&parts, mid, voxel * 0.5) {
        let left = d.split(' ').next().unwrap_or_default();
        if let Some(r) = reports.iter_mut().find(|r| r["path"].as_str().is_some_and(|p| p == left || p.ends_with(&format!("/{left}")))) {
            r["warnings"].as_array_mut().unwrap().push(json!(format!("symmetry: {d}")));
        }
    }
}

/// Bounds of an object's mesh and its children's, in `parent`'s space, leaving out
/// what it holds: children attached to a bone, and children named as a thing of
/// their own (a "spear" or "sword" in a person's hand).
fn held_out_bounds(obj: &BuiltObject, parent: Mat4) -> Aabb {
    let mut b = Aabb::from_points(obj.mesh.positions.iter().map(|&p| parent.transform_point3(Vec3::from(p))));
    for c in &obj.children {
        if c.attach.is_some() || crate::sanity::usual_size(&c.name).is_some_and(|u| crate::sanity::usual_size(&obj.name).is_some_and(|o| o.0 != u.0)) {
            continue;
        }
        b = b.union(&held_out_bounds(c, parent * transform_matrix(&c.transform)));
    }
    b
}

/// World bounds of an object's mesh and all its children's.
fn subtree_bounds(obj: &BuiltObject, parent: Mat4) -> Aabb {
    let world = parent * transform_matrix(&obj.transform);
    let mut b = Aabb::from_points(obj.mesh.positions.iter().map(|&p| world.transform_point3(Vec3::from(p))));
    for c in &obj.children {
        b = b.union(&subtree_bounds(c, world));
    }
    b
}

/// Per pose: places where the posed mesh cuts through itself between bones that
/// are not joined (a hand through the chest, one thigh through the other).
/// Crossings already there at rest are left out; so are bones joined to each
/// other (a bent elbow folds the skin of the upper and lower arm together).
fn limbs_through_body(m: &crate::mesh::Mesh, rig: &crate::rig::Rig) -> Vec<String> {
    if m.indices.is_empty() || rig.poses.is_empty() {
        return Vec::new();
    }
    // Each triangle belongs to the bone that moves its first corner most.
    let owner: Vec<usize> = m
        .indices
        .chunks_exact(3)
        .map(|t| {
            let (j, w) = (&rig.joints[t[0] as usize], &rig.weights[t[0] as usize]);
            j[(0..j.len()).max_by(|&a, &b| w[a].total_cmp(&w[b])).unwrap_or(0)] as usize
        })
        .collect();
    let joined = |a: usize, b: usize| a == b || rig.bones[a].parent == Some(b) || rig.bones[b].parent == Some(a);
    const MOST: usize = 20_000;
    let by_bones = |mesh: &crate::mesh::Mesh| {
        let mut out: std::collections::BTreeMap<(usize, usize), (usize, Vec3)> = Default::default();
        for (ta, tb) in crate::crossing::crossing_pairs(mesh, MOST) {
            let (a, b) = (owner[ta as usize], owner[tb as usize]);
            if joined(a, b) {
                continue;
            }
            let at = Vec3::from(mesh.positions[mesh.indices[ta as usize * 3] as usize]);
            let e = out.entry((a.min(b), a.max(b))).or_insert((0, at));
            e.0 += 1;
        }
        out
    };
    let rest = by_bones(m);
    let mut warnings = Vec::new();
    for name in rig.poses.keys() {
        let mats = rig.skin_matrices(Some(name));
        let mut posed = m.clone();
        for (i, p) in posed.positions.iter_mut().enumerate() {
            let v = Vec3::from(*p);
            let (j, w) = (&rig.joints[i], &rig.weights[i]);
            let moved: Vec3 = (0..j.len()).map(|k| mats[j[k] as usize].transform_point3(v) * w[k]).sum();
            *p = moved.to_array();
        }
        for ((a, b), (n, at)) in by_bones(&posed) {
            if rest.contains_key(&(a, b)) {
                continue;
            }
            warnings.push(format!(
                "pose {name:?}: {:?} goes through {:?} ({n} crossing triangle pairs, near [{:.3}, {:.3}, {:.3}] in the object's space)",
                rig.bones[a].name, rig.bones[b].name, at.x, at.y, at.z
            ));
        }
    }
    warnings
}

/// Of the vertices `among`, those where the skin weights jump between mesh
/// neighbors: over half of the weight moves to other bones across one edge,
/// much faster than the bones' `blend` would hand it over (an edge as long
/// as the blend may change it all; a short one, only a little).
/// Also: the pairs of bones the weights jump between (each vertex's main
/// bone, on either side of such an edge), the most edges first.
fn weight_jumps(m: &crate::mesh::Mesh, joints: &[[u16; 4]], weights: &[[f32; 4]], blends: &[f32], among: &[u32]) -> (Vec<u32>, Vec<([usize; 2], usize)>) {
    let n = m.positions.len().min(joints.len()).min(weights.len());
    let mut look = vec![false; n];
    for &i in among {
        if let Some(l) = look.get_mut(i as usize) {
            *l = true;
        }
    }
    if !look.iter().any(|&l| l) {
        return (Vec::new(), Vec::new());
    }
    let mut pairs: std::collections::HashMap<[usize; 2], usize> = std::collections::HashMap::new();
    let main = |v: usize| {
        let k = (0..4).max_by(|&a, &b| weights[v][a].total_cmp(&weights[v][b])).unwrap_or(0);
        joints[v][k] as usize
    };
    // Half the summed weight differences: 0 the same, 1 wholly other bones.
    let change = |a: usize, b: usize| {
        let of = |v: usize, j: u16| (0..4).filter(|&k| joints[v][k] == j).map(|k| weights[v][k]).sum::<f32>();
        let mut s = 0.0;
        for k in 0..4 {
            if weights[a][k] > 0.0 {
                s += (weights[a][k] - of(b, joints[a][k])).abs();
            }
            if weights[b][k] > 0.0 && of(a, joints[b][k]) == 0.0 {
                s += weights[b][k];
            }
        }
        s * 0.5
    };
    let mut hit = vec![false; n];
    for t in m.indices.chunks_exact(3) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (a, b) = (a as usize, b as usize);
            if a >= n || b >= n || !((look[a] && !hit[a]) || (look[b] && !hit[b])) {
                continue;
            }
            let c = change(a, b);
            let len = Vec3::from(m.positions[a]).distance(Vec3::from(m.positions[b]));
            let blend = blends.get(main(a)).copied().unwrap_or(0.0).max(blends.get(main(b)).copied().unwrap_or(0.0));
            if c > 0.5 && c * blend > 4.0 * len {
                hit[a] |= look[a];
                hit[b] |= look[b];
                let (x, y) = (main(a), main(b));
                if x != y {
                    *pairs.entry([x.min(y), x.max(y)]).or_default() += 1;
                }
            }
        }
    }
    let mut pairs: Vec<([usize; 2], usize)> = pairs.into_iter().collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    ((0..n).filter(|&i| hit[i]).map(|i| i as u32).collect(), pairs)
}

/// The bone pairs weights jump between, for a warning: "between tail1 and
/// hips (12 edges), …".
fn jump_bones(pairs: &[([usize; 2], usize)], name: impl Fn(usize) -> String) -> String {
    if pairs.is_empty() {
        return String::new();
    }
    let list: Vec<String> = pairs.iter().take(4).map(|([a, b], k)| format!("{} and {} ({k} edge{})", name(*a), name(*b), if *k == 1 { "" } else { "s" })).collect();
    let more = if pairs.len() > 4 { format!(", and {} more pairs", pairs.len() - 4) } else { String::new() };
    format!("; the bones pulling there: {}{more}", list.join(", "))
}

struct WeightStats {
    /// Per bone: vertices it is the main influence of.
    dominant: Vec<usize>,
    /// Per bone: vertices it moves at all.
    touches: Vec<usize>,
    /// Most bones moving one vertex.
    max_influences: usize,
    /// Vertices moved by more than one bone.
    shared: usize,
}

/// `bones` is the bone count, or `usize::MAX` to skip per-bone counts.
fn weight_stats(joints: &[[u16; 4]], weights: &[[f32; 4]], bones: usize) -> WeightStats {
    let per_bone = bones != usize::MAX;
    let nb = if per_bone { bones } else { 0 };
    let mut st = WeightStats { dominant: vec![0; nb], touches: vec![0; nb], max_influences: 0, shared: 0 };
    for (j, w) in joints.iter().zip(weights) {
        let used = w.iter().filter(|&&x| x > 0.0).count();
        st.max_influences = st.max_influences.max(used);
        st.shared += (used > 1) as usize;
        if per_bone {
            let k = (0..w.len()).max_by(|&a, &b| w[a].total_cmp(&w[b])).unwrap_or(0);
            st.dominant[j[k] as usize] += 1;
            for k in 0..4 {
                if w[k] > 0.0 {
                    st.touches[j[k] as usize] += 1;
                }
            }
        }
    }
    st
}

/// How much of each material's surface each of its layers covers (wear and
/// dirt included), from spots spread evenly over the object's surface. Dirt
/// and crevices see the other objects nearby, as in the baked pictures.
fn layer_coverage(obj: &BuiltObject, mats: &Materials, world: &Mat4, placed: &[crate::bake::Placed]) -> Vec<Value> {
    let layered = |i: usize| mats.list.get(i).is_some_and(|m| m.wear.is_some() || m.dirt.is_some() || !m.layers.is_empty());
    if !obj.surface_materials.iter().any(|&i| layered(i as usize)) {
        return Vec::new();
    }
    // Kept from before, like the baked pictures: the same surface (which
    // stands for its shape and materials), place, and neighbors where dirt
    // looks (by their shapes only, as for the pictures). Which neighbors
    // matter is a quick box test; their shapes are made only when the
    // coverage has to be worked out again.
    let reach = mats.others_reach(&obj.surface_materials);
    let ws = Mat3::from_mat4(*world).determinant().abs().cbrt().max(1e-9);
    let list = if reach > 0.0 { crate::bake::near_list(placed, &obj.path, &obj.mesh, *world, obj.field.cell_size() * ws, reach) } else { Vec::new() };
    let kept_at = coverage_key(obj, mats, world, placed, &list);
    if let Some(v) = kept_at.as_deref().and_then(crate::kept::load_bytes).and_then(|b| serde_json::from_slice::<Vec<Value>>(&b).ok()) {
        return v;
    }
    let v = layer_coverage_now(obj, mats, world, placed, &list, layered);
    if let Some(at) = &kept_at {
        if let Ok(b) = serde_json::to_vec(&v) {
            crate::kept::save_bytes(at, &b);
        }
    }
    v
}

/// Where an object's layer coverage is kept (none when its surface is not
/// kept): keyed like its baked pictures, with the neighbors dirt sees (`near`)
/// by their shapes and places.
fn coverage_key(obj: &BuiltObject, mats: &Materials, world: &Mat4, placed: &[crate::bake::Placed], near: &[usize]) -> Option<std::path::PathBuf> {
    let own = obj.kept.as_ref()?;
    let names: Vec<&str> = mats.list.iter().map(|m| m.name.as_str()).collect();
    let mut parts: Vec<Vec<u8>> = vec![
        b"layer coverage 2".to_vec(),
        own.to_string_lossy().as_bytes().to_vec(),
        world.to_cols_array().iter().flat_map(|x| x.to_le_bytes()).collect(),
        obj.voxel_size.to_le_bytes().to_vec(),
        serde_json::to_vec(&names).ok()?,
    ];
    for &i in near {
        let p = &placed[i];
        parts.push(p.digest().to_le_bytes().to_vec());
        parts.push(p.world.to_cols_array().iter().flat_map(|x| x.to_le_bytes()).collect());
    }
    let refs: Vec<&[u8]> = parts.iter().map(|p| p.as_slice()).collect();
    crate::kept::key(&refs)
}

fn layer_coverage_now(obj: &BuiltObject, mats: &Materials, world: &Mat4, placed: &[crate::bake::Placed], list: &[usize], layered: impl Fn(usize) -> bool + Sync) -> Vec<Value> {
    let m = &obj.mesh;
    let tris: Vec<[Vec3; 3]> = m.indices.chunks_exact(3).map(|t| [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]))).collect();
    let mut cum = Vec::with_capacity(tris.len());
    let mut total = 0.0f32;
    for t in &tris {
        total += (t[1] - t[0]).cross(t[2] - t[0]).length() * 0.5;
        cum.push(total);
    }
    if total <= 0.0 {
        return Vec::new();
    }
    let ws = Mat3::from_mat4(*world).determinant().abs().cbrt().max(1e-9);
    let turn = Mat3::from_mat4(*world) / ws;
    let to_world_n = Mat3::from_mat4(*world).inverse().transpose();
    let h = obj.voxel_size;
    let reach = mats.others_reach(&obj.surface_materials);
    let near = (reach > 0.0)
        .then(|| placed.iter().find(|p| p.path == obj.path))
        .flatten()
        .and_then(|me| crate::bake::neighbors(placed, list, me.bounds, reach));
    // The scene's lights that cannot reach it are not its layers here.
    let unseen = {
        let local = crate::bounds::Aabb::from_points(m.positions.iter().map(|&p| Vec3::from(p)));
        let b = crate::bounds::Aabb::from_points(local.corners().map(|c| world.transform_point3(c))).expand(3.0 * h * ws);
        mats.lights_unseen_in(&b)
    };
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 40) as f32 / (1u64 << 24) as f32
    };
    const SPOTS: usize = 2000;
    // The spots first (one after the other: the same ones every time), then
    // each spot's layer strengths at once, added up in spot order.
    let spots: Vec<(usize, f32, f32)> = (0..SPOTS)
        .map(|k| {
            let target = (k as f32 + rnd()) / SPOTS as f32 * total;
            let ti = cum.partition_point(|&c| c < target).min(tris.len() - 1);
            (ti, rnd(), rnd())
        })
        .collect();
    let chunks: Vec<&[(usize, f32, f32)]> = spots.chunks(SPOTS / 16).collect();
    let found: Vec<Vec<(usize, &str, f32)>> = crate::par::par_map(&chunks, |chunk| {
        let mut probe = obj.field.probe();
        let mut near = near.as_ref().map(crate::bake::Near::probe);
        let mut out = Vec::new();
        for &(ti, a, b) in chunk.iter() {
            let t = tris[ti];
            let (a, b) = if a + b > 1.0 { (1.0 - a, 1.0 - b) } else { (a, b) };
            let p = t[0] + (t[1] - t[0]) * a + (t[2] - t[0]) * b;
            let e = h * 0.02;
            let g = Vec3::new(
                probe.sample(p + Vec3::X * e).d - probe.sample(p - Vec3::X * e).d,
                probe.sample(p + Vec3::Y * e).d - probe.sample(p - Vec3::Y * e).d,
                probe.sample(p + Vec3::Z * e).d - probe.sample(p - Vec3::Z * e).d,
            )
            .normalize_or_zero();
            if g == Vec3::ZERO {
                continue;
            }
            let mi = probe.sample(p - g * (0.1 * h)).m as usize;
            let Some(info) = mats.list.get(mi).filter(|_| layered(mi)) else { continue };
            let wp = world.transform_point3(p);
            let mut d = |o: Vec3, others: bool| {
                let d = probe.sample(p + turn.transpose() * o / ws).d * ws;
                match &mut near {
                    Some(ev) if others => ev.min_with(wp + o, d),
                    _ => d,
                }
            };
            let mut spot = crate::layers::Spot { p: wp, n: (to_world_n * g).normalize_or(g), foot: h * ws, dist: &mut d };
            if let Some(w) = &info.wear {
                let v = crate::pattern::edge_value(w, wp, &mut |o| (spot.dist)(o, false));
                out.push((mi, "wear", v));
            }
            if let Some(dt) = &info.dirt {
                let v = crate::pattern::crevice_value(dt, wp, spot.dist);
                out.push((mi, "dirt", v));
            }
            for l in &info.layers {
                if l.light.is_some() && unseen.contains(&l.name) {
                    continue;
                }
                let v = l.strength(&mut spot);
                out.push((mi, l.name.as_str(), v));
            }
        }
        out
    });
    // (material, layer) -> (sum of strengths, samples)
    let mut sums: Vec<((usize, String), (f32, u32))> = Vec::new();
    for (mi, name, v) in found.into_iter().flatten() {
        match sums.iter_mut().find(|((m, n), _)| *m == mi && n == name) {
            Some((_, s)) => {
                s.0 += v;
                s.1 += 1;
            }
            None => sums.push(((mi, name.to_string()), (v, 1))),
        }
    }
    sums.iter()
        .map(|((mi, name), (sum, n))| json!({ "material": mats.list[*mi].name, "layer": name, "covers": r(sum / *n as f32), "spots": n }))
        .collect()
}

/// A warning with its numbers and object name taken out: two warnings of the
/// same kind on two objects ("3 rounded edges of about 0.01" and "2 rounded
/// edges of about 0.012") give the same text. Names in quotes stay (a pattern
/// on "tin" is another matter than one on "gold").
pub fn warning_kind(path: &str, w: &str) -> String {
    let w = w.strip_prefix(&format!("{path}: ")).unwrap_or(w);
    let mut out = String::with_capacity(w.len());
    let mut chars = w.chars().peekable();
    let mut prev_alnum = false;
    while let Some(c) = chars.next() {
        // A number (not one inside a name like "gem_2" or "tree3").
        if (c.is_ascii_digit() || (c == '-' && chars.peek().is_some_and(|d| d.is_ascii_digit()))) && !prev_alnum {
            while chars.peek().is_some_and(|d| d.is_ascii_digit() || *d == '.') {
                chars.next();
            }
            out.push('#');
            // A unit after it is part of the number ("4.1 cm", "6 mm").
            let rest: String = chars.clone().take(4).collect();
            for unit in [" mm", " cm", " m"] {
                if rest.starts_with(unit) && !rest[unit.len()..].starts_with(|x: char| x.is_alphanumeric()) {
                    for _ in 0..unit.len() {
                        chars.next();
                    }
                    break;
                }
            }
            prev_alnum = false;
            continue;
        }
        prev_alnum = c.is_alphanumeric() || c == '_';
        out.push(c);
    }
    // "1 rounded edge" and "3 rounded edges" are one kind.
    out.replace("s of", " of").replace("(s)", "")
}

/// The numbers in a warning, found as `warning_kind` finds them: each one's
/// place (bytes), value and unit (" mm", " cm", " m" or none).
fn warning_numbers(w: &str) -> Vec<(usize, usize, f64, &'static str)> {
    let b = w.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut prev_alnum = false;
    while i < b.len() {
        let c = b[i];
        let starts = c.is_ascii_digit() || (c == b'-' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit()));
        if starts && !prev_alnum {
            let mut j = i + 1;
            while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.') {
                j += 1;
            }
            // (A sentence's full stop is not part of it.)
            let mut end = j;
            while end > i + 1 && b[end - 1] == b'.' {
                end -= 1;
            }
            let rest = &w[j..];
            let unit = [" mm", " cm", " m"].into_iter().find(|u| rest.starts_with(u) && !rest[u.len()..].starts_with(|x: char| x.is_alphanumeric())).unwrap_or("");
            if let Ok(v) = w[i..end].parse::<f64>() {
                out.push((i, end, v, unit));
            }
            prev_alnum = false;
            i = j;
            continue;
        }
        prev_alnum = (c as char).is_alphanumeric() || c == b'_' || c >= 0x80;
        i += 1;
    }
    out
}

/// One text for warnings of one kind: `first` with each number that differs
/// among `texts` given as its range ("about 0.003 to 0.01"), so no object's
/// number is hidden behind another's (a window sill's 0.01 stood for books
/// rounded 0.003). None when their numbers do not line up.
fn merged_numbers(first: &str, texts: &[&str]) -> Option<String> {
    let nf = warning_numbers(first);
    let all: Vec<_> = texts.iter().map(|t| warning_numbers(t)).collect();
    if all.iter().any(|n| n.len() != nf.len() || n.iter().zip(&nf).any(|(a, b)| a.3 != b.3)) {
        return None;
    }
    let mut out = String::with_capacity(first.len() + 16);
    let mut at = 0;
    for (k, &(s, e, _, _)) in nf.iter().enumerate() {
        let lo = all.iter().map(|n| n[k].2).fold(f64::INFINITY, f64::min);
        let hi = all.iter().map(|n| n[k].2).fold(f64::NEG_INFINITY, f64::max);
        out.push_str(&first[at..s]);
        if lo == hi {
            out.push_str(&first[s..e]);
        } else {
            let show = |v: f64| sig(v as f32).to_string();
            out.push_str(&format!("{} to {}", show(lo), show(hi)));
        }
        at = e;
    }
    out.push_str(&first[at..]);
    Some(out)
}

/// The same kind of warning on several objects (a thin bevel on most parts of a
/// machine, a pattern too fine on every pipe) is said once, naming them all: a
/// `repeated` list on the report, each with the objects and which of their
/// warnings it stands for (`items`: [object index, warning index]). Each
/// object keeps its own warnings too (with their own numbers).
pub fn group_repeated(r: &mut Value) {
    let Some(list) = r["objects"].as_array() else { return };
    // Each warning as it is said for several objects (see `shared_form`).
    let form = |oi: usize, wi: usize| -> Option<String> {
        let path = list[oi]["path"].as_str().unwrap_or_default();
        let w = list[oi]["warnings"][wi].as_str()?;
        Some(shared_form(w.strip_prefix(&format!("{path}: ")).unwrap_or(w)))
    };
    // kind -> (first text, objects, items)
    let mut kinds: Vec<(String, String, Vec<String>, Vec<[usize; 2]>)> = Vec::new();
    for (oi, o) in list.iter().enumerate() {
        let path = o["path"].as_str().unwrap_or_default();
        for (wi, w) in o["warnings"].as_array().into_iter().flatten().enumerate() {
            if !w.is_string() {
                continue;
            }
            let Some(w) = form(oi, wi) else { continue };
            // One that still says where (a list of places it could not be
            // said without) is about that object.
            if w.contains("[") {
                continue;
            }
            let k = warning_kind(path, &w);
            match kinds.iter_mut().find(|x| x.0 == k) {
                Some(x) => {
                    if !x.2.iter().any(|p| p == path) {
                        x.2.push(path.to_string());
                    }
                    x.3.push([oi, wi]);
                }
                None => kinds.push((k, w, vec![path.to_string()], vec![[oi, wi]])),
            }
        }
    }
    let mut out = Vec::new();
    for (_, first, objects, items) in kinds {
        if objects.len() < 2 {
            continue;
        }
        let owned: Vec<String> = items.iter().filter_map(|[o, w]| form(*o, *w)).collect();
        let texts: Vec<&str> = owned.iter().map(String::as_str).collect();
        let same = texts.iter().all(|t| *t == first);
        // What each object pays for it, when the warning says (a thin
        // bevel's extra triangles): the dearest first, each with its cost, so
        // the ones worth fixing are not lost in the list.
        let cost: Vec<Option<u64>> = objects
            .iter()
            .map(|p| texts.iter().zip(items.iter()).filter(|(_, [o, _])| list[*o]["path"].as_str() == Some(p.as_str())).filter_map(|(t, _)| extra_triangles(t)).max())
            .collect();
        let mut order: Vec<usize> = (0..objects.len()).collect();
        order.sort_by_key(|&k| std::cmp::Reverse(cost[k].unwrap_or(0)));
        let shown: Vec<String> = order
            .iter()
            .take(12)
            .map(|&k| match cost[k] {
                Some(n) if n >= 1000 => format!("{} ~{}k", objects[k], (n + 500) / 1000),
                Some(n) => format!("{} ~{n}", objects[k]),
                None => objects[k].clone(),
            })
            .collect();
        let more = if objects.len() > 12 { format!(" and {} more", objects.len() - 12) } else { String::new() };
        let costs = if cost.iter().any(Option::is_some) { ", dearest first, with the extra triangles each costs" } else { "" };
        let (first, numbers) = match (same, merged_numbers(&first, &texts)) {
            (true, _) => (first, String::new()),
            (false, Some(m)) => (m, " (numbers from the lowest to the highest of them)".to_string()),
            (false, None) => (first, format!(" (numbers for {}; the others' differ)", objects[0])),
        };
        let says = format!("on {} objects ({}{more}{costs}): {first}{numbers}", objects.len(), shown.join(", "));
        out.push(json!({ "says": says, "objects": objects, "items": items }));
    }
    if !out.is_empty() {
        r["repeated"] = json!(out);
    }
}

/// A warning as it is said once for several objects: what differs from one
/// object to the next (where: its list of places; which materials and layers)
/// left out, pointing at each object's own warning. 40 scattered ferns with
/// thin walls each, every fence post in 3 pieces, 20 copies with their own
/// pictures: one line each, not one per object burying the rest. Others stay
/// as they are.
pub fn shared_form(w: &str) -> String {
    let own = "each object's own warning (inspect --object <name>)";
    if w.contains(" copies of this shape share one mesh") {
        if let Some((head, rest)) = w.split_once(" because ") {
            let tail = rest.rfind(". ").map(|i| rest[i + 2..].trim()).unwrap_or("");
            return format!("{head} because their materials have layers, wear or dirt worked out where each copy stands ({own} names which). {tail}");
        }
    }
    let (Some(open), Some(close)) = (w.find('['), w.rfind(']')) else { return w.to_string() };
    let Some(cut) = w[..open].rfind(':') else { return w.to_string() };
    let head = w[..cut].trim_end();
    let head = head.strip_suffix(", the thinnest first").unwrap_or(head);
    let tail = &w[close + 1..];
    let tail = tail.find(". ").map(|i| tail[i + 2..].trim()).unwrap_or("");
    if tail.is_empty() {
        format!("{head} (where: {own})")
    } else {
        format!("{head} (where: {own}). {tail}")
    }
}

/// The extra triangles a warning says an object pays ("about 4300 extra
/// triangles").
fn extra_triangles(w: &str) -> Option<u64> {
    let at = w.find(" extra triangles")?;
    let n = w[..at].rsplit(' ').next()?;
    n.parse().ok()
}

/// How the warning about separate pieces starts.
const PIECES_WARNING: &str = "object is made of ";

/// The objects (indices into `all`) warned about for separate pieces whose
/// every piece touches another object of the scene.
fn pieces_held(all: &[(&BuiltObject, Mat4)], done: &[(Value, Aabb, Vec<Vec<Vec3>>)]) -> Vec<usize> {
    let inv: Vec<Mat4> = all.iter().map(|(_, w)| w.inverse()).collect();
    let todo: Vec<usize> = (0..all.len()).filter(|&i| !done[i].2.is_empty()).collect();
    let held = crate::par::par_map(&todo, |&i| {
        let (o, w) = all[i];
        let tol = o.voxel_size * world_scale(&w) * 2.0;
        let touches = |p: Vec3| {
            (0..all.len()).any(|j| {
                if j == i || all[j].0.mesh.is_empty() || !{ let b = done[j].1.expand(tol); p.cmpge(b.min).all() && p.cmple(b.max).all() } {
                    return false;
                }
                let (oj, wj) = all[j];
                let reach = tol.max(oj.voxel_size * world_scale(&wj) * 2.0);
                oj.shape.dist(inv[j].transform_point3(p)) * world_scale(&wj) <= reach
            })
        };
        done[i].2.iter().all(|piece| piece.iter().any(|&p| touches(p))).then_some(i)
    });
    held.into_iter().flatten().collect()
}

/// A material's varnish, sheen, see-through, shine and subsurface settings,
/// only those that are on, as they go into the file (colors "#rrggbb").
fn optics_json(o: &crate::material::Optics) -> Value {
    let hex = |c: Vec3| {
        let b = [c.x, c.y, c.z].map(|v| (crate::color::linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8);
        format!("#{:02x}{:02x}{:02x}", b[0], b[1], b[2])
    };
    let d = crate::material::Optics::default();
    let mut v = serde_json::Map::new();
    if o.clearcoat > 0.0 {
        v.insert("clearcoat".into(), json!(sig(o.clearcoat)));
        v.insert("clearcoatRoughness".into(), json!(sig(o.clearcoat_roughness)));
    }
    if o.has_sheen() {
        v.insert("sheenColor".into(), json!(hex(o.sheen_color)));
        v.insert("sheenRoughness".into(), json!(sig(o.sheen_roughness)));
    }
    if o.transmission > 0.0 {
        v.insert("transmission".into(), json!(sig(o.transmission)));
    }
    if o.ior != d.ior {
        v.insert("ior".into(), json!(sig(o.ior)));
    }
    if o.has_volume() {
        v.insert("thickness".into(), json!(sig(o.thickness)));
        v.insert("attenuationColor".into(), json!(hex(o.attenuation_color)));
        if o.attenuation_distance.is_finite() {
            v.insert("attenuationDistance".into(), json!(sig(o.attenuation_distance)));
        }
    }
    if o.has_specular() {
        v.insert("specular".into(), json!(sig(o.specular)));
        v.insert("specularColor".into(), json!(hex(o.specular_color)));
    }
    if o.subsurface > 0.0 {
        v.insert("subsurface".into(), json!(sig(o.subsurface)));
        v.insert("subsurfaceColor".into(), json!(hex(o.subsurface_color)));
        v.insert("subsurfaceRadius".into(), json!(sig(o.subsurface_radius)));
    }
    Value::Object(v)
}

/// What `inspect` says about an object's strands: how many, how long, how
/// wide, where; and warnings.
fn strands_report(st: &crate::strands::Strands, mats: &Materials, world: Mat4) -> (Value, Vec<String>) {
    let lengths = st.lengths();
    let n = lengths.len();
    let mean = if n == 0 { 0.0 } else { lengths.iter().sum::<f32>() / n as f32 };
    let (lo, hi) = lengths.iter().fold((f32::INFINITY, 0.0f32), |a, &l| (a.0.min(l), a.1.max(l)));
    let wb = Aabb::from_points(st.points.iter().map(|&p| world.transform_point3(p)));
    let clumps = {
        let mut c: Vec<u32> = st.clump.iter().copied().filter(|&c| c != u32::MAX).collect();
        c.sort_unstable();
        c.dedup();
        c.len()
    };
    let mut v = json!({
        "strands": n,
        "asked": st.asked,
        "pointsPerStrand": st.per,
        "points": st.points.len(),
        "length": { "min": sig(if n == 0 { 0.0 } else { lo }), "mean": sig(mean), "max": sig(hi) },
        "rootWidth": sig(st.widths.first().copied().unwrap_or(0.0)),
        "tipWidth": sig(st.widths.get(st.per.saturating_sub(1)).copied().unwrap_or(0.0)),
        "material": mats.list.get(st.material as usize).map_or(String::new(), |m| m.name.clone()),
        "worldBounds": bounds_json(&wb),
    });
    if clumps > 0 {
        v["clumps"] = json!(clumps);
    }
    if st.inside > 0 {
        v["pointsInside"] = json!(st.inside);
    }
    (v, st.warnings.clone())
}

pub fn report(objects: &[BuiltObject], mats: &Materials) -> Value {
    let mut placed = Vec::new();
    crate::bake::place_all(objects, Mat4::IDENTITY, &mut placed);
    // Which copies share baked pictures in the file, planned as the file
    // writer plans it.
    let plans: Plans = {
        let bounds = placed.iter().filter(|p| !p.bounds.is_empty()).fold(Aabb::EMPTY, |a, p| a.union(&p.bounds));
        let ao_scale = if bounds.is_empty() { 0.0 } else { bounds.size().length() * 0.5 };
        let pictures = crate::picture::Pictures::collect(placed.iter().map(|p| (p.world, &*p.shape)));
        crate::gltf::bake_plans(objects, mats, &placed, ao_scale, pictures.as_ref(), None)
    };
    let mut all = Vec::new();
    for o in objects {
        flatten(o, Mat4::IDENTITY, &mut all);
    }
    // Each object's report on its own (they are independent), at once.
    // Every word of every object name: what the scene is about (a "bed" next to
    // a "lens" is a camera's).
    let scene_words = crate::sanity::name_words(all.iter().map(|(o, _)| o.name.as_str()));
    let thin = ThinCache::default();
    let done = crate::par::par_map(&all, |&(o, world)| object_report(o, mats, &placed, &plans, world, &scene_words, &thin));
    let scene_bounds = done.iter().fold(Aabb::EMPTY, |b, d| b.union(&d.1));
    let held = pieces_held(&all, &done);
    let mut list: Vec<Value> = done.into_iter().map(|d| d.0).collect();
    // Pieces that each sit on another object (rivets on a boiler, handrails
    // on a cab) are fitted on purpose: said once for all, softly, not as a
    // warning on each.
    let mut on_others = Vec::new();
    for i in held {
        if let Some(w) = list[i]["warnings"].as_array_mut() {
            w.retain(|w| !w.as_str().is_some_and(|w| w.starts_with(PIECES_WARNING)));
        }
        on_others.push(list[i]["path"].clone());
    }
    let mut at = 0;
    for o in objects {
        pairs_below(o, &mut list, &mut at);
    }
    sibling_pairs(objects, None, &mut list);
    copy_notes(&all, mats, &plans, &mut list);
    let tris: usize = list.iter().map(|o| o["triangles"].as_u64().unwrap_or(0) as usize).sum();
    let mut v = json!({
        "objectCount": list.len(),
        "triangles": tris,
        "sceneBounds": bounds_json(&scene_bounds),
        "objects": list,
    });
    let finishes: serde_json::Map<String, Value> = mats.list.iter().filter(|m| !m.optics.is_plain()).map(|m| (m.name.clone(), optics_json(&m.optics))).collect();
    if !finishes.is_empty() {
        v["materialOptics"] = Value::Object(finishes);
    }
    if !on_others.is_empty() {
        v["piecesOnOthers"] = json!(on_others);
    }
    if crate::quality::wanted() {
        v["quality"] = crate::quality::scene(objects, Mat4::IDENTITY, mats).json();
    }
    v
}
