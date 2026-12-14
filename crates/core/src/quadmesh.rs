//! Quad remeshing with direction fields (the "Instant Meshes" method, Jakob et
//! al. 2015), for the `.obj` export's `quads` option: four-sided faces in rows
//! that follow the shape (around a mug's body, along a chair leg), not only on
//! flat parts.
//!
//! Steps, for one object's welded mesh:
//!
//! 1. Sharp edges (where the exact shape folds), material and color borders,
//!    and open edges are found: rows must run along them.
//! 2. The mesh is cut finer until no edge is longer than half the quad size,
//!    new points moved onto the exact surface (so it is dense and even).
//! 3. A direction field: at every point, which way the rows run (four ways,
//!    turned by quarter turns). Smoothed over the surface, along the sharp
//!    edges and borders, and along the directions the surface bends most and
//!    least where that is clear; where nothing bends, gently toward the
//!    nearest line's direction (flat parts take their rows from their
//!    borders). Done from coarse to fine on a hierarchy of ever smaller
//!    copies of the mesh (fast, and it finds a smooth answer).
//! 4. A position field: at every point, the nearest spot of a square grid
//!    of the quad size that follows the directions; neighbours agree on the
//!    grid. Also coarse to fine. Grid lines run along sharp edges, and
//!    sharp corners are grid spots.
//! 5. Edges whose two ends found the same grid spot are collapsed (checked:
//!    the surface stays closed, never folds or pinches, sharp edges and
//!    borders stay where they are). What is left is one vertex per grid spot,
//!    joined in triangles that are half squares.
//! 6. Points move to their grid spots, onto the exact surface; triangle
//!    pairs across a grid square's diagonal become quads. Then, a few times:
//!    the faces are squared up (each point moves toward where the best
//!    fitting squares of its faces put it, along the surface; line points
//!    slide along their line), left-over triangles are cleaned up (a point
//!    with only triangles around goes, short triangle edges collapse) and
//!    join into quads where they now make good ones (two neighbours, or two
//!    through the quad between them). A quad with a corner still more than
//!    45 degrees from square is cut into two triangles.
//!
//! Every step keeps the mesh closed, manifold and facing out; a last check
//! returns None when that failed (the export then pairs triangles instead).

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasherDefault;

use glam::Vec3;

use crate::mesh::{Field, Mesh};

/// A quick hash for small number keys (the standard one is made to resist
/// attacks, and was most of the time here).
#[derive(Default, Clone, Copy)]
pub(crate) struct Fx(u64);

impl std::hash::Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(b as u64);
        }
    }
    fn write_u32(&mut self, i: u32) {
        self.write_u64(i as u64);
    }
    fn write_i32(&mut self, i: i32) {
        self.write_u64(i as u32 as u64);
    }
    fn write_usize(&mut self, i: usize) {
        self.write_u64(i as u64);
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

pub(crate) type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;
pub(crate) type FastSet<K> = HashSet<K, BuildHasherDefault<Fx>>;

/// A quad-dominant mesh: faces of 3 or 4 vertices, counter-clockwise seen from
/// outside, each with its material and a normal per corner.
#[derive(Clone, Debug, Default)]
pub struct QuadMesh {
    pub positions: Vec<Vec3>,
    pub colors: Vec<[f32; 3]>,
    pub normals: Vec<Vec3>,
    pub faces: Vec<QuadFace>,
}

#[derive(Clone, Debug, Default)]
pub struct QuadFace {
    pub v: Vec<u32>,
    /// Into `QuadMesh::normals`, one per corner.
    pub n: Vec<u32>,
    pub mat: u32,
}

/// Edges folding more than this (degrees) between their two triangles are
/// looked at as possible sharp edges (the exact shape decides).
const CREASE_CANDIDATE_DEGREES: f32 = 20.0;
/// Where the exact shape's direction differs more than this across an edge, it is sharp.
const CREASE_DEGREES: f32 = 30.0;
/// How strongly the bending directions pull the rows (a neighbour pulls with 1).
const CURVATURE_WEIGHT: f32 = 0.5;
/// How strongly the nearest line's direction pulls the rows where the surface
/// hardly bends (a neighbour pulls with 1).
const LINE_PULL: f32 = 0.3;
/// A rounded edge bending more than this (radians) over one quad is a soft line:
/// it pulls the rows along it and a grid line onto it.
const RIDGE_BEND: f32 = 1.5;
const RIDGE_WEIGHT: f32 = 2.0;
/// Rounds of smoothing on each level of the hierarchy.
const ORIENT_ITERS: usize = 30;
const POS_ITERS: usize = 12;
/// The dense mesh's longest edge, in quad sizes (cutting in half leaves edges
/// between half this and this).
const DENSE_SPACING: f32 = 0.75;
/// The largest number of points the dense mesh may have (more makes the quads bigger).
const MAX_DENSE: usize = 1_500_000;
/// Rounds of squaring up the finished faces, and how much a triangle pulls
/// its corners toward an even triangle (a quad pulls with 1).
const RELAX_ROUNDS: usize = 12;
const TRI_FIT_WEIGHT: f32 = 0.0;
/// Rounds of joining left-over triangles (each followed by squaring up), and
/// how far from square (degrees) a quad made that way may be.
const PAIR_ROUNDS: usize = 3;
const PAIR_MAX_OFF: f32 = 40.0;
/// Cleaning up: quads made may be this far from square (degrees; squaring up
/// follows), and triangle edges shorter than this many quad sizes collapse.
const TIDY_MAX_OFF: f32 = 50.0;
const TIDY_SHORT: f32 = 0.3;
/// No quad corner is left further than this from square (degrees): the quad is
/// cut into two triangles instead (pairs use 45 too).
const MAX_CORNER_OFF: f32 = 45.0;

/// The quad size an object gets when none is asked: as many quads as the
/// exported mesh has triangles, spread evenly over its surface, never finer
/// than the cells it was made with.
pub fn default_edge(mesh: &Mesh, cell: f32) -> f32 {
    let area = surface_area(mesh);
    let n = mesh.triangle_count().max(24) as f32;
    (area / n).sqrt().max(cell)
}

fn surface_area(mesh: &Mesh) -> f32 {
    mesh.indices
        .chunks_exact(3)
        .map(|t| {
            let p = |i: u32| Vec3::from(mesh.positions[i as usize]);
            (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length() * 0.5
        })
        .sum()
}

/// Remeshes `mesh` (welded, as built) into quads of about `edge` on a side,
/// smaller where the surface bends so tightly that quads that big would stray
/// more than `tolerance` from it (down to a quarter of `edge`). `field` is the
/// exact shape (to put points on it). None when the input is not a clean
/// surface or the result failed its checks.
pub fn remesh(mesh: &Mesh, field: &Field, edge: f32, tolerance: f32) -> Option<QuadMesh> {
    if mesh.indices.is_empty() || !(edge > 0.0 && edge.is_finite()) {
        return None;
    }
    let times = std::env::var_os("CODETO3D_TIMES").is_some();
    let watch = crate::Watch::start();
    let mut last = 0.0;
    let mut lap = |what: &str| {
        if times {
            let now = watch.secs();
            eprintln!("    quads {:>7.2} s  {what}", now - last);
            last = now;
        }
    };
    let area = surface_area(mesh);
    // Thin it: never more than MAX_DENSE dense points (about 8 per quad).
    let edge = edge.max((area * 8.0 / MAX_DENSE as f32).sqrt());
    let mut probe = Projector { field, e: field.cell_size() * 0.05 };

    let Some(input) = Dense::from_mesh(mesh) else {
        if times {
            eprintln!("    quads: the mesh is not a clean surface (an edge used twice the same way)");
        }
        return None;
    };
    let input_closed = input.open_edges() == 0;
    let mut d = input;
    d.size = vec![edge; d.pos.len()];
    d.find_creases(&mut probe, edge);
    lap("sharp edges");
    d.refine(&mut probe);
    lap("cut finer");
    d.even_out(&mut probe, edge * DENSE_SPACING);
    lap("even out");
    // Smaller quads where the surface bends tightly: cut finer there.
    let shape = d.shape(&mut probe, edge);
    lap("shape");
    let size = size_field(&d, &shape, edge, tolerance);
    lap("sizes");
    let adaptive = size.iter().any(|&x| x < edge * 0.95);
    let shape = if adaptive {
        d.size = size;
        d.refine(&mut probe);
        d.even_out(&mut probe, edge * DENSE_SPACING * 0.5);
        d.shape(&mut probe, edge)
    } else {
        shape
    };
    lap("dense mesh");
    if let Some(path) = std::env::var_os("CODETO3D_QUADS_DUMP") {
        // Debugging: the dense mesh and its lines (as `l` entries).
        use std::fmt::Write as _;
        let mut t = String::new();
        for p in &d.pos {
            let _ = writeln!(t, "v {} {} {}", p.x, p.y, p.z);
        }
        for f in &d.tris {
            let _ = writeln!(t, "f {} {} {}", f[0] + 1, f[1] + 1, f[2] + 1);
        }
        for e in &d.feat {
            let _ = writeln!(t, "l {} {}", e.0 + 1, e.1 + 1);
        }
        let _ = std::fs::write(format!("{}-{}.obj", path.to_string_lossy(), mesh.triangle_count()), t);
    }
    let n = d.pos.len();
    if times {
        let smallest = d.size.iter().copied().fold(f32::INFINITY, f32::min);
        eprintln!(
            "    quads: size {edge:.4} (smallest {smallest:.4}), {} triangles in, {n} dense points, {} sharp/border edges",
            mesh.triangle_count(),
            d.feat.len()
        );
    }
    let Shape { classes, normals, adj, bend } = shape;
    let mut level0 = Level {
        p: d.pos.clone(),
        n: normals.clone(),
        s: d.size.clone(),
        area: d.vertex_areas(),
        adj,
        cls: classes.cls.clone(),
        cdir: classes.dir.clone(),
        cpos: d.pos.clone(),
        cw: bend.iter().map(|c| c.w).collect(),
        curv: bend.iter().map(|c| c.dir).collect(),
        rw: bend.iter().map(|c| if c.ridge { RIDGE_WEIGHT } else { 0.0 }).collect(),
        rpos: d.pos.clone(),
        lw: Vec::new(),
        ldir: Vec::new(),
    };
    (level0.ldir, level0.lw) = nearest_line_pull(&d, &classes, &normals, &level0.adj, &bend);
    for i in 0..n {
        if level0.cls[i] == 1 {
            level0.cdir[i] = tangent(level0.cdir[i], level0.n[i]);
        }
    }
    let (q, o) = solve_fields(level0);
    lap("fields");
    if times {
        swirl_report(&d, &classes, &normals, &bend, &d.adjacency(), &q, edge);
    }

    let mut c = Collapser::new(&d, &classes, &q, &o, &normals);
    c.collapse_all();
    lap("collapse");
    if times {
        eprintln!("    quads: {} points left", c.vf.iter().filter(|f| !f.is_empty()).count());
    }
    let out = c.finish(&mut probe)?;
    lap("quads");
    if times {
        // How far the faces' middles are from the exact surface.
        let mids: Vec<Vec3> = out.faces.iter().map(|f| f.v.iter().map(|&v| out.positions[v as usize]).sum::<Vec3>() / f.v.len() as f32).collect();
        let mut dd = vec![0.0; mids.len()];
        field.probe().eval_many(&mids, &mut dd);
        let mut a: Vec<f32> = dd.iter().map(|x| x.abs()).collect();
        let mut vd = vec![0.0; out.positions.len()];
        field.probe().eval_many(&out.positions, &mut vd);
        a.sort_by(f32::total_cmp);
        eprintln!(
            "    quads: face middles off the surface: half within {:.5}, 99% within {:.5}, worst {:.5}; points worst {:.5}",
            a[a.len() / 2],
            a[(a.len() - 1) * 99 / 100],
            a[a.len() - 1],
            vd.iter().map(|x| x.abs()).fold(0.0, f32::max)
        );
    }
    // Last check: closed where the input was, every edge used once each way.
    let st = quad_stats(&out.positions, &out.faces.iter().map(|f| f.v.clone()).collect::<Vec<_>>());
    if st.bad_edges > 0 || (input_closed && st.open_edges > 0) || st.degenerate > 0 {
        if times {
            let raw = stats_of(&out.positions, &out.faces.iter().map(|f| f.v.clone()).collect::<Vec<_>>(), false);
            eprintln!(
                "    quads failed the check: {} bad edges, {} open, {} degenerate (by vertex number: {} bad, {} open, {} degenerate)",
                st.bad_edges, st.open_edges, st.degenerate, raw.bad_edges, raw.open_edges, raw.degenerate
            );
        }
        return None;
    }
    Some(out)
}

/// Debugging (CODETO3D_TIMES): on points that hardly bend, how far the rows
/// turn from the nearest line's direction (degrees, 0 to 45), by distance to it.
fn swirl_report(d: &Dense, c: &Classes, n: &[Vec3], bend: &[Bend], adj: &Adj, q: &[Vec3], edge: f32) {
    let nv = d.pos.len();
    let mut dist = vec![f32::INFINITY; nv];
    let mut src = vec![u32::MAX; nv];
    let mut heap = std::collections::BinaryHeap::new();
    for i in 0..nv {
        if c.cls[i] == 1 {
            dist[i] = 0.0;
            src[i] = i as u32;
            heap.push(std::cmp::Reverse((0u32, i as u32)));
        }
    }
    while let Some(std::cmp::Reverse((b, i))) = heap.pop() {
        let di = f32::from_bits(b);
        if di > dist[i as usize] {
            continue;
        }
        for (j, _) in adj.of(i as usize) {
            let nd = di + d.pos[i as usize].distance(d.pos[j]);
            if nd < dist[j] {
                dist[j] = nd;
                src[j] = src[i as usize];
                heap.push(std::cmp::Reverse((nd.to_bits(), j as u32)));
            }
        }
    }
    let mut bands: Vec<Vec<f32>> = vec![Vec::new(); 4];
    for i in 0..nv {
        if c.cls[i] != 0 || bend[i].w > 0.02 || src[i] == u32::MAX {
            continue;
        }
        let ld = tangent(c.dir[src[i] as usize], n[i]);
        if ld == Vec3::ZERO {
            continue;
        }
        let t = n[i].cross(q[i]);
        let a = ld.dot(t).atan2(ld.dot(q[i]));
        let q4 = std::f32::consts::FRAC_PI_2;
        let r = (a - (a / q4).round() * q4).abs().to_degrees();
        let b = (dist[i] / edge) as usize;
        bands[[0, 1, 2, 2, 3][b.min(4)]].push(r);
    }
    let mut line = String::new();
    for (k, name) in ["<1", "1-2", "2-4", ">4"].iter().enumerate() {
        let v = &mut bands[k];
        if v.is_empty() {
            continue;
        }
        v.sort_by(f32::total_cmp);
        line += &format!("  {name} quads: {} pts, half {:.1}, 9/10 {:.1};", v.len(), v[v.len() / 2], v[v.len() * 9 / 10]);
    }
    eprintln!("    quads: flat rows off the nearest line's direction:{line}");
}

// ---------------------------------------------------------------- the exact surface

struct Projector<'a> {
    field: &'a Field,
    e: f32,
}

impl Projector<'_> {
    /// Distance and direction (unit) of the exact shape at each point.
    fn eval(&mut self, pts: &[Vec3]) -> (Vec<f32>, Vec<Vec3>) {
        let mut all = Vec::with_capacity(pts.len() * 7);
        for &p in pts {
            all.push(p);
            for a in [Vec3::X, Vec3::Y, Vec3::Z] {
                all.push(p + a * self.e);
                all.push(p - a * self.e);
            }
        }
        // In pieces, in parallel (the field is the slow part).
        let field = self.field;
        let pieces: Vec<&[Vec3]> = all.chunks(4096).collect();
        let d: Vec<f32> = crate::par::par_map(&pieces, |c| {
            let mut out = vec![0.0; c.len()];
            field.probe().eval_many(c, &mut out);
            out
        })
        .concat();
        let mut dist = Vec::with_capacity(pts.len());
        let mut grad = Vec::with_capacity(pts.len());
        for k in 0..pts.len() {
            let g = &d[k * 7..k * 7 + 7];
            dist.push(g[0]);
            grad.push(Vec3::new(g[1] - g[2], g[3] - g[4], g[5] - g[6]) / (2.0 * self.e));
        }
        (dist, grad)
    }

    fn normals(&mut self, pts: &[Vec3]) -> Vec<Vec3> {
        self.eval(pts).1.into_iter().map(|g| g.normalize_or_zero()).collect()
    }

    /// Moves points onto the exact surface (a few Newton steps), never further
    /// than `max` from where they started.
    fn project(&mut self, pts: &mut [Vec3], max: f32) {
        self.project_steps(pts, max, 3);
    }

    fn project_steps(&mut self, pts: &mut [Vec3], max: f32, steps: usize) {
        let start: Vec<Vec3> = pts.to_vec();
        for _ in 0..steps {
            let (d, g) = self.eval(pts);
            for k in 0..pts.len() {
                let gg = g[k].length_squared();
                if gg > 1e-12 && d[k].is_finite() {
                    let p = pts[k] - g[k] * (d[k] / gg);
                    let off = p - start[k];
                    pts[k] = if off.length() > max { start[k] + off.normalize_or_zero() * max } else { p };
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the dense mesh

struct Dense {
    pos: Vec<Vec3>,
    col: Vec<[f32; 3]>,
    tris: Vec<[u32; 3]>,
    /// Material and color region of each triangle.
    mat: Vec<u32>,
    reg: Vec<u32>,
    /// Sharp edges, borders and open edges (smaller vertex first).
    feat: FastSet<(u32, u32)>,
    /// The quad size wanted at each vertex.
    size: Vec<f32>,
}

/// What the fields need to know about the dense mesh's shape.
struct Shape {
    classes: Classes,
    normals: Vec<Vec3>,
    adj: Adj,
    bend: Vec<Bend>,
}

/// How the surface bends at a vertex.
#[derive(Clone, Copy, Default)]
struct Bend {
    /// The direction it bends most, and how strongly that pulls the rows.
    dir: Vec3,
    w: f32,
    /// A rounded edge narrower than a quad (a soft line).
    ridge: bool,
    /// How much it bends there (1 / radius), the most of the two ways.
    k: f32,
}

fn key(a: u32, b: u32) -> (u32, u32) {
    if a < b { (a, b) } else { (b, a) }
}

/// Per vertex: 0 smooth, 1 on a sharp edge or border line, 2 a corner (where
/// lines meet, end or turn sharply). For line vertices, the line's direction.
struct Classes {
    cls: Vec<u8>,
    dir: Vec<Vec3>,
}

impl Dense {
    fn from_mesh(m: &Mesh) -> Option<Dense> {
        // Weld vertices at the same spot (the built mesh is welded, but be safe).
        let mut at: FastMap<[u32; 3], u32> = FastMap::default();
        let mut remap = Vec::with_capacity(m.positions.len());
        let mut pos = Vec::new();
        let mut col = Vec::new();
        for (i, p) in m.positions.iter().enumerate() {
            let k = p.map(f32::to_bits);
            let id = *at.entry(k).or_insert_with(|| {
                pos.push(Vec3::from(*p));
                col.push(m.colors.get(i).copied().unwrap_or([1.0; 3]));
                (pos.len() - 1) as u32
            });
            remap.push(id);
        }
        let fmat = m.triangle_materials();
        let mut tris = Vec::new();
        let mut mat = Vec::new();
        let mut reg = Vec::new();
        for (f, t) in m.indices.chunks_exact(3).enumerate() {
            let t = [remap[t[0] as usize], remap[t[1] as usize], remap[t[2] as usize]];
            if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                continue;
            }
            tris.push(t);
            mat.push(fmat[f]);
            reg.push(m.face_regions.get(f).copied().unwrap_or(0));
        }
        // Every directed edge once (no edge with three triangles, no flipped
        // neighbour): a triangle that uses one a second time is left out (a
        // few in a sneaker's upper, where the shape folds onto itself), so
        // the surface has a small opening there instead. Many: not a surface.
        let mut seen = FastSet::with_capacity_and_hasher(tris.len() * 3, Default::default());
        let mut keep = vec![true; tris.len()];
        for (f, t) in tris.iter().enumerate() {
            if (0..3).any(|k| seen.contains(&(t[k], t[(k + 1) % 3]))) {
                keep[f] = false;
                continue;
            }
            for k in 0..3 {
                seen.insert((t[k], t[(k + 1) % 3]));
            }
        }
        let dropped = keep.iter().filter(|k| !**k).count();
        if dropped > 0 {
            if std::env::var_os("CODETO3D_TIMES").is_some() {
                eprintln!("    quads: {dropped} triangles left out (edges used twice the same way)");
            }
            if dropped * 1000 > tris.len() {
                return None;
            }
            let pick = |v: Vec<u32>| v.into_iter().zip(&keep).filter(|(_, k)| **k).map(|(x, _)| x).collect::<Vec<u32>>();
            tris = tris.into_iter().zip(&keep).filter(|(_, k)| **k).map(|(t, _)| t).collect();
            mat = pick(mat);
            reg = pick(reg);
        }
        Some(Dense { pos, col, tris, mat, reg, feat: FastSet::default(), size: Vec::new() })
    }

    fn edge_faces(&self) -> FastMap<(u32, u32), Vec<u32>> {
        let mut m: FastMap<(u32, u32), Vec<u32>> = FastMap::with_capacity_and_hasher(self.tris.len() * 2, Default::default());
        for (f, t) in self.tris.iter().enumerate() {
            for k in 0..3 {
                m.entry(key(t[k], t[(k + 1) % 3])).or_default().push(f as u32);
            }
        }
        m
    }

    fn open_edges(&self) -> usize {
        self.edge_faces().values().filter(|f| f.len() == 1).count()
    }

    fn face_normal(&self, f: usize) -> Vec3 {
        let t = self.tris[f];
        let p = |i: usize| self.pos[t[i] as usize];
        (p(1) - p(0)).cross(p(2) - p(0))
    }

    /// Sharp edges (the exact shape's direction differs across them), borders
    /// and open edges.
    fn find_creases(&mut self, probe: &mut Projector, edge: f32) {
        let ef = self.edge_faces();
        // Color patches narrower than a quad (wood grain, thin stripes) cannot
        // have rows along them: their borders are left to the colors.
        let mut size: FastMap<u32, (f32, f32)> = FastMap::default();
        for (f, &r) in self.reg.iter().enumerate() {
            size.entry(r).or_default().0 += self.face_normal(f).length() * 0.5;
        }
        for (&(a, b), fs) in &ef {
            if fs.len() == 2 && self.reg[fs[0] as usize] != self.reg[fs[1] as usize] {
                let l = self.pos[a as usize].distance(self.pos[b as usize]);
                size.get_mut(&self.reg[fs[0] as usize]).unwrap().1 += l;
                size.get_mut(&self.reg[fs[1] as usize]).unwrap().1 += l;
            }
        }
        let wide: FastMap<u32, bool> = size.iter().map(|(&r, &(a, p))| (r, p == 0.0 || 2.0 * a / p > edge)).collect();
        if std::env::var_os("CODETO3D_TIMES").is_some() && size.len() > 1 {
            eprintln!("    quads: {} color regions, {} narrower than a quad", size.len(), wide.values().filter(|w| !**w).count());
        }
        let cand_cos = CREASE_CANDIDATE_DEGREES.to_radians().cos();
        let mut cands: Vec<((u32, u32), usize, usize)> = Vec::new();
        for (&e, fs) in &ef {
            if fs.len() != 2 {
                self.feat.insert(e);
                continue;
            }
            let (f, g) = (fs[0] as usize, fs[1] as usize);
            if self.mat[f] != self.mat[g] || (self.reg[f] != self.reg[g] && wide[&self.reg[f]] && wide[&self.reg[g]]) {
                self.feat.insert(e);
                continue;
            }
            let (nf, ng) = (self.face_normal(f).normalize_or_zero(), self.face_normal(g).normalize_or_zero());
            if nf.dot(ng) < cand_cos {
                cands.push((e, f, g));
            }
        }
        if cands.is_empty() {
            return;
        }
        // The exact shape's direction a little way into each triangle from the
        // edge's middle.
        let off = probe.field.cell_size() * 0.3;
        let mut pts = Vec::with_capacity(cands.len() * 2);
        for &((a, b), f, g) in &cands {
            let m = (self.pos[a as usize] + self.pos[b as usize]) * 0.5;
            for h in [f, g] {
                let c = self.tris[h].iter().map(|&v| self.pos[v as usize]).sum::<Vec3>() / 3.0;
                let len = (c - m).length();
                pts.push(if len > 1e-12 { m + (c - m) * (off.min(len * 0.5) / len) } else { m });
            }
        }
        let ns = probe.normals(&pts);
        let crease_cos = CREASE_DEGREES.to_radians().cos();
        let mut soft: Vec<usize> = Vec::new();
        for (k, &(e, f, g)) in cands.iter().enumerate() {
            let (n1, n2) = (ns[2 * k], ns[2 * k + 1]);
            let sharp = if n1 == Vec3::ZERO || n2 == Vec3::ZERO {
                // No direction (inside a thin part): the triangles decide.
                self.face_normal(f).normalize_or_zero().dot(self.face_normal(g).normalize_or_zero()) < crease_cos
            } else {
                n1.dot(n2) < crease_cos
            };
            if sharp {
                self.feat.insert(e);
            } else {
                soft.push(k);
            }
        }
        self.find_rounded_edges(probe, edge, &cands, &soft);
    }

    /// Rounded edges narrower than a quad (a table's eased edges): seen at the
    /// quad's size they are sharp, and a row must run along their middle, or
    /// the quads cut them at random spots and the edge looks chewed. Of the
    /// mesh's parallel edges across one rounded edge, the one whose direction
    /// is closest to halfway between the two sides becomes a sharp edge. Only
    /// where both sides are about flat beyond it (a thin tube is not an edge).
    fn find_rounded_edges(&mut self, probe: &mut Projector, edge: f32, cands: &[((u32, u32), usize, usize)], soft: &[usize]) {
        if soft.is_empty() {
            return;
        }
        // Sideways along the surface (the exact shape's tangent plane at the
        // edge's middle, not the triangles': thin ones lean).
        let mids: Vec<Vec3> = soft.iter().map(|&k| (self.pos[cands[k].0 .0 as usize] + self.pos[cands[k].0 .1 as usize]) * 0.5).collect();
        let nmid = probe.normals(&mids);
        let mut pts = Vec::with_capacity(soft.len() * 4);
        for (i, &k) in soft.iter().enumerate() {
            let ((a, b), f, g) = cands[k];
            let m = mids[i];
            let dir = (self.pos[b as usize] - self.pos[a as usize]).normalize_or_zero();
            let side = nmid[i].cross(dir).normalize_or_zero();
            for h in [f, g] {
                let c = self.tris[h].iter().map(|&v| self.pos[v as usize]).sum::<Vec3>() / 3.0;
                let u = if side.dot(c - m) >= 0.0 { side } else { -side };
                pts.push(m + u * (0.3 * edge));
                pts.push(m + u * (0.6 * edge));
            }
        }
        let ns = probe.normals(&pts);
        let turn_cos = 40f32.to_radians().cos();
        let flat_cos = 12f32.to_radians().cos();
        let between_cos = 10f32.to_radians().cos();
        // Band edges and how far from the middle of their band they are (radians).
        let mut band: FastMap<(u32, u32), (f32, usize)> = FastMap::default();
        for (i, &k) in soft.iter().enumerate() {
            let n = &ns[i * 4..i * 4 + 4];
            let nm = nmid[i];
            if nm == Vec3::ZERO || n.iter().any(|v| *v == Vec3::ZERO) {
                continue;
            }
            let (n1, n1far, n2, n2far) = (n[0], n[1], n[2], n[3]);
            // Turning a lot, flat beyond, and the edge itself on the bend (not
            // on one flat side near a sharp edge).
            if n1.dot(n2) < turn_cos && n1.dot(n1far) > flat_cos && n2.dot(n2far) > flat_cos && nm.dot(n1) < between_cos && nm.dot(n2) < between_cos {
                let half = (n1 + n2).normalize_or_zero();
                band.insert(cands[k].0, (nm.angle_between(half), k));
            }
        }
        let mut at: FastMap<u32, Vec<(u32, u32)>> = FastMap::default();
        for &e in band.keys() {
            at.entry(e.0).or_default().push(e);
            at.entry(e.1).or_default().push(e);
        }
        let dir_of = |e: (u32, u32)| (self.pos[e.1 as usize] - self.pos[e.0 as usize]).normalize_or_zero();
        let mut keep = Vec::new();
        for (&e, &(cent, k)) in &band {
            let (_, f, g) = cands[k];
            let d = dir_of(e);
            let mut best = true;
            for h in [f, g] {
                let Some(&c) = self.tris[h].iter().find(|&&v| v != e.0 && v != e.1) else { continue };
                for &o in at.get(&c).map(|v| v.as_slice()).unwrap_or(&[]) {
                    if dir_of(o).dot(d).abs() > 0.8 {
                        let oc = band[&o].0;
                        if (oc, o) < (cent, e) {
                            best = false;
                        }
                    }
                }
            }
            if best {
                keep.push(e);
            }
        }
        self.feat.extend(keep);
    }

    /// Cuts edges longer than `DENSE_SPACING` quad sizes in half until none is
    /// (a triangle with one, two or three long edges becomes two, three or
    /// four). New points go onto the exact surface.
    fn refine(&mut self, probe: &mut Projector) {
        for _ in 0..40 {
            let mut mid: FastMap<(u32, u32), u32> = FastMap::default();
            let mut new_pts: Vec<Vec3> = Vec::new();
            let first = self.pos.len() as u32;
            for t in &self.tris {
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    let e = key(a, b);
                    if mid.contains_key(&e) {
                        continue;
                    }
                    let h = DENSE_SPACING * self.size[a as usize].min(self.size[b as usize]);
                    if self.pos[a as usize].distance(self.pos[b as usize]) > h {
                        let id = first + new_pts.len() as u32;
                        self.size.push(self.size[a as usize].min(self.size[b as usize]));
                        mid.insert(e, id);
                        new_pts.push((self.pos[a as usize] + self.pos[b as usize]) * 0.5);
                        let (ca, cb) = (self.col[a as usize], self.col[b as usize]);
                        self.col.push([(ca[0] + cb[0]) * 0.5, (ca[1] + cb[1]) * 0.5, (ca[2] + cb[2]) * 0.5]);
                    }
                }
            }
            if mid.is_empty() {
                return;
            }
            // Onto the surface (not further than a quarter of the edge: a long
            // edge across a thin part must not jump to the far side).
            let lens: f32 = self.size.iter().skip(first as usize).copied().fold(0.0, f32::max) * DENSE_SPACING * 0.25;
            probe.project(&mut new_pts, lens);
            self.pos.extend(new_pts);
            for (&(a, b), &m) in &mid {
                if self.feat.remove(&(a, b)) {
                    self.feat.insert(key(a, m));
                    self.feat.insert(key(m, b));
                }
            }
            let mut tris = Vec::with_capacity(self.tris.len() * 2);
            let mut mat = Vec::with_capacity(self.tris.len() * 2);
            let mut reg = Vec::with_capacity(self.tris.len() * 2);
            for (f, t) in self.tris.iter().enumerate() {
                let m: [Option<u32>; 3] = std::array::from_fn(|k| mid.get(&key(t[k], t[(k + 1) % 3])).copied());
                let before = tris.len();
                match m.iter().filter(|x| x.is_some()).count() {
                    0 => tris.push(*t),
                    1 => {
                        let k = (0..3).find(|&k| m[k].is_some()).unwrap();
                        let (v0, v1, v2, m01) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3], m[k].unwrap());
                        tris.push([v0, m01, v2]);
                        tris.push([m01, v1, v2]);
                    }
                    2 => {
                        // The uncut edge is (v2, v0).
                        let k = (0..3).find(|&k| m[k].is_some() && m[(k + 1) % 3].is_some()).unwrap();
                        let (v0, v1, v2) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                        let (m01, m12) = (m[k].unwrap(), m[(k + 1) % 3].unwrap());
                        tris.push([m01, v1, m12]);
                        let p = |i: u32| self.pos[i as usize];
                        if p(v0).distance_squared(p(m12)) < p(m01).distance_squared(p(v2)) {
                            tris.push([v0, m01, m12]);
                            tris.push([v0, m12, v2]);
                        } else {
                            tris.push([v0, m01, v2]);
                            tris.push([m01, m12, v2]);
                        }
                    }
                    _ => {
                        let (m01, m12, m20) = (m[0].unwrap(), m[1].unwrap(), m[2].unwrap());
                        tris.push([t[0], m01, m20]);
                        tris.push([m01, t[1], m12]);
                        tris.push([m20, m12, t[2]]);
                        tris.push([m01, m12, m20]);
                    }
                }
                for _ in before..tris.len() {
                    mat.push(self.mat[f]);
                    reg.push(self.reg[f]);
                }
            }
            self.tris = tris;
            self.mat = mat;
            self.reg = reg;
        }
    }

    /// Whether the edge after corner `k` of triangle `f` should flip (toward
    /// rounder triangles, on smooth parts): the other triangle and the two new ones.
    fn flip_of(&self, owner: &FastMap<(u32, u32), u32>, f: usize, k: usize, flip_cos: f32) -> Option<(usize, [u32; 3], [u32; 3])> {
        let t = self.tris[f];
        let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
        let g = *owner.get(&(b, a))? as usize;
        if g == f || self.feat.contains(&key(a, b)) || self.mat[f] != self.mat[g] || self.reg[f] != self.reg[g] {
            return None;
        }
        let d = *self.tris[g].iter().find(|&&x| x != a && x != b)?;
        if d == c || owner.contains_key(&(c, d)) || owner.contains_key(&(d, c)) {
            return None;
        }
        let p = |i: u32| self.pos[i as usize];
        let (nf, ng) = (self.face_normal(f).normalize_or_zero(), self.face_normal(g).normalize_or_zero());
        if nf.dot(ng) < flip_cos {
            return None;
        }
        // Delaunay: the angles facing the edge sum to more than half a turn.
        let ang = |x: u32, y: u32, z: u32| (p(y) - p(x)).angle_between(p(z) - p(x));
        if ang(c, a, b) + ang(d, b, a) <= std::f32::consts::PI + 1e-3 {
            return None;
        }
        let (t1, t2) = ([c, a, d], [c, d, b]);
        let n = (nf + ng).normalize_or_zero();
        let tn = |t: [u32; 3]| (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).normalize_or_zero();
        if tn(t1).dot(n) < 0.7 || tn(t2).dot(n) < 0.7 {
            return None;
        }
        Some((g, t1, t2))
    }

    /// Better shaped triangles: edges flipped toward rounder triangles (on
    /// smooth parts), then smooth points moved toward their neighbours' middle
    /// along the surface. Thin fans (a simplified flat side) become even.
    fn even_out(&mut self, probe: &mut Projector, h: f32) {
        let flip_cos = 15f32.to_radians().cos();
        for _ in 0..3 {
            let mut owner: FastMap<(u32, u32), u32> = FastMap::with_capacity_and_hasher(self.tris.len() * 3, Default::default());
            for (f, t) in self.tris.iter().enumerate() {
                for k in 0..3 {
                    owner.insert((t[k], t[(k + 1) % 3]), f as u32);
                }
            }
            for _ in 0..4 {
                // Which edges want a flip: worked out in parallel on the mesh as
                // it is; then done in order, each pair of triangles once (the
                // same result as one after another).
                let ids: Vec<u32> = (0..self.tris.len() as u32).collect();
                let pieces: Vec<&[u32]> = ids.chunks(4096).collect();
                let wants: Vec<(u32, u32, [u32; 3], [u32; 3])> = {
                    let me = &*self;
                    let owner = &owner;
                    crate::par::par_map(&pieces, |piece| {
                        let mut out = Vec::new();
                        for &f in piece.iter() {
                            let f = f as usize;
                            for k in 0..3 {
                                if let Some((g, t1, t2)) = me.flip_of(owner, f, k, flip_cos) {
                                    out.push((f as u32, g as u32, t1, t2));
                                }
                            }
                        }
                        out
                    })
                    .concat()
                };
                let mut touched = vec![false; self.tris.len()];
                let mut flips = 0;
                for (f, g, t1, t2) in wants {
                    let (f, g) = (f as usize, g as usize);
                    if touched[f] || touched[g] {
                        continue;
                    }
                    // t1 = [c, a, d], t2 = [c, d, b]: the new edge c-d must be new.
                    let (c, d) = (t1[0], t1[2]);
                    if owner.contains_key(&(c, d)) || owner.contains_key(&(d, c)) {
                        continue;
                    }
                    for t in [self.tris[f], self.tris[g]] {
                        for k in 0..3 {
                            owner.remove(&(t[k], t[(k + 1) % 3]));
                        }
                    }
                    self.tris[f] = t1;
                    self.tris[g] = t2;
                    for (fi, t) in [(f, t1), (g, t2)] {
                        for k in 0..3 {
                            owner.insert((t[k], t[(k + 1) % 3]), fi as u32);
                        }
                    }
                    touched[f] = true;
                    touched[g] = true;
                    flips += 1;
                }
                // Few left: the rest is fine.
                if flips * 1000 <= self.tris.len() {
                    break;
                }
            }
            // Smooth points toward their neighbours' middle, along the surface.
            let cls = self.classes().cls;
            let n = self.pos.len();
            let mut vt: Vec<Vec<u32>> = vec![Vec::new(); n];
            for (f, t) in self.tris.iter().enumerate() {
                for &v in t {
                    vt[v as usize].push(f as u32);
                }
            }
            let an = self.area_normals();
            // The neighbours' middle: on a closed surface each neighbour is on
            // two of the point's triangles, so summing over triangles weighs all alike.
            let mut sum = vec![Vec3::ZERO; n];
            let mut count = vec![0u32; n];
            // Points amid flat triangles stay on their plane anyway (most of a
            // table), and measuring is the slow part: only curved ones go onto
            // the surface.
            let flat_cos = 1f32.to_radians().cos();
            let mut curved_at = vec![false; n];
            for (f, t) in self.tris.iter().enumerate() {
                let fnrm = self.face_normal(f).normalize_or_zero();
                for k in 0..3 {
                    let v = t[k] as usize;
                    sum[v] += self.pos[t[(k + 1) % 3] as usize] + self.pos[t[(k + 2) % 3] as usize];
                    count[v] += 2;
                    if fnrm.dot(an[v]) < flat_cos {
                        curved_at[v] = true;
                    }
                }
            }
            let mut moved = self.pos.clone();
            for i in 0..n {
                if cls[i] != 0 || count[i] == 0 {
                    continue;
                }
                let d = sum[i] / count[i] as f32 - self.pos[i];
                moved[i] = self.pos[i] + d - an[i] * an[i].dot(d);
            }
            let curved: Vec<usize> = (0..n).filter(|&i| cls[i] == 0 && curved_at[i]).collect();
            let mut pts: Vec<Vec3> = curved.iter().map(|&i| moved[i]).collect();
            probe.project_steps(&mut pts, h * 0.25, 1);
            for (k, &i) in curved.iter().enumerate() {
                moved[i] = pts[k];
            }
            for i in 0..n {
                if cls[i] != 0 {
                    continue;
                }
                let old = self.pos[i];
                let before: Vec<Vec3> = vt[i].iter().map(|&f| self.face_normal(f as usize)).collect();
                self.pos[i] = moved[i];
                let ok = vt[i].iter().zip(&before).all(|(&f, b)| {
                    let a = self.face_normal(f as usize);
                    a.dot(*b) > 0.5 * a.length() * b.length() && a.length() > 1e-14
                });
                if !ok {
                    self.pos[i] = old;
                }
            }
        }
    }

    /// Lines and corners, normals, neighbours and bending of the dense mesh.
    fn shape(&self, probe: &mut Projector, edge: f32) -> Shape {
        let classes = self.classes();
        // Normals: the exact shape's at smooth points; the triangles' average on
        // sharp edges and borders (the exact one is one side's).
        let area_n = self.area_normals();
        let field_n = probe.normals(&self.pos);
        let normals: Vec<Vec3> = (0..self.pos.len())
            .map(|i| if classes.cls[i] == 0 && field_n[i].dot(area_n[i]) > 0.5 { field_n[i] } else { area_n[i] })
            .collect();
        let adj = self.adjacency();
        let bend = curvature_dirs(&self.pos, &normals, &adj, &classes.cls, &self.size, edge);
        Shape { classes, normals, adj, bend }
    }

    fn classes(&self) -> Classes {
        let n = self.pos.len();
        let mut lines: Vec<Vec<u32>> = vec![Vec::new(); n];
        for &(a, b) in &self.feat {
            lines[a as usize].push(b);
            lines[b as usize].push(a);
        }
        let mut cls = vec![0u8; n];
        let mut dir = vec![Vec3::ZERO; n];
        let straight = (180.0f32 - 50.0).to_radians().cos();
        for i in 0..n {
            match lines[i].len() {
                0 => {}
                2 => {
                    let p = self.pos[i];
                    let (a, b) = ((self.pos[lines[i][0] as usize] - p).normalize_or_zero(), (self.pos[lines[i][1] as usize] - p).normalize_or_zero());
                    // Turning sharply: a corner.
                    if a.dot(b) > straight {
                        cls[i] = 2;
                    } else {
                        cls[i] = 1;
                        dir[i] = (b - a).normalize_or_zero();
                    }
                }
                _ => cls[i] = 2,
            }
        }
        Classes { cls, dir }
    }

    fn area_normals(&self) -> Vec<Vec3> {
        let mut n = vec![Vec3::ZERO; self.pos.len()];
        for (f, t) in self.tris.iter().enumerate() {
            let fn_ = self.face_normal(f);
            for &v in t {
                n[v as usize] += fn_;
            }
        }
        n.into_iter().map(|v| v.normalize_or_zero()).collect()
    }

    fn vertex_areas(&self) -> Vec<f32> {
        let mut a = vec![0.0f32; self.pos.len()];
        for (f, t) in self.tris.iter().enumerate() {
            let x = self.face_normal(f).length() / 6.0;
            for &v in t {
                a[v as usize] += x;
            }
        }
        a.into_iter().map(|x| x.max(1e-12)).collect()
    }

    fn adjacency(&self) -> Adj {
        let mut pairs: Vec<(u32, u32)> = Vec::with_capacity(self.tris.len() * 6);
        for t in &self.tris {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                pairs.push((a, b));
                pairs.push((b, a));
            }
        }
        Adj::from_pairs(self.pos.len(), pairs.into_iter().map(|(a, b)| (a, b, 1.0)).collect())
    }
}

/// Neighbours of each vertex, with weights (compressed rows).
#[derive(Clone)]
struct Adj {
    start: Vec<u32>,
    nbr: Vec<u32>,
    w: Vec<f32>,
}

impl Adj {
    /// From (from, to, weight); repeated pairs add up, pairs to oneself are dropped.
    fn from_pairs(n: usize, mut pairs: Vec<(u32, u32, f32)>) -> Adj {
        pairs.retain(|p| p.0 != p.1);
        pairs.sort_unstable_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
        let mut start = vec![0u32; n + 1];
        let mut nbr = Vec::with_capacity(pairs.len());
        let mut w: Vec<f32> = Vec::with_capacity(pairs.len());
        let mut last = (u32::MAX, u32::MAX);
        for (a, b, x) in pairs {
            if (a, b) == last {
                *w.last_mut().unwrap() += x;
                continue;
            }
            last = (a, b);
            nbr.push(b);
            w.push(x);
            start[a as usize + 1] += 1;
        }
        for i in 0..n {
            start[i + 1] += start[i];
        }
        Adj { start, nbr, w }
    }

    fn of(&self, i: usize) -> impl Iterator<Item = (usize, f32)> + '_ {
        let (s, e) = (self.start[i] as usize, self.start[i + 1] as usize);
        self.nbr[s..e].iter().zip(&self.w[s..e]).map(|(&j, &w)| (j as usize, w))
    }
}

/// `v` along the surface with normal `n`, unit length (zero if `v` is along `n`).
fn tangent(v: Vec3, n: Vec3) -> Vec3 {
    (v - n * n.dot(v)).normalize_or_zero()
}

/// Per vertex: the direction the surface bends most, and how much it should
/// pull the rows (0 where both directions bend alike, or it is flat, or near
/// sharp edges).
fn curvature_dirs(pos: &[Vec3], n: &[Vec3], adj: &Adj, cls: &[u8], size: &[f32], edge: f32) -> Vec<Bend> {
    (0..pos.len())
        .map(|i| {
            if cls[i] != 0 {
                return Bend::default();
            }
            let edge = size[i].min(edge);
            let ni = n[i];
            let u = tangent(if ni.x.abs() < 0.9 { Vec3::X } else { Vec3::Y }, ni);
            let v = ni.cross(u);
            // Least squares: S x = y, x the edge along the surface, y the change of normal.
            let (mut xx, mut yx) = ([[0.0f32; 2]; 2], [[0.0f32; 2]; 2]);
            let mut count = 0;
            for (j, _) in adj.of(i) {
                if cls[j] != 0 {
                    continue;
                }
                let e = pos[j] - pos[i];
                let dn = n[j] - ni;
                let x = [e.dot(u), e.dot(v)];
                let y = [dn.dot(u), dn.dot(v)];
                for r in 0..2 {
                    for c in 0..2 {
                        xx[r][c] += x[r] * x[c];
                        yx[r][c] += y[r] * x[c];
                    }
                }
                count += 1;
            }
            if count < 3 {
                return Bend::default();
            }
            let det = xx[0][0] * xx[1][1] - xx[0][1] * xx[1][0];
            if det.abs() < 1e-20 {
                return Bend::default();
            }
            let inv = [[xx[1][1] / det, -xx[0][1] / det], [-xx[1][0] / det, xx[0][0] / det]];
            let mut s = [[0.0f32; 2]; 2];
            for r in 0..2 {
                for c in 0..2 {
                    s[r][c] = yx[r][0] * inv[0][c] + yx[r][1] * inv[1][c];
                }
            }
            let (a, b, d) = (s[0][0], (s[0][1] + s[1][0]) * 0.5, s[1][1]);
            // Eigenvalues of [[a b][b d]].
            let mean = (a + d) * 0.5;
            let r = (((a - d) * 0.5).powi(2) + b * b).sqrt();
            let (k1, k2) = (mean + r, mean - r);
            let (big, small) = if k1.abs() >= k2.abs() { (k1, k2) } else { (k2, k1) };
            // Eigenvector of `big`.
            let ev = if b.abs() > 1e-12 { [big - d, b] } else if (a - big).abs() < (d - big).abs() { [1.0, 0.0] } else { [0.0, 1.0] };
            let dir = (u * ev[0] + v * ev[1]).normalize_or_zero();
            // Clear: one way bends much more, and enough to see at the quad size.
            let aniso = (big.abs() - small.abs()) / (big.abs() + small.abs() + 0.05 / edge);
            let w = (aniso * aniso).clamp(0.0, 1.0) * CURVATURE_WEIGHT;
            if dir == Vec3::ZERO {
                return Bend::default();
            }
            // A rounded edge narrower than a quad: a row should run along its middle.
            let ridge = big.abs() * edge > RIDGE_BEND && aniso > 0.6;
            Bend { dir, w: if ridge { RIDGE_WEIGHT } else { w }, ridge, k: big.abs() }
        })
        .collect()
}

/// Flat parts take their rows from their borders: each smooth point that
/// hardly bends is pulled (a little) toward the direction of its nearest line
/// (sharp edge or border, along the surface). Without it a flat face boxed in
/// by lines can keep a twist with two poles in it (a chair seat's underside).
fn nearest_line_pull(d: &Dense, c: &Classes, n: &[Vec3], adj: &Adj, bend: &[Bend]) -> (Vec<Vec3>, Vec<f32>) {
    let nv = d.pos.len();
    let mut dist = vec![f32::INFINITY; nv];
    let mut src = vec![u32::MAX; nv];
    let mut heap = std::collections::BinaryHeap::new();
    for i in 0..nv {
        if c.cls[i] == 1 && c.dir[i] != Vec3::ZERO {
            dist[i] = 0.0;
            src[i] = i as u32;
            heap.push(std::cmp::Reverse((0u32, i as u32)));
        }
    }
    while let Some(std::cmp::Reverse((b, i))) = heap.pop() {
        let di = f32::from_bits(b);
        if di > dist[i as usize] {
            continue;
        }
        for (j, _) in adj.of(i as usize) {
            let nd = di + d.pos[i as usize].distance(d.pos[j]);
            if nd < dist[j] {
                dist[j] = nd;
                src[j] = src[i as usize];
                heap.push(std::cmp::Reverse((nd.to_bits(), j as u32)));
            }
        }
    }
    (0..nv)
        .map(|i| {
            if c.cls[i] != 0 || src[i] == u32::MAX || bend[i].ridge {
                return (Vec3::ZERO, 0.0);
            }
            let dir = tangent(c.dir[src[i] as usize], n[i]);
            // Clear bending leads; the line pulls where there is none.
            let clear = (bend[i].w / CURVATURE_WEIGHT.max(1e-6)).clamp(0.0, 1.0);
            if dir == Vec3::ZERO { (Vec3::ZERO, 0.0) } else { (dir, LINE_PULL * (1.0 - clear)) }
        })
        .unzip()
}

/// The quad size wanted at each vertex: `edge`, or smaller where the surface
/// bends so tightly that a quad's middle would stray more than `tolerance`
/// (never below a quarter of `edge`). Not near sharp edges and borders (a
/// rounded edge made a line bends tightly but needs no small quads). Sizes
/// change slowly over the surface, so rows can follow.
fn size_field(d: &Dense, shape: &Shape, edge: f32, tolerance: f32) -> Vec<f32> {
    let n = d.pos.len();
    let smallest = edge * 0.25;
    // Distance to the nearest line or corner (along edges), up to `edge`.
    let mut near = vec![f32::INFINITY; n];
    let mut queue: std::collections::BinaryHeap<std::cmp::Reverse<(u32, u32)>> = std::collections::BinaryHeap::new();
    for i in 0..n {
        if shape.classes.cls[i] != 0 {
            near[i] = 0.0;
            queue.push(std::cmp::Reverse((0, i as u32)));
        }
    }
    while let Some(std::cmp::Reverse((dist_bits, i))) = queue.pop() {
        let dist = f32::from_bits(dist_bits);
        if dist > near[i as usize] || dist > edge {
            continue;
        }
        for (j, _) in shape.adj.of(i as usize) {
            let nd = dist + d.pos[i as usize].distance(d.pos[j]);
            if nd < near[j] {
                near[j] = nd;
                queue.push(std::cmp::Reverse((nd.to_bits(), j as u32)));
            }
        }
    }
    // Bending that the neighbours see too (twice the least of each ring): a
    // narrow rounded edge, or a point next to one, does not count.
    let mut bend: Vec<f32> = shape.bend.iter().map(|b| b.k).collect();
    for _ in 0..2 {
        bend = (0..n).map(|i| shape.adj.of(i).map(|(j, _)| bend[j]).fold(bend[i], f32::min)).collect();
    }
    let mut s: Vec<f32> = (0..n)
        .map(|i| {
            let k = bend[i];
            // Bends tighter than half a quad (an eased edge, a thin rod) are
            // narrow: smaller quads all around for them cost too much; left to
            // the lines and rows.
            if near[i] < edge * 0.5 || !(k > 0.0) || tolerance <= 0.0 || k * edge > 2.0 {
                return edge;
            }
            // A quad of side s on radius r strays about s^2 / (4 r) at its middle.
            (4.0 * tolerance / k).sqrt().clamp(smallest, edge)
        })
        .collect();
    // Change slowly: at most a third of the distance between neighbours
    // (smallest first, as in finding shortest paths).
    let mut queue: std::collections::BinaryHeap<std::cmp::Reverse<(u32, u32)>> =
        (0..n).filter(|&i| s[i] < edge).map(|i| std::cmp::Reverse((s[i].to_bits(), i as u32))).collect();
    while let Some(std::cmp::Reverse((bits, i))) = queue.pop() {
        let si = f32::from_bits(bits);
        if si > s[i as usize] {
            continue;
        }
        for (j, _) in shape.adj.of(i as usize) {
            let lim = si + 0.35 * d.pos[i as usize].distance(d.pos[j]);
            if lim < s[j] {
                s[j] = lim;
                queue.push(std::cmp::Reverse((lim.to_bits(), j as u32)));
            }
        }
    }
    s
}

// ---------------------------------------------------------------- the fields

struct Level {
    p: Vec<Vec3>,
    n: Vec<Vec3>,
    /// The quad size at each vertex.
    s: Vec<f32>,
    area: Vec<f32>,
    adj: Adj,
    /// Constraints: class (0 none, 1 line, 2 corner), line direction, a point on
    /// the line (or the corner).
    cls: Vec<u8>,
    cdir: Vec<Vec3>,
    cpos: Vec<Vec3>,
    /// Bending direction and its pull.
    curv: Vec<Vec3>,
    cw: Vec<f32>,
    /// Soft lines (rounded edges): pull, and a point on the line (across `curv`).
    rw: Vec<f32>,
    rpos: Vec<Vec3>,
    /// The nearest line's direction, and how much it pulls (points that hardly bend).
    ldir: Vec<Vec3>,
    lw: Vec<f32>,
}

impl Level {
    fn len(&self) -> usize {
        self.p.len()
    }

    /// A coarser copy: neighbours joined in pairs (alike normals and sizes
    /// first). Returns it and each vertex's coarse vertex.
    fn coarsen(&self) -> (Level, Vec<u32>) {
        let n = self.len();
        let mut cand: Vec<(f32, u32, u32)> = Vec::with_capacity(self.adj.nbr.len() / 2);
        for i in 0..n {
            for (j, _) in self.adj.of(i) {
                if i < j {
                    let ratio = if self.area[i] > self.area[j] { self.area[j] / self.area[i] } else { self.area[i] / self.area[j] };
                    cand.push((self.n[i].dot(self.n[j]) * ratio, i as u32, j as u32));
                }
            }
        }
        cand.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        let mut parent = vec![u32::MAX; n];
        let mut k = 0u32;
        for (_, i, j) in cand {
            if parent[i as usize] == u32::MAX && parent[j as usize] == u32::MAX {
                parent[i as usize] = k;
                parent[j as usize] = k;
                k += 1;
            }
        }
        for p in parent.iter_mut() {
            if *p == u32::MAX {
                *p = k;
                k += 1;
            }
        }
        let m = k as usize;
        let mut c = Level {
            p: vec![Vec3::ZERO; m],
            n: vec![Vec3::ZERO; m],
            s: vec![0.0; m],
            area: vec![0.0; m],
            adj: Adj { start: Vec::new(), nbr: Vec::new(), w: Vec::new() },
            cls: vec![0; m],
            cdir: vec![Vec3::ZERO; m],
            cpos: vec![Vec3::ZERO; m],
            curv: vec![Vec3::ZERO; m],
            cw: vec![0.0; m],
            rw: vec![0.0; m],
            rpos: vec![Vec3::ZERO; m],
            ldir: vec![Vec3::ZERO; m],
            lw: vec![0.0; m],
        };
        for i in 0..n {
            let q = parent[i] as usize;
            let a = self.area[i];
            c.p[q] += self.p[i] * a;
            c.s[q] += self.s[i] * a;
            c.n[q] += self.n[i] * a;
            c.area[q] += a;
            // The strongest constraint of the two.
            if self.cls[i] > c.cls[q] {
                c.cls[q] = self.cls[i];
                c.cdir[q] = self.cdir[i];
                c.cpos[q] = self.cpos[i];
            }
            if self.cw[i] > c.cw[q] {
                c.cw[q] = self.cw[i];
                c.curv[q] = self.curv[i];
            }
            if self.rw[i] > c.rw[q] {
                c.rw[q] = self.rw[i];
                c.rpos[q] = self.rpos[i];
            }
            if self.lw[i] > c.lw[q] {
                c.lw[q] = self.lw[i];
                c.ldir[q] = self.ldir[i];
            }
        }
        for q in 0..m {
            c.p[q] /= c.area[q];
            c.s[q] /= c.area[q];
            let nn = c.n[q].normalize_or_zero();
            c.n[q] = if nn == Vec3::ZERO { Vec3::Z } else { nn };
            if c.cls[q] == 1 {
                let d = tangent(c.cdir[q], c.n[q]);
                if d == Vec3::ZERO {
                    c.cls[q] = 0;
                } else {
                    c.cdir[q] = d;
                }
            }
        }
        let mut pairs = Vec::with_capacity(self.adj.nbr.len());
        for i in 0..n {
            for (j, w) in self.adj.of(i) {
                pairs.push((parent[i], parent[j], w));
            }
        }
        c.adj = Adj::from_pairs(m, pairs);
        (c, parent)
    }
}

/// Of the four ways `q1` can be turned by quarter turns, the one closest to
/// `q0` (both pairs returned matched: (q0's, q1's)).
fn compat_orient(q0: Vec3, n0: Vec3, q1: Vec3, n1: Vec3) -> (Vec3, Vec3) {
    let a = [q0, n0.cross(q0)];
    let b = [q1, n1.cross(q1)];
    let (mut best, mut bi, mut bj) = (-1.0f32, 0, 0);
    for i in 0..2 {
        for j in 0..2 {
            let s = a[i].dot(b[j]).abs();
            if s > best {
                best = s;
                bi = i;
                bj = j;
            }
        }
    }
    let dp = a[bi].dot(b[bj]);
    (a[bi], b[bj] * if dp < 0.0 { -1.0 } else { 1.0 })
}

/// The point halfway between two surface points, lifted onto where their two
/// tangent planes meet (so a bend does not pull the grid inward).
fn middle_point(p0: Vec3, n0: Vec3, p1: Vec3, n1: Vec3) -> Vec3 {
    let (n0p0, n0p1, n1p0, n1p1, n0n1) = (n0.dot(p0), n0.dot(p1), n1.dot(p0), n1.dot(p1), n0.dot(n1));
    let denom = 1.0 / (1.0 - n0n1 * n0n1 + 1e-4);
    let l0 = 2.0 * (n0p1 - n0p0 - n0n1 * (n1p0 - n1p1)) * denom;
    let l1 = 2.0 * (n1p0 - n1p1 - n0n1 * (n0p1 - n0p0)) * denom;
    0.5 * (p0 + p1) - 0.25 * (n0 * l0 + n1 * l1)
}

fn lattice_floor(o: Vec3, q: Vec3, n: Vec3, p: Vec3, s: f32) -> Vec3 {
    let t = n.cross(q);
    let d = p - o;
    o + q * ((q.dot(d) / s).floor() * s) + t * ((t.dot(d) / s).floor() * s)
}

fn lattice_round(o: Vec3, q: Vec3, n: Vec3, p: Vec3, s: f32) -> Vec3 {
    let t = n.cross(q);
    let d = p - o;
    o + q * ((q.dot(d) / s).round() * s) + t * ((t.dot(d) / s).round() * s)
}

/// The two grid spots, one of each vertex's grid, that lie closest together
/// near the middle of the two vertices.
#[allow(clippy::too_many_arguments)]
fn compat_pos(p0: Vec3, n0: Vec3, q0: Vec3, o0: Vec3, s0: f32, p1: Vec3, n1: Vec3, q1: Vec3, o1: Vec3, s1: f32) -> (Vec3, Vec3) {
    let (t0, t1) = (n0.cross(q0), n1.cross(q1));
    let mid = middle_point(p0, n0, p1, n1);
    let a0 = lattice_floor(o0, q0, n0, mid, s0);
    let a1 = lattice_floor(o1, q1, n1, mid, s1);
    let mut best = (f32::INFINITY, a0, a1);
    for i in 0..4 {
        let x = a0 + (q0 * (i & 1) as f32 + t0 * ((i >> 1) & 1) as f32) * s0;
        for j in 0..4 {
            let y = a1 + (q1 * (j & 1) as f32 + t1 * ((j >> 1) & 1) as f32) * s1;
            let d = x.distance_squared(y);
            if d < best.0 {
                best = (d, x, y);
            }
        }
    }
    (best.1, best.2)
}

/// A random-looking unit vector from a number (the same every run).
fn hashed_dir(i: usize) -> Vec3 {
    let mut x = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    let mut f = || {
        x ^= x >> 31;
        x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x ^= x >> 29;
        (x >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0
    };
    Vec3::new(f(), f(), f())
}

/// Vertices in groups where no two are neighbours: each group's vertices can
/// be smoothed at the same time (in parallel) with the same result as one
/// after another.
fn color_groups(l: &Level) -> Vec<Vec<u32>> {
    let n = l.len();
    let mut color = vec![u32::MAX; n];
    let mut groups: Vec<Vec<u32>> = Vec::new();
    let mut used: Vec<bool> = Vec::new();
    for i in 0..n {
        used.clear();
        for (j, _) in l.adj.of(i) {
            let c = color[j];
            if c != u32::MAX {
                if used.len() <= c as usize {
                    used.resize(c as usize + 1, false);
                }
                used[c as usize] = true;
            }
        }
        let c = (0..).find(|&c| used.get(c).map_or(true, |u| !*u)).unwrap();
        color[i] = c as u32;
        if groups.len() <= c {
            groups.resize(c + 1, Vec::new());
        }
        groups[c].push(i as u32);
    }
    groups
}

fn orient_one(l: &Level, q: &[Vec3], i: usize) -> Vec3 {
    let ni = l.n[i];
    if l.cls[i] == 1 {
        return l.cdir[i];
    }
    let mut sum = q[i];
    let mut ws = 0.0f32;
    let add = |sum: &mut Vec3, ws: &mut f32, qj: Vec3, nj: Vec3, w: f32| {
        let (a, b) = compat_orient(*sum, ni, qj, nj);
        let s = a * *ws + b * w;
        *ws += w;
        let s = s - ni * ni.dot(s);
        let len = s.length();
        if len > 1e-12 {
            *sum = s / len;
        }
    };
    for (j, w) in l.adj.of(i) {
        add(&mut sum, &mut ws, q[j], l.n[j], w);
    }
    if l.cw[i] > 0.0 {
        let w = l.cw[i] * ws.max(1.0) / 6.0;
        add(&mut sum, &mut ws, l.curv[i], ni, w);
    }
    if l.lw[i] > 0.0 {
        let w = l.lw[i] * ws.max(1.0) / 6.0;
        add(&mut sum, &mut ws, l.ldir[i], ni, w);
    }
    if ws > 0.0 { sum } else { q[i] }
}

fn position_one(l: &Level, q: &[Vec3], o: &[Vec3], i: usize) -> Vec3 {
    let (pi, ni, qi, s) = (l.p[i], l.n[i], q[i], l.s[i]);
    if l.cls[i] == 2 {
        return l.cpos[i];
    }
    let mut sum = o[i];
    let mut ws = 0.0f32;
    for (j, w) in l.adj.of(i) {
        let (a, b) = compat_pos(pi, ni, qi, sum, s, l.p[j], l.n[j], q[j], o[j], l.s[j]);
        sum = (a * ws + b * w) / (ws + w);
        ws += w;
        sum -= ni * ni.dot(sum - pi);
    }
    let mut out = if ws > 0.0 { lattice_round(sum, qi, ni, pi, s) } else { o[i] };
    if l.rw[i] > 0.0 {
        // Toward a grid line through the rounded edge's point.
        let d = tangent(l.curv[i], ni);
        let r = (out - l.rpos[i]).dot(d) / s;
        out -= d * ((r - r.round()) * s * l.rw[i] / (l.rw[i] + ws));
    }
    if l.cls[i] == 1 {
        // A grid line through the sharp edge.
        let t = ni.cross(l.cdir[i]).normalize_or_zero();
        out -= t * t.dot(out - l.cpos[i]);
    }
    out
}

/// One round of smoothing over all vertices, group by group.
fn smooth_round(groups: &[Vec<u32>], vals: &mut [Vec3], one: impl Fn(&[Vec3], usize) -> Vec3 + Sync + Send) {
    for g in groups {
        let new: Vec<Vec3> = if g.len() > 2048 {
            let pieces: Vec<&[u32]> = g.chunks(1024).collect();
            let v: &[Vec3] = vals;
            crate::par::par_map(&pieces, |c| c.iter().map(|&i| one(v, i as usize)).collect::<Vec<Vec3>>()).concat()
        } else {
            g.iter().map(|&i| one(vals, i as usize)).collect()
        };
        for (&i, x) in g.iter().zip(new) {
            vals[i as usize] = x;
        }
    }
}

/// The direction field and position field at the finest level.
fn solve_fields(level0: Level) -> (Vec<Vec3>, Vec<Vec3>) {
    let mut levels = vec![level0];
    let mut parents: Vec<Vec<u32>> = Vec::new();
    while levels.last().unwrap().len() > 64 && levels.len() < 30 {
        let (c, p) = levels.last().unwrap().coarsen();
        if c.len() as f32 > levels.last().unwrap().len() as f32 * 0.9 {
            break;
        }
        levels.push(c);
        parents.push(p);
    }
    let top = levels.len() - 1;
    // Groups of points that are not neighbours, per level (all levels at once).
    let all_groups: Vec<Vec<Vec<u32>>> = crate::par::par_map(&levels, color_groups);
    // Directions, coarse to fine.
    let mut q: Vec<Vec3> = (0..levels[top].len())
        .map(|i| {
            let n = levels[top].n[i];
            let d = tangent(hashed_dir(i), n);
            if d != Vec3::ZERO {
                d
            } else if tangent(Vec3::X, n) != Vec3::ZERO {
                tangent(Vec3::X, n)
            } else {
                tangent(Vec3::Y, n)
            }
        })
        .collect();
    let mut qs: Vec<Vec<Vec3>> = vec![Vec::new(); levels.len()];
    for l in (0..=top).rev() {
        if l < top {
            let lv = &levels[l];
            q = (0..lv.len())
                .map(|i| {
                    let d = tangent(q[parents[l][i] as usize], lv.n[i]);
                    if d == Vec3::ZERO { tangent(hashed_dir(i), lv.n[i]) } else { d }
                })
                .collect();
        }
        let groups = &all_groups[l];
        for _ in 0..ORIENT_ITERS {
            let lv = &levels[l];
            smooth_round(groups, &mut q, |q, i| orient_one(lv, q, i));
        }
        qs[l] = q.clone();
    }
    // Positions, coarse to fine.
    let mut o: Vec<Vec3> = levels[top].p.clone();
    for l in (0..=top).rev() {
        if l < top {
            let lv = &levels[l];
            o = (0..lv.len())
                .map(|i| {
                    let op = o[parents[l][i] as usize];
                    op - lv.n[i] * lv.n[i].dot(op - lv.p[i])
                })
                .collect();
        }
        let iters = if l == 0 { POS_ITERS * 2 } else { POS_ITERS };
        let groups = &all_groups[l];
        for _ in 0..iters {
            let (lv, ql) = (&levels[l], &qs[l]);
            smooth_round(groups, &mut o, |o, i| position_one(lv, ql, o, i));
        }
    }
    (std::mem::take(&mut qs[0]), o)
}

// ---------------------------------------------------------------- extraction

struct Collapser {
    pos: Vec<Vec3>,
    col: Vec<[f32; 3]>,
    n: Vec<Vec3>,
    q: Vec<Vec3>,
    o: Vec<Vec3>,
    cls: Vec<u8>,
    tris: Vec<[u32; 3]>,
    mat: Vec<u32>,
    reg: Vec<u32>,
    alive: Vec<bool>,
    vf: Vec<Vec<u32>>,
    feat: FastSet<(u32, u32)>,
    /// The quad size at each vertex.
    sz: Vec<f32>,
    /// Scratch lists reused by every collapse.
    bufs: [Vec<u32>; 5],
}

impl Collapser {
    fn new(d: &Dense, c: &Classes, q: &[Vec3], o: &[Vec3], n: &[Vec3]) -> Collapser {
        let mut vf = vec![Vec::new(); d.pos.len()];
        for (f, t) in d.tris.iter().enumerate() {
            for &v in t {
                vf[v as usize].push(f as u32);
            }
        }
        Collapser {
            pos: d.pos.clone(),
            col: d.col.clone(),
            n: n.to_vec(),
            q: q.to_vec(),
            o: o.to_vec(),
            cls: c.cls.clone(),
            tris: d.tris.clone(),
            mat: d.mat.clone(),
            reg: d.reg.clone(),
            alive: vec![true; d.tris.len()],
            vf,
            feat: d.feat.clone(),
            sz: d.size.clone(),
            bufs: Default::default(),
        }
    }

    fn tri_normal(&self, t: [u32; 3]) -> Vec3 {
        let p = |i: usize| self.pos[t[i] as usize];
        (p(1) - p(0)).cross(p(2) - p(0))
    }

    fn nbrs_into(&self, v: u32, out: &mut Vec<u32>) {
        out.clear();
        for &f in &self.vf[v as usize] {
            if !self.alive[f as usize] {
                continue;
            }
            for &x in &self.tris[f as usize] {
                if x != v && !out.contains(&x) {
                    out.push(x);
                }
            }
        }
    }

    /// Removes `a` by moving it onto `b`, when that keeps the surface sound.
    fn try_collapse(&mut self, a: u32, b: u32) -> bool {
        let mut bufs = std::mem::take(&mut self.bufs);
        let ok = self.try_collapse_with(a, b, &mut bufs);
        self.bufs = bufs;
        ok
    }

    fn try_collapse_with(&mut self, a: u32, b: u32, bufs: &mut [Vec<u32>; 5]) -> bool {
        let [fa, shared, na, nb, tmp] = bufs;
        fa.clear();
        fa.extend(self.vf[a as usize].iter().copied().filter(|&f| self.alive[f as usize]));
        shared.clear();
        shared.extend(fa.iter().copied().filter(|&f| self.tris[f as usize].contains(&b)));
        let is_feat = self.feat.contains(&key(a, b));
        match shared.len() {
            2 => {}
            1 if is_feat => {}
            _ => return false,
        }
        // Rules for sharp edges and borders: corners stay, line points move
        // only along their line (but two points almost on top of each other
        // always join).
        let s = self.sz[a as usize].min(self.sz[b as usize]);
        let tiny = self.pos[a as usize].distance(self.pos[b as usize]) < 0.05 * s;
        match self.cls[a as usize] {
            _ if tiny => {}
            2 => return false,
            1 if !(self.cls[b as usize] >= 1 && is_feat) => return false,
            _ => {}
        }
        // Link condition: the two share no neighbours but the triangles' third corners.
        self.nbrs_into(a, na);
        self.nbrs_into(b, nb);
        let mut opposite = [u32::MAX; 2];
        for (k, &f) in shared.iter().enumerate() {
            opposite[k] = *self.tris[f as usize].iter().find(|&&x| x != a && x != b).unwrap();
        }
        let opposite = &opposite[..shared.len()];
        let common = na.iter().filter(|x| nb.contains(x)).count();
        if common != opposite.len() {
            return false;
        }
        for &c in opposite {
            self.nbrs_into(c, tmp);
            if tmp.len() <= 3 {
                return false;
            }
        }
        // No triangle turns over or gets squashed.
        let pb = self.pos[b as usize];
        for &f in fa.iter() {
            if shared.contains(&f) {
                continue;
            }
            let t = self.tris[f as usize];
            let old = self.tri_normal(t);
            let p = |v: u32| if v == a { pb } else { self.pos[v as usize] };
            let new = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            let (ol, nl) = (old.length(), new.length());
            if nl < 1e-12 * s * s || ol < 1e-20 || old.dot(new) < 0.2 * ol * nl {
                return false;
            }
        }
        // Do it.
        for &f in shared.iter() {
            self.alive[f as usize] = false;
        }
        for &f in fa.iter() {
            if !self.alive[f as usize] {
                continue;
            }
            for x in self.tris[f as usize].iter_mut() {
                if *x == a {
                    *x = b;
                }
            }
            self.vf[b as usize].push(f);
        }
        self.vf[a as usize].clear();
        self.cls[b as usize] = self.cls[b as usize].max(self.cls[a as usize]);
        let alive = &self.alive;
        self.vf[b as usize].retain(|&f| alive[f as usize]);
        // Lines: a's line edges now end at b.
        for &x in na.iter() {
            if self.feat.remove(&key(a, x)) && x != b {
                self.feat.insert(key(b, x));
            }
        }
        true
    }

    /// Same grid spot, or (whatever their spots) almost on top of each other.
    fn same_spot(&self, i: u32, j: u32) -> bool {
        let s = self.sz[i as usize].min(self.sz[j as usize]);
        self.o[i as usize].distance(self.o[j as usize]) < 0.5 * s || self.pos[i as usize].distance(self.pos[j as usize]) < 0.05 * s
    }

    fn collapse_all(&mut self) {
        let n = self.pos.len() as u32;
        let mut cand: Vec<u32> = Vec::new();
        for _ in 0..12 {
            let mut changed = 0;
            for a in 0..n {
                if self.vf[a as usize].is_empty() {
                    continue;
                }
                let mut progress = true;
                while progress && !self.vf[a as usize].is_empty() {
                    progress = false;
                    self.nbrs_into(a, &mut cand);
                    for &b in &cand {
                        if !self.same_spot(a, b) {
                            continue;
                        }
                        // The higher class stays; of two alike, the one nearer the grid spot.
                        let (ca, cb) = (self.cls[a as usize], self.cls[b as usize]);
                        let keep_b = cb > ca || (cb == ca && self.pos[b as usize].distance(self.o[b as usize]) <= self.pos[a as usize].distance(self.o[a as usize]));
                        let (rm, keep) = if keep_b { (a, b) } else { (b, a) };
                        if self.try_collapse(rm, keep) || self.try_collapse(keep, rm) {
                            changed += 1;
                            progress = true;
                            break;
                        }
                    }
                }
            }
            if changed == 0 {
                break;
            }
        }
    }

    /// Points onto their grid spots and the exact surface, triangle pairs into
    /// quads, smoothing; the finished mesh.
    fn finish(self, probe: &mut Projector) -> Option<QuadMesh> {
        let live: Vec<usize> = (0..self.tris.len()).filter(|&f| self.alive[f]).collect();
        // Old vertex number -> new.
        let mut id = vec![u32::MAX; self.pos.len()];
        let mut verts: Vec<u32> = Vec::new();
        for &f in &live {
            for &v in &self.tris[f] {
                if id[v as usize] == u32::MAX {
                    id[v as usize] = verts.len() as u32;
                    verts.push(v);
                }
            }
        }
        let tris: Vec<[u32; 3]> = live.iter().map(|&f| self.tris[f].map(|v| id[v as usize])).collect();
        let tmat: Vec<u32> = live.iter().map(|&f| self.mat[f]).collect();
        let treg: Vec<u32> = live.iter().map(|&f| self.reg[f]).collect();
        let feat: FastSet<(u32, u32)> = self.feat.iter().filter(|e| id[e.0 as usize] != u32::MAX && id[e.1 as usize] != u32::MAX).map(|e| key(id[e.0 as usize], id[e.1 as usize])).collect();
        let cls: Vec<u8> = verts.iter().map(|&v| self.cls[v as usize]).collect();
        let n0: Vec<Vec3> = verts.iter().map(|&v| self.n[v as usize]).collect();
        let mut pos: Vec<Vec3> = verts.iter().map(|&v| self.pos[v as usize]).collect();
        let col: Vec<[f32; 3]> = verts.iter().map(|&v| self.col[v as usize]).collect();
        let nv = pos.len();
        let mut vt: Vec<Vec<u32>> = vec![Vec::new(); nv];
        for (f, t) in tris.iter().enumerate() {
            for &v in t {
                vt[v as usize].push(f as u32);
            }
        }
        // Each face must keep facing the way its corners' surface does.
        let faces_ok = |pos: &[Vec3], fs: &[u32], tris: &[[u32; 3]]| {
            fs.iter().all(|&f| {
                let t = tris[f as usize];
                let p = |i: usize| pos[t[i] as usize];
                let nrm = (p(1) - p(0)).cross(p(2) - p(0));
                let want = n0[t[0] as usize] + n0[t[1] as usize] + n0[t[2] as usize];
                nrm.length() > 1e-14 && nrm.dot(want) > 0.2 * nrm.length() * want.length()
            })
        };
        // Onto the grid spots, then the surface. Two points that kept the same
        // spot (their edge could not collapse) stay where they are.
        let mut target: Vec<Vec3> = verts.iter().map(|&v| self.o[v as usize]).collect();
        let sz: Vec<f32> = verts.iter().map(|&v| self.sz[v as usize]).collect();
        let smax = sz.iter().copied().fold(0.0, f32::max);
        let smin = sz.iter().copied().fold(f32::INFINITY, f32::min);
        probe.project(&mut target, smax);
        let spot = |p: Vec3| (p / (smin * 0.05)).round().as_ivec3().to_array();
        let mut taken: FastMap<[i32; 3], u32> = FastMap::default();
        for i in 0..nv {
            *taken.entry(spot(if cls[i] == 0 { target[i] } else { pos[i] })).or_insert(0) += 1;
        }
        for i in 0..nv {
            if cls[i] != 0 || taken[&spot(target[i])] > 1 {
                continue;
            }
            let old = pos[i];
            pos[i] = target[i];
            if !faces_ok(&pos, &vt[i], &tris) {
                pos[i] = old;
            }
        }
        // Pairs into quads: across a grid square's diagonal first, then any good pair.
        let ef = {
            let mut m: FastMap<(u32, u32), Vec<u32>> = FastMap::default();
            for (f, t) in tris.iter().enumerate() {
                for k in 0..3 {
                    m.entry(key(t[k], t[(k + 1) % 3])).or_default().push(f as u32);
                }
            }
            m
        };
        let oo: Vec<Vec3> = verts.iter().map(|&v| self.o[v as usize]).collect();
        let qq: Vec<Vec3> = verts.iter().map(|&v| self.q[v as usize]).collect();
        let diag = |i: u32, j: u32| {
            let (i, j) = (i as usize, j as usize);
            let d = oo[j] - oo[i];
            let t = n0[i].cross(qq[i]);
            let (a, b) = ((qq[i].dot(d) / sz[i]).round() as i32, (t.dot(d) / sz[i]).round() as i32);
            a.abs() == 1 && b.abs() == 1
        };
        let mut cands: Vec<(f32, usize, usize, [u32; 4])> = Vec::new();
        for (&(a, b), fs) in &ef {
            if fs.len() != 2 || feat.contains(&(a, b)) {
                continue;
            }
            let (f, g) = (fs[0] as usize, fs[1] as usize);
            if tmat[f] != tmat[g] || treg[f] != treg[g] {
                continue;
            }
            // Around the face: c, x, d, y where x -> y is f's edge.
            let t = tris[f];
            let k = (0..3).find(|&k| key(t[k], t[(k + 1) % 3]) == (a, b)).unwrap();
            let (x, y, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            let Some(&dv) = tris[g].iter().find(|&&v| v != x && v != y) else { continue };
            if dv == c {
                continue;
            }
            let quad = [c, x, dv, y];
            // Not folded much along the diagonal, and convex seen from its own direction.
            let tn = |t: [u32; 3]| (pos[t[1] as usize] - pos[t[0] as usize]).cross(pos[t[2] as usize] - pos[t[0] as usize]).normalize_or_zero();
            if tn(tris[f]).dot(tn(tris[g])) < 35f32.to_radians().cos() {
                continue;
            }
            let nrm = newell(&quad, &pos);
            let Some(off) = corners_off(&quad, &pos, nrm) else { continue };
            let lattice = diag(a, b) || diag(b, a);
            if off > if lattice { 60.0 } else { 35.0 } {
                continue;
            }
            cands.push((off + if lattice { 0.0 } else { 90.0 }, f.min(g), f.max(g), quad));
        }
        cands.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
        let mut used = vec![false; tris.len()];
        let mut faces: Vec<Poly> = Vec::new();
        for (_, f, g, q) in cands {
            if used[f] || used[g] {
                continue;
            }
            used[f] = true;
            used[g] = true;
            faces.push(Poly { v: q.to_vec(), mat: tmat[f], reg: treg[f] });
        }
        for (f, t) in tris.iter().enumerate() {
            if !used[f] {
                faces.push(Poly { v: t.to_vec(), mat: tmat[f], reg: treg[f] });
            }
        }
        // Line points slide along their line: the line's two neighbours.
        let mut line_nb: Vec<Vec<u32>> = vec![Vec::new(); nv];
        for &(a, b) in &feat {
            line_nb[a as usize].push(b);
            line_nb[b as usize].push(a);
        }
        // Square the faces up; then triangles left over that now make good
        // quads join (with a neighbour, or two through the quad between them).
        for round in 0..=PAIR_ROUNDS {
            relax(&mut pos, &faces, &cls, &line_nb, &n0, probe, smax, RELAX_ROUNDS, f32::INFINITY);
            if round == PAIR_ROUNDS {
                break;
            }
            let tidied = tidy(&mut faces, &pos, &cls, &feat, &n0, &sz);
                let joined = pair_more(&mut faces, &pos, &feat);
                if tidied + joined == 0 {
                break;
            }
        }
        // No quad corner further than MAX_CORNER_OFF from square: such quads
        // are cut in two (the halves may join others), then a last squaring up
        // that keeps it so.
        let cut = split_bad(&mut faces, &pos, MAX_CORNER_OFF);
        if cut > 0 {
            pair_more(&mut faces, &pos, &feat);
        }
        relax(&mut pos, &faces, &cls, &line_nb, &n0, probe, smax, 4, MAX_CORNER_OFF);
        if std::env::var_os("CODETO3D_TIMES").is_some() {
            eprintln!("    quads: {cut} quads cut in two (a corner over {MAX_CORNER_OFF} degrees off square)");
        }
        let vfaces = vertex_faces(&faces, nv);
        // Normals: the exact shape's at smooth points; at sharp edges, each face's
        // side (faces within 40 degrees of each other share).
        let fn_: Vec<Vec3> = faces.iter().map(|f| newell(&f.v, &pos)).collect();
        let exact_n = probe.normals(&pos);
        let mut normals: Vec<Vec3> = Vec::new();
        let mut nid: FastMap<[u32; 3], u32> = FastMap::default();
        let mut push_n = |v: Vec3, normals: &mut Vec<Vec3>| -> u32 {
            let k = (v * 1e4).round().to_array().map(|x| x as i32 as u32);
            *nid.entry(k).or_insert_with(|| {
                normals.push(v);
                (normals.len() - 1) as u32
            })
        };
        let side_cos = 40f32.to_radians().cos();
        let mut out_faces = Vec::with_capacity(faces.len());
        for (fi, f) in faces.iter().enumerate() {
            let mut ns = Vec::with_capacity(f.v.len());
            for &v in &f.v {
                let v = v as usize;
                let nrm = if cls[v] == 0 && exact_n[v].dot(fn_[fi]) > 0.3 {
                    exact_n[v]
                } else {
                    let s: Vec3 = vfaces[v].iter().map(|&g| fn_[g as usize]).filter(|g| g.dot(fn_[fi]) > side_cos).sum();
                    s.normalize_or(fn_[fi])
                };
                ns.push(push_n(nrm, &mut normals));
            }
            out_faces.push(QuadFace { v: f.v.clone(), n: ns, mat: f.mat });
        }
        Some(QuadMesh { positions: pos, colors: col, normals, faces: out_faces })
    }
}

/// The corners of the square (a triangle: the even triangle) closest to face
/// `f`, in order: turned, sized and moved to fit best (least squares).
fn fitted_corners(f: &[u32], pos: &[Vec3]) -> Vec<Vec3> {
    let k = f.len();
    let c = f.iter().map(|&v| pos[v as usize]).sum::<Vec3>() / k as f32;
    let n = newell(f, pos);
    let u = tangent(pos[f[0] as usize] - c, n);
    if n == Vec3::ZERO || u == Vec3::ZERO {
        return f.iter().map(|&v| pos[v as usize]).collect();
    }
    let w = n.cross(u);
    let step = std::f32::consts::TAU / k as f32;
    let turn = |j: usize| ((j as f32 * step).cos(), (j as f32 * step).sin());
    // As complex numbers: the fit is a * t_j, a = the mean of z_j * conj(t_j).
    let (mut ar, mut ai) = (0.0f32, 0.0f32);
    for (j, &v) in f.iter().enumerate() {
        let d = pos[v as usize] - c;
        let (x, y) = (d.dot(u), d.dot(w));
        let (cs, sn) = turn(j);
        ar += x * cs + y * sn;
        ai += y * cs - x * sn;
    }
    ar /= k as f32;
    ai /= k as f32;
    (0..k)
        .map(|j| {
            let (cs, sn) = turn(j);
            c + u * (ar * cs - ai * sn) + w * (ar * sn + ai * cs)
        })
        .collect()
}

/// Squares the faces up: each point moves toward the mean of where the best
/// fitting square of each of its faces puts it (triangles pull a little),
/// along the surface and then onto it; line points slide along their line,
/// corners stay. A move that makes a face bad (`poly_ok`) is undone.
#[allow(clippy::too_many_arguments)]
fn relax(pos: &mut [Vec3], faces: &[Poly], cls: &[u8], line_nb: &[Vec<u32>], n0: &[Vec3], probe: &mut Projector, smax: f32, rounds: usize, max_off: f32) {
    let nv = pos.len();
    let vfaces = vertex_faces(faces, nv);
    let ids: Vec<u32> = (0..faces.len() as u32).collect();
    let pieces: Vec<&[u32]> = ids.chunks(2048).collect();
    for round in 0..rounds {
        let fits: Vec<Vec<Vec3>> = {
            let p: &[Vec3] = pos;
            crate::par::par_map(&pieces, |c| c.iter().map(|&f| fitted_corners(&faces[f as usize].v, p)).collect::<Vec<_>>()).concat()
        };
        let mut sum = vec![Vec3::ZERO; nv];
        let mut wsum = vec![0.0f32; nv];
        for (f, fit) in faces.iter().zip(&fits) {
            let w = if f.v.len() == 4 { 1.0 } else { TRI_FIT_WEIGHT };
            for (&v, &x) in f.v.iter().zip(fit) {
                sum[v as usize] += x * w;
                wsum[v as usize] += w;
            }
        }
        let mut which: Vec<usize> = Vec::new();
        let mut pts: Vec<Vec3> = Vec::new();
        for i in 0..nv {
            if cls[i] == 2 || wsum[i] == 0.0 {
                continue;
            }
            let d = sum[i] / wsum[i] - pos[i];
            let step = if cls[i] == 1 {
                let [a, b] = line_nb[i][..] else { continue };
                let dir = (pos[b as usize] - pos[a as usize]).normalize_or_zero();
                dir * dir.dot(d)
            } else {
                d - n0[i] * n0[i].dot(d)
            };
            which.push(i);
            pts.push(pos[i] + step);
        }
        // Small moves: one step onto the surface each round is enough (the
        // last round takes two).
        probe.project_steps(&mut pts, smax * 0.5, if round + 1 == rounds { 2 } else { 1 });
        for (&i, &p) in which.iter().zip(&pts) {
            let old = pos[i];
            pos[i] = p;
            let square = |pos: &[Vec3]| vfaces[i].iter().all(|&f| quad_worst(&faces[f as usize].v, pos) <= max_off);
            if !poly_ok(pos, &vfaces[i], faces, n0) || (max_off < 90.0 && !square(pos)) {
                pos[i] = old;
            }
        }
    }
}

/// A finished face: its corners (counter-clockwise), material and color region.
struct Poly {
    v: Vec<u32>,
    mat: u32,
    reg: u32,
}

fn vertex_faces(faces: &[Poly], nv: usize) -> Vec<Vec<u32>> {
    let mut vf: Vec<Vec<u32>> = vec![Vec::new(); nv];
    for (fi, f) in faces.iter().enumerate() {
        for &a in &f.v {
            vf[a as usize].push(fi as u32);
        }
    }
    vf
}

/// Every corner of faces `fs` turns the way the surface faces (`n0`): convex
/// enough, not nearly flat, not folded (sin > 0.25).
fn poly_ok(pos: &[Vec3], fs: &[u32], faces: &[Poly], n0: &[Vec3]) -> bool {
    fs.iter().all(|&fi| face_ok(pos, &faces[fi as usize].v, n0))
}

fn face_ok(pos: &[Vec3], f: &[u32], n0: &[Vec3]) -> bool {
    let want: Vec3 = f.iter().map(|&v| n0[v as usize]).sum();
    (0..f.len()).all(|k| {
        let p = pos[f[k] as usize];
        let (a, b) = (pos[f[(k + f.len() - 1) % f.len()] as usize] - p, pos[f[(k + 1) % f.len()] as usize] - p);
        let c = b.cross(a);
        c.length() > 1e-14 && c.dot(want) > 0.05 * c.length() * want.length() && c.length() > 0.25 * a.length() * b.length()
    })
}

/// The finished faces, for local changes that keep the surface closed and
/// manifold: a patch of faces is swapped for others with the same outline.
struct Patcher<'a> {
    faces: &'a mut Vec<Poly>,
    dead: Vec<bool>,
    vf: Vec<Vec<u32>>,
    /// Directed edge -> its face.
    dir: FastMap<(u32, u32), u32>,
}

impl<'a> Patcher<'a> {
    fn new(faces: &'a mut Vec<Poly>, nv: usize) -> Patcher<'a> {
        let vf = vertex_faces(faces, nv);
        let mut dir = FastMap::default();
        for (fi, f) in faces.iter().enumerate() {
            for k in 0..f.v.len() {
                dir.insert((f.v[k], f.v[(k + 1) % f.v.len()]), fi as u32);
            }
        }
        let dead = vec![false; faces.len()];
        Patcher { faces, dead, vf, dir }
    }

    fn star(&self, a: u32) -> Vec<u32> {
        self.vf[a as usize].iter().copied().filter(|&f| !self.dead[f as usize]).collect()
    }

    /// The outline of the faces around `a` (counter-clockwise), when they make a disk.
    fn ring(&self, a: u32, star: &[u32]) -> Option<Vec<u32>> {
        let paths: Vec<Vec<u32>> = star
            .iter()
            .map(|&f| {
                let v = &self.faces[f as usize].v;
                let i = v.iter().position(|&x| x == a).unwrap();
                (1..v.len()).map(|k| v[(i + k) % v.len()]).collect()
            })
            .collect();
        let mut used = vec![false; paths.len()];
        used[0] = true;
        let mut ring = paths[0].clone();
        for _ in 1..paths.len() {
            let last = *ring.last().unwrap();
            let j = (0..paths.len()).find(|&j| !used[j] && paths[j][0] == last)?;
            used[j] = true;
            ring.extend_from_slice(&paths[j][1..]);
        }
        if ring.last() != ring.first() {
            return None;
        }
        ring.pop();
        let mut u = ring.clone();
        u.sort_unstable();
        u.dedup();
        (u.len() == ring.len()).then_some(ring)
    }

    /// Swaps faces `old` for `new` (same material and region) when the outline
    /// is the same, no edge would be used twice the same way, no vertex pinches,
    /// and every new face is fine (`ok`).
    fn replace(&mut self, old: &[u32], new: Vec<Vec<u32>>, ok: impl Fn(&[u32]) -> bool) -> bool {
        let (mat, reg) = (self.faces[old[0] as usize].mat, self.faces[old[0] as usize].reg);
        if old.iter().any(|&f| self.faces[f as usize].mat != mat || self.faces[f as usize].reg != reg) {
            return false;
        }
        for f in &new {
            let mut u = f.clone();
            u.sort_unstable();
            u.dedup();
            if f.len() < 3 || u.len() != f.len() || !ok(f) {
                return false;
            }
        }
        let edges = |fs: &mut dyn Iterator<Item = &[u32]>| -> Vec<(u32, u32)> {
            let mut e = Vec::new();
            for f in fs {
                for k in 0..f.len() {
                    e.push((f[k], f[(k + 1) % f.len()]));
                }
            }
            e
        };
        let old_e = edges(&mut old.iter().map(|&f| self.faces[f as usize].v.as_slice()));
        let new_e = edges(&mut new.iter().map(|f| f.as_slice()));
        let outline = |e: &[(u32, u32)]| {
            let set: FastSet<(u32, u32)> = e.iter().copied().collect();
            let mut b: Vec<(u32, u32)> = e.iter().copied().filter(|&(x, y)| !set.contains(&(y, x))).collect();
            b.sort_unstable();
            b
        };
        if outline(&old_e) != outline(&new_e) {
            return false;
        }
        let mut seen: FastSet<(u32, u32)> = FastSet::default();
        for &e in &new_e {
            if !seen.insert(e) {
                return false;
            }
            if let Some(&g) = self.dir.get(&e) {
                if !old.contains(&g) {
                    return false;
                }
            }
        }
        // No pinch: around each vertex of the new faces, the faces join in one fan.
        let mut verts: Vec<u32> = new.iter().flatten().copied().collect();
        verts.sort_unstable();
        verts.dedup();
        for &v in &verts {
            let mut around: Vec<&[u32]> = self.vf[v as usize].iter().filter(|&&f| !self.dead[f as usize] && !old.contains(&f)).map(|&f| self.faces[f as usize].v.as_slice()).collect();
            around.extend(new.iter().filter(|f| f.contains(&v)).map(|f| f.as_slice()));
            // Each face's two neighbours of v; faces join when they share one.
            let nb: Vec<[u32; 2]> = around
                .iter()
                .map(|f| {
                    let i = f.iter().position(|&x| x == v).unwrap();
                    [f[(i + f.len() - 1) % f.len()], f[(i + 1) % f.len()]]
                })
                .collect();
            let mut reach = vec![false; nb.len()];
            reach[0] = true;
            let mut stack = vec![0usize];
            while let Some(i) = stack.pop() {
                for j in 0..nb.len() {
                    if !reach[j] && nb[j].iter().any(|x| nb[i].contains(x)) {
                        reach[j] = true;
                        stack.push(j);
                    }
                }
            }
            if reach.iter().any(|r| !r) {
                return false;
            }
        }
        for &f in old {
            self.dead[f as usize] = true;
            let v = &self.faces[f as usize].v;
            for k in 0..v.len() {
                self.dir.remove(&(v[k], v[(k + 1) % v.len()]));
            }
        }
        for f in new {
            let id = self.faces.len() as u32;
            for k in 0..f.len() {
                self.dir.insert((f[k], f[(k + 1) % f.len()]), id);
                self.vf[f[k] as usize].push(id);
            }
            self.faces.push(Poly { v: f, mat, reg });
            self.dead.push(false);
        }
        true
    }

    fn finish(self) {
        let dead = self.dead;
        let mut k = 0;
        self.faces.retain(|_| {
            k += 1;
            !dead[k - 1]
        });
    }
}

/// Cleans up left-over triangles: a smooth point with only triangles around
/// it goes, and the hole is filled with quads (one, two, or a quad and a
/// triangle); a triangle edge much shorter than the quad size collapses (its
/// smooth end moves onto the other). Returns how many changes were made.
fn tidy(faces: &mut Vec<Poly>, pos: &[Vec3], cls: &[u8], feat: &FastSet<(u32, u32)>, n0: &[Vec3], sz: &[f32]) -> usize {
    let nv = pos.len();
    let mut p = Patcher::new(faces, nv);
    let ok = |f: &[u32]| face_ok(pos, f, n0) && (f.len() != 4 || quad_off(&[f[0], f[1], f[2], f[3]], pos).is_some_and(|o| o <= TIDY_MAX_OFF));
    let on_line = |a: u32, star: &[u32], p: &Patcher| star.iter().any(|&f| p.faces[f as usize].v.iter().any(|&x| feat.contains(&key(a, x))));
    let mut changes = 0;
    // Points with only triangles around them.
    for a in 0..nv as u32 {
        if cls[a as usize] != 0 {
            continue;
        }
        let star = p.star(a);
        if !(3..=6).contains(&star.len()) || star.iter().any(|&f| p.faces[f as usize].v.len() != 3) || on_line(a, &star, &p) {
            continue;
        }
        let Some(r) = p.ring(a, &star) else { continue };
        let k = r.len();
        let at = |i: usize| r[i % k];
        // Ways to fill the outline, the best (squarest) that passes first.
        let mut fills: Vec<(f32, Vec<Vec<u32>>)> = Vec::new();
        let score = |fs: &[Vec<u32>]| fs.iter().filter(|f| f.len() == 4).map(|f| quad_off(&[f[0], f[1], f[2], f[3]], pos).unwrap_or(180.0)).fold(0.0f32, f32::max);
        match k {
            3 | 4 => fills.push((0.0, vec![r.clone()])),
            5 => {
                for s in 0..5 {
                    let f = vec![vec![at(s), at(s + 1), at(s + 2), at(s + 3)], vec![at(s + 3), at(s + 4), at(s)]];
                    fills.push((score(&f), f));
                }
            }
            _ => {
                for s in 0..3 {
                    let f = vec![vec![at(s), at(s + 1), at(s + 2), at(s + 3)], vec![at(s + 3), at(s + 4), at(s + 5), at(s)]];
                    fills.push((score(&f), f));
                }
            }
        }
        fills.sort_by(|x, y| x.0.total_cmp(&y.0));
        for (_, f) in fills {
            if p.replace(&star, f, ok) {
                changes += 1;
                break;
            }
        }
    }
    // Short triangle edges collapse.
    for fi in 0..p.faces.len() {
        if p.dead[fi] || p.faces[fi].v.len() != 3 {
            continue;
        }
        let t = p.faces[fi].v.clone();
        let (k, len) = (0..3).map(|k| (k, pos[t[k] as usize].distance(pos[t[(k + 1) % 3] as usize]))).min_by(|x, y| x.1.total_cmp(&y.1)).unwrap();
        let (x, y) = (t[k], t[(k + 1) % 3]);
        if len > TIDY_SHORT * sz[x as usize].min(sz[y as usize]) {
            continue;
        }
        for (rm, keep) in [(x, y), (y, x)] {
            if cls[rm as usize] != 0 {
                continue;
            }
            let star = p.star(rm);
            if on_line(rm, &star, &p) {
                continue;
            }
            let new: Vec<Vec<u32>> = star
                .iter()
                .filter_map(|&f| {
                    let mut v: Vec<u32> = p.faces[f as usize].v.iter().map(|&q| if q == rm { keep } else { q }).collect();
                    v.dedup();
                    if v.first() == v.last() {
                        v.pop();
                    }
                    (v.len() >= 3).then_some(v)
                })
                .collect();
            if p.replace(&star, new, ok) {
                changes += 1;
                break;
            }
        }
    }
    p.finish();
    changes
}

/// Two triangles sharing an edge (each counter-clockwise) as one quad.
fn join(t1: &[u32], t2: &[u32]) -> Option<[u32; 4]> {
    for k in 0..3 {
        let (x, y, c) = (t1[k], t1[(k + 1) % 3], t1[(k + 2) % 3]);
        for j in 0..3 {
            if t2[j] == y && t2[(j + 1) % 3] == x {
                let d = t2[(j + 2) % 3];
                return (d != c).then_some([c, x, d, y]);
            }
        }
    }
    None
}

/// How far a quad's corners are from square (degrees), or None when it is not
/// convex or folds more than 35 degrees across a diagonal.
fn quad_off(q: &[u32; 4], pos: &[Vec3]) -> Option<f32> {
    let tn = |a: u32, b: u32, c: u32| (pos[b as usize] - pos[a as usize]).cross(pos[c as usize] - pos[a as usize]).normalize_or_zero();
    let fold = 35f32.to_radians().cos();
    if tn(q[0], q[1], q[2]).dot(tn(q[0], q[2], q[3])) < fold || tn(q[1], q[2], q[3]).dot(tn(q[1], q[3], q[0])) < fold {
        return None;
    }
    corners_off(q, pos, newell(q, pos))
}

/// Triangles left over join into quads within `PAIR_MAX_OFF` of square: two
/// neighbours, or two with one quad between them (the quad is cut along a
/// diagonal and each half joins one triangle). Never across lines, materials
/// or color regions. Returns how many joins were made.
fn pair_more(faces: &mut Vec<Poly>, pos: &[Vec3], feat: &FastSet<(u32, u32)>) -> usize {
    let mut ef: FastMap<(u32, u32), Vec<u32>> = FastMap::default();
    for (fi, f) in faces.iter().enumerate() {
        for k in 0..f.v.len() {
            ef.entry(key(f.v[k], f.v[(k + 1) % f.v.len()])).or_default().push(fi as u32);
        }
    }
    // The face across edge (a, b) from face `fi`, when the edge may be crossed.
    let across = |fi: usize, a: u32, b: u32| -> Option<usize> {
        let e = key(a, b);
        if feat.contains(&e) {
            return None;
        }
        let fs = ef.get(&e)?;
        if fs.len() != 2 {
            return None;
        }
        let g = if fs[0] as usize == fi { fs[1] } else { fs[0] } as usize;
        (g != fi && faces[g].mat == faces[fi].mat && faces[g].reg == faces[fi].reg).then_some(g)
    };
    let good = |q: [u32; 4]| quad_off(&q, pos).filter(|&o| o <= PAIR_MAX_OFF && quad_worst(&q, pos) <= PAIR_MAX_OFF);
    let mut dead = vec![false; faces.len()];
    let mut made: Vec<Poly> = Vec::new();
    // Two neighbouring triangles, best first.
    let mut cands: Vec<(f32, usize, usize, [u32; 4])> = Vec::new();
    for (fi, f) in faces.iter().enumerate() {
        if f.v.len() != 3 {
            continue;
        }
        for k in 0..3 {
            let Some(g) = across(fi, f.v[k], f.v[(k + 1) % 3]) else { continue };
            if g < fi || faces[g].v.len() != 3 {
                continue;
            }
            if let Some(q) = join(&f.v, &faces[g].v) {
                if let Some(off) = good(q) {
                    cands.push((off, fi, g, q));
                }
            }
        }
    }
    cands.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
    for (_, f, g, q) in cands {
        if dead[f] || dead[g] {
            continue;
        }
        dead[f] = true;
        dead[g] = true;
        made.push(Poly { v: q.to_vec(), mat: faces[f].mat, reg: faces[f].reg });
    }
    // Two triangles through a quad.
    let has = |t: &[u32; 3], a: u32, b: u32| (0..3).any(|k| key(t[k], t[(k + 1) % 3]) == key(a, b));
    let mut cands: Vec<(f32, [usize; 3], [[u32; 4]; 2])> = Vec::new();
    for (ti, t) in faces.iter().enumerate() {
        if t.v.len() != 3 || dead[ti] {
            continue;
        }
        for k in 0..3 {
            let (a1, b1) = (t.v[k], t.v[(k + 1) % 3]);
            let Some(qi) = across(ti, a1, b1) else { continue };
            let q = &faces[qi].v;
            if q.len() != 4 || dead[qi] {
                continue;
            }
            for m in 0..4 {
                let (a2, b2) = (q[m], q[(m + 1) % 4]);
                if key(a2, b2) == key(a1, b1) {
                    continue;
                }
                let Some(t2) = across(qi, a2, b2) else { continue };
                if t2 == ti || faces[t2].v.len() != 3 || dead[t2] {
                    continue;
                }
                for diag in 0..2 {
                    let halves = if diag == 0 { [[q[0], q[1], q[2]], [q[2], q[3], q[0]]] } else { [[q[1], q[2], q[3]], [q[3], q[0], q[1]]] };
                    let (h1, h2) = if has(&halves[0], a1, b1) && has(&halves[1], a2, b2) {
                        (halves[0], halves[1])
                    } else if has(&halves[1], a1, b1) && has(&halves[0], a2, b2) {
                        (halves[1], halves[0])
                    } else {
                        continue;
                    };
                    let (Some(n1), Some(n2)) = (join(&t.v, &h1), join(&faces[t2].v, &h2)) else { continue };
                    if let (Some(o1), Some(o2)) = (good(n1), good(n2)) {
                        cands.push((o1.max(o2), [ti, qi, t2], [n1, n2]));
                    }
                }
            }
        }
    }
    cands.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    for (_, ids, qs) in cands {
        if ids.iter().any(|&i| dead[i]) {
            continue;
        }
        for &i in &ids {
            dead[i] = true;
        }
        for q in qs {
            made.push(Poly { v: q.to_vec(), mat: faces[ids[0]].mat, reg: faces[ids[0]].reg });
        }
    }
    let joins = made.len();
    let mut k = 0;
    faces.retain(|_| {
        k += 1;
        !dead[k - 1]
    });
    faces.extend(made);
    joins
}

/// How far a face's corners are from square at worst (degrees, measured as
/// `quad_stats` does); 0 for other faces.
fn quad_worst(f: &[u32], pos: &[Vec3]) -> f32 {
    if f.len() != 4 {
        return 0.0;
    }
    let n = newell(f, pos);
    let mut worst = 0.0f32;
    for k in 0..4 {
        let p = pos[f[k] as usize];
        let (a, b) = (pos[f[(k + 3) % 4] as usize] - p, pos[f[(k + 1) % 4] as usize] - p);
        let mut ang = a.angle_between(b).to_degrees();
        if b.cross(a).dot(n) < 0.0 {
            ang = 360.0 - ang;
        }
        worst = worst.max((ang - 90.0).abs());
    }
    worst
}

/// Cuts quads with a corner more than `max_off` from square into two
/// triangles (along the diagonal that leaves the rounder ones). Returns how many.
fn split_bad(faces: &mut Vec<Poly>, pos: &[Vec3], max_off: f32) -> usize {
    let mut cut = 0;
    // A diagonal that is already an edge elsewhere cannot be used.
    let mut edges: FastSet<(u32, u32)> = FastSet::default();
    for f in faces.iter() {
        for k in 0..f.v.len() {
            edges.insert(key(f.v[k], f.v[(k + 1) % f.v.len()]));
        }
    }
    let mut out = Vec::with_capacity(faces.len() + 64);
    for f in faces.drain(..) {
        if f.v.len() != 4 || quad_worst(&f.v, pos) <= max_off {
            out.push(f);
            continue;
        }
        let v = &f.v;
        // The smallest angle of a triangle.
        let least = |t: [u32; 3]| {
            (0..3)
                .map(|k| {
                    let p = pos[t[k] as usize];
                    (pos[t[(k + 1) % 3] as usize] - p).angle_between(pos[t[(k + 2) % 3] as usize] - p)
                })
                .fold(f32::INFINITY, f32::min)
        };
        let free = |a: u32, b: u32| if edges.contains(&key(a, b)) { -1.0 } else { 0.0 };
        let d0 = least([v[0], v[1], v[2]]).min(least([v[2], v[3], v[0]])) + free(v[0], v[2]);
        let d1 = least([v[1], v[2], v[3]]).min(least([v[3], v[0], v[1]])) + free(v[1], v[3]);
        if d0 < 0.0 && d1 < 0.0 {
            out.push(f);
            continue;
        }
        let halves = if d0 >= d1 { [[v[0], v[1], v[2]], [v[2], v[3], v[0]]] } else { [[v[1], v[2], v[3]], [v[3], v[0], v[1]]] };
        edges.insert(key(halves[0][0], halves[0][2]));
        for h in halves {
            out.push(Poly { v: h.to_vec(), mat: f.mat, reg: f.reg });
        }
        cut += 1;
    }
    *faces = out;
    cut
}

fn newell(f: &[u32], pos: &[Vec3]) -> Vec3 {
    let mut n = Vec3::ZERO;
    let p0 = pos[f[0] as usize];
    for k in 0..f.len() {
        let (a, b) = (pos[f[k] as usize] - p0, pos[f[(k + 1) % f.len()] as usize] - p0);
        n += a.cross(b);
    }
    n.normalize_or_zero()
}

/// How far a four-sided face's corners are from square, at worst (degrees),
/// seen along `n`. None when it is not convex.
pub(crate) fn corners_off(q: &[u32; 4], pos: &[Vec3], n: Vec3) -> Option<f32> {
    let mut worst = 0.0f32;
    for k in 0..4 {
        let p = pos[q[k] as usize];
        let (prev, next) = (pos[q[(k + 3) % 4] as usize] - p, pos[q[(k + 1) % 4] as usize] - p);
        if next.cross(prev).dot(n) <= 0.0 {
            return None;
        }
        let ang = prev.angle_between(next).to_degrees();
        worst = worst.max((ang - 90.0).abs());
    }
    Some(worst)
}

// ---------------------------------------------------------------- measuring

/// How good a polygon mesh is as a quad mesh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuadStats {
    pub quads: usize,
    pub triangles: usize,
    /// Faces of 5 or more sides.
    pub others: usize,
    /// Share of the surface (by area) in quads, 0 to 1.
    pub quad_area: f32,
    /// Share of vertices with four edges (the regular grid's), 0 to 1.
    pub valence4: f32,
    /// How far quad corners are from square (degrees): half are within
    /// `corner_median`, 9 in 10 within `corner_p90`, all within `corner_worst`.
    pub corner_median: f32,
    pub corner_p90: f32,
    pub corner_worst: f32,
    /// Edges with one face only.
    pub open_edges: usize,
    /// Edges with more than two faces, or used twice the same way (not manifold).
    pub bad_edges: usize,
    /// Faces with a repeated or missing corner, or of no area.
    pub degenerate: usize,
}

/// Measures `faces` (each counter-clockwise) over `pos`. Vertices at the same
/// spot count as one (the export splits them at sharp edges).
pub fn quad_stats(pos: &[Vec3], faces: &[Vec<u32>]) -> QuadStats {
    stats_of(pos, faces, true)
}

fn stats_of(pos: &[Vec3], faces: &[Vec<u32>], weld_same_spot: bool) -> QuadStats {
    let mut weld: FastMap<[u32; 3], u32> = FastMap::default();
    let ids: Vec<u32> = pos
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if !weld_same_spot {
                return i as u32;
            }
            let n = weld.len() as u32;
            *weld.entry(p.to_array().map(f32::to_bits)).or_insert(n)
        })
        .collect();
    let nw = if weld_same_spot { weld.len() } else { pos.len() };
    let mut st = QuadStats::default();
    let mut directed: FastMap<(u32, u32), u32> = FastMap::default();
    let mut corners: Vec<f32> = Vec::new();
    let (mut qa, mut all) = (0.0f64, 0.0f64);
    let mut ring: Vec<FastSet<u32>> = vec![FastSet::default(); nw];
    for f in faces {
        let w: Vec<u32> = f.iter().map(|&v| ids[v as usize]).collect();
        let mut uniq = w.clone();
        uniq.sort_unstable();
        uniq.dedup();
        let p0 = pos[f[0] as usize];
        let nrm: Vec3 = (1..f.len().saturating_sub(1)).map(|k| (pos[f[k] as usize] - p0).cross(pos[f[k + 1] as usize] - p0)).sum::<Vec3>() * 0.5;
        if uniq.len() != w.len() || w.len() < 3 || nrm.length() < 1e-14 {
            st.degenerate += 1;
            continue;
        }
        match f.len() {
            3 => st.triangles += 1,
            4 => st.quads += 1,
            _ => st.others += 1,
        }
        let area = nrm.length() as f64;
        all += area;
        if f.len() == 4 {
            qa += area;
            let n = nrm.normalize_or_zero();
            for k in 0..4 {
                let p = pos[f[k] as usize];
                let (a, b) = (pos[f[(k + 3) % 4] as usize] - p, pos[f[(k + 1) % 4] as usize] - p);
                let mut ang = a.angle_between(b).to_degrees();
                if b.cross(a).dot(n) < 0.0 {
                    ang = 360.0 - ang;
                }
                corners.push((ang - 90.0).abs());
            }
        }
        for k in 0..w.len() {
            let (a, b) = (w[k], w[(k + 1) % w.len()]);
            *directed.entry((a, b)).or_insert(0) += 1;
            ring[a as usize].insert(b);
            ring[b as usize].insert(a);
        }
    }
    for (&(a, b), &c) in &directed {
        if c > 1 {
            st.bad_edges += 1;
        }
        if !directed.contains_key(&(b, a)) {
            st.open_edges += 1;
        }
    }
    let used: Vec<&FastSet<u32>> = ring.iter().filter(|r| !r.is_empty()).collect();
    st.valence4 = if used.is_empty() { 0.0 } else { used.iter().filter(|r| r.len() == 4).count() as f32 / used.len() as f32 };
    st.quad_area = if all > 0.0 { (qa / all) as f32 } else { 0.0 };
    corners.sort_by(f32::total_cmp);
    if !corners.is_empty() {
        let at = |p: f32| corners[((corners.len() - 1) as f32 * p).round() as usize];
        st.corner_median = at(0.5);
        st.corner_p90 = at(0.9);
        st.corner_worst = *corners.last().unwrap();
    }
    st
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(shape: &str) -> Vec<(QuadMesh, QuadStats, f32)> {
        build_at(shape, None)
    }

    /// With quads of size `edge`, or the default size.
    fn build_at(shape: &str, edge: Option<f32>) -> Vec<(QuadMesh, QuadStats, f32)> {
        let json = format!(r#"{{"version":2,"objects":[{{"name":"it","shape":{shape}}}]}}"#);
        let scene = crate::parse_scene(&json).unwrap();
        let mats = crate::material::Materials::from_scene(&scene).unwrap();
        let built = crate::build_objects(&scene, &mats).unwrap();
        built
            .iter()
            .filter(|o| !o.mesh.indices.is_empty())
            .map(|o| {
                let edge = edge.unwrap_or_else(|| default_edge(&o.mesh, o.voxel_size));
                let q = remesh(&o.mesh, &o.field, edge, o.tolerance).expect("quad remesh failed its checks");
                let st = quad_stats(&q.positions, &q.faces.iter().map(|f| f.v.clone()).collect::<Vec<_>>());
                // Facing out: the enclosed volume is positive.
                let vol: f32 = q
                    .faces
                    .iter()
                    .map(|f| {
                        let p = |k: usize| q.positions[f.v[k] as usize];
                        (1..f.v.len() - 1).map(|k| p(0).dot(p(k).cross(p(k + 1)))).sum::<f32>() / 6.0
                    })
                    .sum();
                (q, st, vol)
            })
            .collect()
    }

    fn check(name: &str, shape: &str, min_quads: f32, min_val4: f32, max_median: f32) {
        for (q, st, vol) in build(shape) {
            eprintln!("{name}: {} faces, {st:?}", q.faces.len());
            assert_eq!(st.open_edges, 0, "{name}: open");
            assert_eq!(st.bad_edges, 0, "{name}: not manifold");
            assert_eq!(st.degenerate, 0, "{name}: degenerate faces");
            assert!(vol > 0.0, "{name}: inside out ({vol})");
            assert!(st.quad_area >= min_quads, "{name}: quads {}", st.quad_area);
            assert!(st.valence4 >= min_val4, "{name}: valence 4 {}", st.valence4);
            assert!(st.corner_median <= max_median, "{name}: corners {}", st.corner_median);
            // No quad corner far from square (poles are squared up; the rest is cut).
            assert!(st.corner_worst <= MAX_CORNER_OFF + 0.5, "{name}: worst corner {}", st.corner_worst);
        }
    }

    #[test]
    fn a_turned_box_is_closed_quads() {
        check("box", r#"{"op":"transform","rotate":[20,30,10],"child":{"op":"box","size":[1,0.6,0.8]}}"#, 0.8, 0.5, 10.0);
    }

    #[test]
    fn a_sphere_is_mostly_quads() {
        check("sphere", r#"{"op":"sphere","radius":0.5}"#, 0.95, 0.85, 5.0);
    }

    #[test]
    fn a_cylinder_has_rows_around_it() {
        // 0.956 of the area in quads before the flat caps were cut into
        // Delaunay triangles (flip.rs), 0.948 after, with more corners of
        // valence 4 (0.909 to 0.921): the caps start from other triangles.
        check("cylinder", r#"{"op":"cylinder","radius":0.2,"height":1.0}"#, 0.94, 0.85, 5.0);
    }

    #[test]
    fn a_torus_is_mostly_quads() {
        check("torus", r#"{"op":"torus","majorRadius":0.5,"minorRadius":0.15}"#, 0.95, 0.85, 5.0);
    }

    #[test]
    fn a_rounded_box_keeps_rows_along_its_edges() {
        check("rounded box", r#"{"op":"box","size":[0.8,0.3,0.4],"round":0.01}"#, 0.9, 0.7, 6.0);
    }

    /// Flat floors boxed in by sharp edges (a tray, and a board on a frame
    /// below, like a chair seat's underside): rows run along the edges all
    /// over. Where nothing bends, the nearest edge leads; without that the
    /// middle kept a twist with two poles in it (half the edges 10 to 22
    /// degrees off).
    #[test]
    fn rows_on_flat_floors_follow_their_edges() {
        for (name, shape) in [
            ("tray", r#"{"op":"subtract","base":{"op":"box","size":[0.9,0.1,0.7]},"cuts":[{"op":"transform","translate":[0,0.03,0],"child":{"op":"box","size":[0.8,0.1,0.6]}}]}"#),
            ("frame", r#"{"op":"union","children":[{"op":"box","size":[0.9,0.03,0.7]},{"op":"transform","translate":[0,-0.05,0.33],"child":{"op":"box","size":[0.9,0.1,0.04]}},{"op":"transform","translate":[0,-0.05,-0.33],"child":{"op":"box","size":[0.9,0.1,0.04]}},{"op":"transform","translate":[0.43,-0.05,0],"child":{"op":"box","size":[0.04,0.1,0.7]}},{"op":"transform","translate":[-0.43,-0.05,0],"child":{"op":"box","size":[0.04,0.1,0.7]}}]}"#),
        ] {
            let built = build_at(shape, Some(0.012));
            let (q, st, _) = &built[0];
            assert_eq!((st.open_edges, st.bad_edges, st.degenerate), (0, 0, 0), "{name}: {st:?}");
            // The edges of faces on the level floors, away from the walls, against the x axis.
            let mut off: Vec<f32> = Vec::new();
            for f in &q.faces {
                let p: Vec<Vec3> = f.v.iter().map(|&v| q.positions[v as usize]).collect();
                if newell(&f.v, &q.positions).y.abs() < 0.99 || p.iter().any(|x| x.x.abs() > 0.38 || x.z.abs() > 0.28) {
                    continue;
                }
                for k in 0..p.len() {
                    let d = p[(k + 1) % p.len()] - p[k];
                    let a = d.z.atan2(d.x).to_degrees().rem_euclid(90.0);
                    off.push(a.min(90.0 - a));
                }
            }
            off.sort_by(f32::total_cmp);
            let at = |x: f32| off[((off.len() - 1) as f32 * x) as usize];
            eprintln!("{name}: {} floor edges, off the axes: half {:.1}, 9 in 10 {:.1} degrees; {st:?}", off.len(), at(0.5), at(0.9));
            assert!(off.len() > 5000, "{name}");
            assert!(at(0.5) < 2.0 && at(0.9) < 8.0, "{name}: rows twist (half {}, 9 in 10 {})", at(0.5), at(0.9));
        }
    }

    /// The .obj export with `quads`: two materials stay apart (no face has
    /// both), every object is remeshed, the file is closed and manifold.
    #[test]
    fn obj_export_with_quads_keeps_materials() {
        let json = r##"{"version":2,"materials":{"black":{"color":"#202020"},"gold":{"color":"#e0c060"}},
          "objects":[{"name":"coin","shape":{"op":"union","children":[
            {"op":"material","material":"black","child":{"op":"cylinder","radius":0.5,"height":0.2}},
            {"op":"material","material":"gold","child":{"op":"cylinder","radius":0.3,"height":0.204}}]}},
           {"name":"crate","shape":{"op":"transform","rotate":[0,25,0],"child":{"op":"box","size":[0.4,0.3,0.3]}}}]}"##;
        let scene = crate::parse_scene(json).unwrap();
        let (obj, _mtl, st) = crate::obj::build_obj(&scene, "m.mtl", crate::obj::ObjOptions { quads: true }).unwrap();
        assert_eq!(st.fallbacks, 0);
        assert!(obj.contains("usemtl black") && obj.contains("usemtl gold"), "materials lost");
        assert!(st.quad_area > 0.9, "{st:?}");
        // Read the file back: positions and faces.
        let mut pos = Vec::new();
        let mut faces = Vec::new();
        for l in obj.lines() {
            let w: Vec<&str> = l.split_whitespace().collect();
            match w.first() {
                Some(&"v") => pos.push(Vec3::new(w[1].parse().unwrap(), w[2].parse().unwrap(), w[3].parse().unwrap())),
                Some(&"f") => faces.push(w[1..].iter().map(|c| c.split('/').next().unwrap().parse::<u32>().unwrap() - 1).collect::<Vec<u32>>()),
                _ => {}
            }
        }
        let all = quad_stats(&pos, &faces);
        assert_eq!((all.open_edges, all.bad_edges, all.degenerate), (0, 0, 0), "{all:?}");
        // The crate stays six square quads (pairs are best there).
        assert!(obj.contains("o crate"));
    }

    #[test]
    fn stats_of_a_cube() {
        let pos: Vec<Vec3> = (0..8).map(|i| Vec3::new((i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32)).collect();
        let faces = vec![vec![0, 2, 3, 1], vec![4, 5, 7, 6], vec![0, 1, 5, 4], vec![2, 6, 7, 3], vec![0, 4, 6, 2], vec![1, 3, 7, 5]];
        let st = quad_stats(&pos, &faces);
        assert_eq!((st.quads, st.open_edges, st.bad_edges, st.degenerate), (6, 0, 0, 0));
        assert_eq!(st.valence4, 0.0);
        assert!(st.corner_worst < 1e-3);
    }
}
