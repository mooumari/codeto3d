//! SDF -> triangle mesh, using sparse surface nets.
//!
//! Space is split into blocks, organized as an octree. Each octree node is
//! checked with interval arithmetic: if the field provably has one sign over
//! the whole node, it holds no surface and is skipped. Otherwise the tape is
//! specialized to that node (dropping parts that cannot matter there) and the
//! node is split, down to single blocks.
//!
//! Inside a block, this is dual contouring: every grid edge that crosses the
//! surface gets the exact crossing point and the surface normal there. Each
//! cell gets one vertex per separate sheet of surface passing through it,
//! placed where that sheet's tangent planes meet (so sharp edges and corners
//! stay sharp). Each crossing edge becomes a quad joining the 4 cells around it.

use std::collections::HashMap;
use std::sync::Arc;

use glam::Vec3;

use crate::bounds::{bounds, Aabb};
use crate::interval::Interval;
use crate::par::par_map;
use crate::qef::Qef;
use crate::sdf::Sdf;
use crate::tape::{Evaluator, IntervalScratch, Tape};

#[derive(Default, Clone, Debug)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// Linear RGB.
    pub colors: Vec<[f32; 3]>,
    /// Material index per vertex (into the scene's material table).
    pub materials: Vec<u32>,
    pub indices: Vec<u32>,
    /// Material index per triangle. Borders between materials run along triangle edges.
    pub face_materials: Vec<u32>,
    /// Color region per triangle: the sides of sharp color borders, which run
    /// along triangle edges like material borders. Export gives each side its own
    /// copy of the border vertices, colored like that side. Empty when there are
    /// no sharp color borders.
    pub face_regions: Vec<u32>,
}

impl Mesh {
    /// How many separate pieces it has, and how many of them are smaller than
    /// `min_size` every way (crumbs).
    pub fn piece_count(&self, min_size: f32) -> (usize, usize) {
        let nv = self.positions.len();
        let mut parent: Vec<u32> = (0..nv as u32).collect();
        fn find(p: &mut [u32], mut x: u32) -> u32 {
            while p[x as usize] != x {
                p[x as usize] = p[p[x as usize] as usize];
                x = p[x as usize];
            }
            x
        }
        for t in self.indices.chunks_exact(3) {
            for k in 1..3 {
                let (a, b) = (find(&mut parent, t[0]), find(&mut parent, t[k]));
                if a != b {
                    parent[a as usize] = b;
                }
            }
        }
        let mut lo = vec![Vec3::splat(f32::INFINITY); nv];
        let mut hi = vec![Vec3::splat(f32::NEG_INFINITY); nv];
        for &i in &self.indices {
            let r = find(&mut parent, i) as usize;
            let p = Vec3::from(self.positions[i as usize]);
            lo[r] = lo[r].min(p);
            hi[r] = hi[r].max(p);
        }
        let roots: Vec<usize> = (0..nv).filter(|&v| hi[v].x >= lo[v].x).collect();
        let crumbs = roots.iter().filter(|&&v| (hi[v] - lo[v]).max_element() < min_size).count();
        (roots.len(), crumbs)
    }

    /// Removes loose pieces (and sealed bubbles) whose bounds are smaller than
    /// `min_size` every way: crumbs left where a part is thinner than the grid
    /// can show. Returns the center of each one removed.
    pub fn drop_crumbs(&mut self, min_size: f32) -> Vec<Vec3> {
        self.drop_pieces(&|_| false, |size, _, _| size.max_element() < min_size)
    }

    /// Removes sealed bubbles (pieces facing inward: hollow spaces closed inside
    /// the solid) smaller than `max_size` every way. No one can see them; small
    /// ones come where joined parts close over a pocket (leaves crossing near a
    /// pot), with no cut to blame. Not behind glass: `clear(material)`.
    pub fn drop_bubbles(&mut self, max_size: f32, clear: &dyn Fn(u32) -> bool) -> usize {
        self.drop_pieces(clear, |size, volume, seen| volume < 0.0 && !seen && size.max_element() < max_size).len()
    }

    /// Removes the pieces for which `drop(size, signed volume, has a clear
    /// material)` holds. Returns the center of each one removed.
    fn drop_pieces(&mut self, clear: &dyn Fn(u32) -> bool, drop: impl Fn(Vec3, f32, bool) -> bool) -> Vec<Vec3> {
        let nv = self.positions.len();
        let mut parent: Vec<u32> = (0..nv as u32).collect();
        fn find(p: &mut [u32], mut x: u32) -> u32 {
            while p[x as usize] != x {
                p[x as usize] = p[p[x as usize] as usize];
                x = p[x as usize];
            }
            x
        }
        for t in self.indices.chunks_exact(3) {
            for k in 1..3 {
                let (a, b) = (find(&mut parent, t[0]), find(&mut parent, t[k]));
                if a != b {
                    parent[a as usize] = b;
                }
            }
        }
        let mut lo = vec![Vec3::splat(f32::INFINITY); nv];
        let mut hi = vec![Vec3::splat(f32::NEG_INFINITY); nv];
        for &i in &self.indices {
            let r = find(&mut parent, i) as usize;
            let p = Vec3::from(self.positions[i as usize]);
            lo[r] = lo[r].min(p);
            hi[r] = hi[r].max(p);
        }
        let mut volume = vec![0.0f32; nv];
        let mut seen = vec![false; nv];
        for (v, &m) in self.materials.iter().enumerate() {
            if clear(m) {
                let r = find(&mut parent, v as u32) as usize;
                seen[r] = true;
            }
        }
        for t in self.indices.chunks_exact(3) {
            let r = find(&mut parent, t[0]) as usize;
            let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(self.positions[t[k] as usize]) - lo[r]);
            volume[r] += a.dot(b.cross(c)) / 6.0;
        }
        let mut dropped = vec![false; nv];
        let mut centers = Vec::new();
        for v in 0..nv {
            if find(&mut parent, v as u32) as usize == v && hi[v].x >= lo[v].x && drop(hi[v] - lo[v], volume[v], seen[v]) {
                dropped[v] = true;
                centers.push((lo[v] + hi[v]) * 0.5);
            }
        }
        if centers.is_empty() {
            return centers;
        }
        let keep_tri: Vec<bool> = self.indices.chunks_exact(3).map(|t| !dropped[find(&mut parent, t[0]) as usize]).collect();
        let mut used = vec![false; nv];
        for (t, &k) in self.indices.chunks_exact(3).zip(&keep_tri) {
            if k {
                for &i in t {
                    used[i as usize] = true;
                }
            }
        }
        let mut remap = vec![u32::MAX; nv];
        let mut n = 0u32;
        for v in 0..nv {
            if used[v] {
                remap[v] = n;
                n += 1;
            }
        }
        let pick = |xs: &mut Vec<[f32; 3]>| {
            if xs.len() == nv {
                *xs = (0..nv).filter(|&v| used[v]).map(|v| xs[v]).collect();
            }
        };
        pick(&mut self.positions);
        pick(&mut self.normals);
        pick(&mut self.colors);
        if self.materials.len() == nv {
            self.materials = (0..nv).filter(|&v| used[v]).map(|v| self.materials[v]).collect();
        }
        let per_tri = |xs: &mut Vec<u32>| {
            if xs.len() == keep_tri.len() {
                *xs = xs.iter().zip(&keep_tri).filter(|(_, &k)| k).map(|(&x, _)| x).collect();
            }
        };
        per_tri(&mut self.face_materials);
        per_tri(&mut self.face_regions);
        self.indices = self
            .indices
            .chunks_exact(3)
            .zip(&keep_tri)
            .filter(|(_, &k)| k)
            .flat_map(|(t, _)| t.iter().map(|&i| remap[i as usize]))
            .collect();
        centers
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    /// Adds `other`'s triangles (a separate shell: no vertices shared).
    pub fn append(&mut self, other: Mesh) {
        let base = self.positions.len() as u32;
        let (fm, om) = (self.triangle_materials(), other.triangle_materials());
        if !self.face_regions.is_empty() || !other.face_regions.is_empty() {
            let mut a = std::mem::take(&mut self.face_regions);
            a.resize(fm.len(), 0);
            let off = a.iter().copied().max().map_or(0, |m| m + 1);
            let mut b = other.face_regions.clone();
            b.resize(om.len(), 0);
            a.extend(b.into_iter().map(|r| r + off));
            self.face_regions = a;
        }
        self.face_materials = fm.into_iter().chain(om).collect();
        self.positions.extend(other.positions);
        self.normals.extend(other.normals);
        self.colors.extend(other.colors);
        self.materials.extend(other.materials);
        self.indices.extend(other.indices.into_iter().map(|i| i + base));
    }
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Material of each triangle (stored, or else the one most of its corners have).
    pub fn triangle_materials(&self) -> Vec<u32> {
        if self.face_materials.len() == self.triangle_count() {
            return self.face_materials.clone();
        }
        self.indices
            .chunks_exact(3)
            .map(|t| {
                let m = [self.materials[t[0] as usize], self.materials[t[1] as usize], self.materials[t[2] as usize]];
                if m[1] == m[2] { m[1] } else { m[0] }
            })
            .collect()
    }
}

const BLOCK: usize = 16;
/// Grid limits: at most this many cells along any axis, and at most
/// `MAX_CELLS_TOTAL` in the whole box (the grid is sparse, so a long thin object
/// such as a guitar string can have many cells along its length cheaply).
pub(crate) const MAX_CELLS_PER_AXIS: f32 = 4096.0;
pub(crate) const MAX_CELLS_TOTAL: f64 = 1024.0 * 1024.0 * 1024.0;

/// The cell size for meshing `b` at `voxel`: `voxel`, or larger when the grid
/// would have too many cells.
pub(crate) fn coarsest_cell(b: &Aabb, voxel: f32) -> f32 {
    let mut h = voxel;
    let size0 = b.size() + Vec3::splat(4.0 * h);
    if size0.max_element() / h > MAX_CELLS_PER_AXIS {
        h = size0.max_element() / MAX_CELLS_PER_AXIS;
    }
    // Total cells: grow h until the box holds few enough (the margin grows with h).
    for _ in 0..8 {
        let s = b.size() + Vec3::splat(4.0 * h);
        let total = (s.x / h).ceil() as f64 * (s.y / h).ceil() as f64 * (s.z / h).ceil() as f64;
        if total <= MAX_CELLS_TOTAL {
            break;
        }
        h *= ((total / MAX_CELLS_TOTAL).cbrt() as f32) * 1.001;
    }
    h
}

/// Grid layout shared by all blocks.
struct Grid {
    origin: Vec3,
    h: f32,
    /// Cells per axis.
    n: [usize; 3],
}

impl Grid {
    /// Grid over `b` with a margin, cells of size `voxel` (larger if the grid
    /// would exceed MAX_CELLS_PER_AXIS or MAX_CELLS_TOTAL).
    fn fit(b: &Aabb, voxel: f32) -> Grid {
        let h = coarsest_cell(b, voxel);
        // Shapes tend to have faces exactly on their bounds; grid corners on a sharp
        // edge have no well-defined normal. An irregular offset keeps the grid off them.
        let origin = b.min - Vec3::new(1.618, 1.732, 1.414) * h;
        let size = b.size() + Vec3::splat(4.0 * h);
        let n = [
            ((size.x / h).ceil() as usize).max(1),
            ((size.y / h).ceil() as usize).max(1),
            ((size.z / h).ceil() as usize).max(1),
        ];
        Grid { origin, h, n }
    }

    /// Bits for the grid's outer faces (-x, +x, -y, +y, -z, +z) that the cell
    /// range [lo, hi) touches.
    fn boundary_mask(&self, lo: [usize; 3], hi: [usize; 3]) -> u8 {
        let mut m = 0;
        for a in 0..3 {
            if lo[a] == 0 {
                m |= 1 << (2 * a);
            }
            if hi[a] >= self.n[a] {
                m |= 2 << (2 * a);
            }
        }
        m
    }

    /// World box covered by cells [lo, hi) per axis, padded by one cell so that
    /// vertex projection and normals near the edge stay inside it.
    fn region(&self, lo: [usize; 3], hi: [usize; 3]) -> Aabb {
        let f = |i: usize, a: usize| self.origin[a] + i.min(self.n[a]) as f32 * self.h;
        let pad = Vec3::splat(self.h);
        Aabb::new(
            Vec3::new(f(lo[0], 0), f(lo[1], 1), f(lo[2], 2)) - pad,
            Vec3::new(f(hi[0], 0), f(hi[1], 1), f(hi[2], 2)) + pad,
        )
    }
}

type Blocks = Vec<([usize; 3], Arc<Tape>)>;

/// Octree descent over block ranges [lo, hi). Returns the blocks that may contain
/// surface, each with a tape specialized to it, and the outer grid faces that
/// a provably inside region touches (see `boundary_mask`).
fn find_blocks(tape: &Arc<Tape>, grid: &Grid, lo: [usize; 3], hi: [usize; 3]) -> (Blocks, u8) {
    // An empty range holds nothing (and could not be split smaller).
    if (0..3).any(|a| hi[a] <= lo[a]) {
        return (Vec::new(), 0);
    }
    let cells_lo = [lo[0] * BLOCK, lo[1] * BLOCK, lo[2] * BLOCK];
    let cells_hi = [hi[0] * BLOCK, hi[1] * BLOCK, hi[2] * BLOCK];
    let r = grid.region(cells_lo, cells_hi);
    let mut scratch = IntervalScratch::default();
    let iv = tape.eval_interval(
        [Interval::new(r.min.x, r.max.x), Interval::new(r.min.y, r.max.y), Interval::new(r.min.z, r.max.z)],
        &mut scratch,
    );
    // Small margin for floating point rounding.
    let eps = grid.h * 1e-3;
    if iv.lo > eps {
        return (Vec::new(), 0);
    }
    if iv.hi < -eps {
        return (Vec::new(), grid.boundary_mask(cells_lo, cells_hi));
    }
    let tape = match tape.specialize(&scratch.choices) {
        Some(t) => Arc::new(t),
        None => tape.clone(),
    };
    if (0..3).all(|a| hi[a] - lo[a] == 1) {
        return (vec![(lo, tape)], 0);
    }
    // Split every axis longer than one block in half.
    let mut ranges: Vec<([usize; 3], [usize; 3])> = vec![(lo, hi)];
    for a in 0..3 {
        if hi[a] - lo[a] > 1 {
            let mid = lo[a] + (hi[a] - lo[a]) / 2;
            ranges = ranges
                .into_iter()
                .flat_map(|(l, h)| {
                    let (mut h1, mut l2) = (h, l);
                    h1[a] = mid;
                    l2[a] = mid;
                    [(l, h1), (l2, h)]
                })
                .collect();
        }
    }
    let mut out = (Vec::new(), 0);
    for (b, m) in par_map(&ranges, |(l, h)| find_blocks(&tape, grid, *l, *h)) {
        out.0.extend(b);
        out.1 |= m;
    }
    out
}

/// One surface vertex: a cell can hold several (one per separate sheet of surface).
struct Vert {
    pos: Vec3,
    normal: Vec3,
    color: Vec3,
    material: u32,
}

/// A cell the surface passes through.
struct Cell {
    cell: [u32; 3],
    /// Index of the cell's first vertex in its block's vertex list.
    first: u32,
    /// For each local edge (axis * 8 + corner), the vertex (relative to `first`)
    /// of the sheet crossing it, or NO_VERT.
    edge_vert: [u8; 24],
    /// bits 0-2: the edge along x/y/z from the cell's min corner crosses the surface.
    /// bits 3-5: that min corner is inside (orients the quad).
    edges: u8,
    /// Which of its 8 corners are inside (bit `x + 2y + 4z`).
    mask: u8,
}

const NO_VERT: u8 = u8::MAX;

/// Right-handed in-plane axes (u, w) around each axis, u × w = axis.
const AROUND: [(usize, usize); 3] = [(1, 2), (2, 0), (0, 1)];

/// The field a mesh was made from, kept for measuring how far a simplified
/// mesh strays from the true surface. Holds the tapes specialized per block.
pub struct Field {
    origin: Vec3,
    h: f32,
    /// Cells per axis.
    n: [usize; 3],
    blocks: HashMap<[usize; 3], Arc<Tape>>,
    /// Blocks whose tape is still long (many parts close together: a ring of
    /// tentacles, each a chain of tube pieces) are cut again into `SUB`-cell
    /// boxes, each tape made when first asked (see `Field::sub_tape`). A
    /// 16-cell block can keep half of a thousand-part shape; a 4-cell box a few.
    subs: HashMap<[usize; 3], Box<[std::sync::OnceLock<Option<Box<Tape>>>]>>,
    full: Arc<Tape>,
    /// Away from the surface (see `field_with_air`): a cut-down tape per
    /// `FAR` x `FAR` x `FAR` blocks, so points in the air are quick too.
    far: Option<Box<Far>>,
}

/// Blocks per side of one `Far` region.
const FAR: usize = 2;

struct Far {
    /// Regions per axis.
    dims: [usize; 3],
    /// One tape per region, x fastest.
    tapes: Vec<Arc<Tape>>,
    /// Regions whose tape is still long (the air among a bonsai's thousands of
    /// needle clusters kept 3,500 steps of them) are cut again into
    /// `AIR_SUB`-cell boxes, each tape made when first asked (as `Field::subs`).
    subs: Vec<Option<Box<[std::sync::OnceLock<Option<Box<Tape>>>]>>>,
}

/// Cells per side of a `Far` region's smaller boxes.
const AIR_SUB: usize = 8;

impl Far {
    fn new(dims: [usize; 3], tapes: Vec<Arc<Tape>>) -> Far {
        let per = (FAR * BLOCK / AIR_SUB).pow(3);
        let subs = tapes
            .iter()
            .map(|t| (t.prim_count() > SUB_MIN_PRIMS).then(|| (0..per).map(|_| std::sync::OnceLock::new()).collect()))
            .collect();
        Far { dims, tapes, subs }
    }
}

/// Octree descent over `FAR`-block regions [lo, hi): each region's tape, cut
/// down to the shapes that can be nearest anywhere in it (the same values as
/// the whole shape there).
fn far_tapes(tape: &Arc<Tape>, grid: &Grid, lo: [usize; 3], hi: [usize; 3]) -> Vec<([usize; 3], Arc<Tape>)> {
    let cells = |r: [usize; 3]| r.map(|i| i * FAR * BLOCK);
    let r = grid.region(cells(lo), cells(hi));
    let mut scratch = IntervalScratch::default();
    tape.eval_interval([Interval::new(r.min.x, r.max.x), Interval::new(r.min.y, r.max.y), Interval::new(r.min.z, r.max.z)], &mut scratch);
    let tape = match tape.specialize(&scratch.choices) {
        Some(t) => Arc::new(t),
        None => tape.clone(),
    };
    if (0..3).all(|a| hi[a] - lo[a] == 1) {
        return vec![(lo, tape)];
    }
    let mut ranges: Vec<([usize; 3], [usize; 3])> = vec![(lo, hi)];
    for a in 0..3 {
        if hi[a] - lo[a] > 1 {
            let mid = lo[a] + (hi[a] - lo[a]) / 2;
            ranges = ranges
                .into_iter()
                .flat_map(|(l, h)| {
                    let (mut h1, mut l2) = (h, l);
                    h1[a] = mid;
                    l2[a] = mid;
                    [(l, h1), (l2, h)]
                })
                .collect();
        }
    }
    par_map(&ranges, |(l, h)| far_tapes(&tape, grid, *l, *h)).into_iter().flatten().collect()
}

/// Evaluates a Field at single points, with each block's cut-down tape.
pub struct Probe<'a> {
    field: &'a Field,
    /// One evaluator, switched to each block's tape as points come (cut-down
    /// tapes keep the whole tape's numbering, so one scratch fits all; one
    /// evaluator per block made a block's worth of scratch each time, which on a
    /// shape of a thousand parts cost more than measuring).
    ev: Evaluator<'a>,
    /// The last block asked about: its key, whether it is near the surface
    /// and whether it has smaller boxes (points come in runs from one block,
    /// and two map lookups a point cost a fair part of measuring it).
    last: Option<([usize; 3], bool, bool)>,
    /// The last place an evaluator was set up for.
    set: Option<Where>,
}

/// Cells per side of a block's smaller boxes (see `Field::subs`).
const SUB: usize = 4;
/// Blocks whose tape has more parts than this get smaller boxes.
const SUB_MIN_PRIMS: usize = 16;

impl Field {
    fn new(origin: Vec3, h: f32, n: [usize; 3], blocks: HashMap<[usize; 3], Arc<Tape>>, full: Arc<Tape>) -> Field {
        let per = (BLOCK / SUB).pow(3);
        let subs = blocks
            .iter()
            .filter(|(_, t)| t.prim_count() > SUB_MIN_PRIMS)
            .map(|(k, _)| (*k, (0..per).map(|_| std::sync::OnceLock::new()).collect()))
            .collect();
        Field { origin, h, n, blocks, subs, full, far: None }
    }

    /// The tape for box `i` (x fastest) of block `k`: the block's tape cut
    /// down to that box (a hair bigger, for rounding), or None when nothing
    /// can be left out.
    fn sub_tape(&self, k: [usize; 3], i: usize) -> Option<Box<Tape>> {
        use crate::interval::Interval;
        let per = BLOCK / SUB;
        let s = [i % per, (i / per) % per, i / (per * per)];
        let lo = self.origin + Vec3::from_array([0, 1, 2].map(|a| (k[a] * BLOCK + s[a] * SUB) as f32)) * self.h;
        let pad = self.h * 0.01;
        let (lo, hi) = (lo - pad, lo + Vec3::splat(SUB as f32 * self.h) + pad);
        let tape = &self.blocks[&k];
        let mut scratch = crate::tape::IntervalScratch::default();
        tape.eval_interval([Interval::new(lo.x, hi.x), Interval::new(lo.y, hi.y), Interval::new(lo.z, hi.z)], &mut scratch);
        tape.specialize(&scratch.choices).map(Box::new)
    }

    /// The tape for box `i` (x fastest) of air region `r` (see `Far::subs`).
    fn air_sub_tape(&self, r: usize, i: usize) -> Option<Box<Tape>> {
        use crate::interval::Interval;
        let far = self.far.as_ref().unwrap();
        let per = FAR * BLOCK / AIR_SUB;
        let rk = [r % far.dims[0], (r / far.dims[0]) % far.dims[1], r / (far.dims[0] * far.dims[1])];
        let s = [i % per, (i / per) % per, i / (per * per)];
        let lo = self.origin + Vec3::from_array([0, 1, 2].map(|a| (rk[a] * FAR * BLOCK + s[a] * AIR_SUB) as f32)) * self.h;
        let pad = self.h * 0.01;
        let (lo, hi) = (lo - pad, lo + Vec3::splat(AIR_SUB as f32 * self.h) + pad);
        let tape = &far.tapes[r];
        let mut scratch = crate::tape::IntervalScratch::default();
        tape.eval_interval([Interval::new(lo.x, hi.x), Interval::new(lo.y, hi.y), Interval::new(lo.z, hi.z)], &mut scratch);
        tape.specialize(&scratch.choices).map(Box::new)
    }

    /// How many of the air regions' smaller boxes have their tape made.
    #[cfg(test)]
    pub(crate) fn air_boxes_made(&self) -> usize {
        self.far.as_ref().map_or(0, |f| f.subs.iter().flatten().map(|s| s.iter().filter(|c| c.get().is_some()).count()).sum())
    }

    /// The cell size actually used. Larger than the requested voxel when the grid
    /// would have had more than MAX_CELLS_PER_AXIS cells per axis.
    pub fn cell_size(&self) -> f32 {
        self.h
    }

    /// The grid: where it starts, its cell size and its cells per axis.
    pub fn grid(&self) -> (Vec3, f32, [usize; 3]) {
        (self.origin, self.h, self.n)
    }

    /// Where grid point (0, 0, 0) lies; the others are a cell apart.
    pub fn origin(&self) -> Vec3 {
        self.origin
    }

    /// The boxes near the surface (where the field has cut-down tapes).
    pub fn surface_boxes(&self) -> Vec<Aabb> {
        let side = self.h * BLOCK as f32;
        let mut keys: Vec<&[usize; 3]> = self.blocks.keys().collect();
        keys.sort_unstable();
        keys.into_iter()
            .map(|k| {
                let lo = self.origin + Vec3::new(k[0] as f32, k[1] as f32, k[2] as f32) * side;
                Aabb::new(lo, lo + Vec3::splat(side))
            })
            .collect()
    }

    /// The whole shape's distance at each point (not the tape cut down to the
    /// point's block: those are for points near the grid's surface, and a cut
    /// tape was 3 cm out at a mirrored part's face between grid points).
    pub fn eval_whole(&self, pts: &[Vec3], out: &mut [f32]) {
        Evaluator::new(&self.full).eval_many(pts, out);
    }

    /// The whole shape's sample (distance, color, material) at each point.
    pub fn sample_whole(&self, pts: &[Vec3]) -> Vec<crate::sdf::Sample> {
        let mut ev = Evaluator::new(&self.full);
        pts.iter().map(|&p| ev.sample(p)).collect()
    }

    /// A fingerprint of the shape near the surface over the field's region:
    /// the blocks and their cut-down tapes (which leave out what is far away),
    /// so a change elsewhere in the scene does not change it.
    pub fn fingerprint(&self, h: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        self.origin.to_array().map(f32::to_bits).hash(h);
        self.h.to_bits().hash(h);
        let mut keys: Vec<&[usize; 3]> = self.blocks.keys().collect();
        keys.sort_unstable();
        // Blocks often share one tape: each tape once. Their ops' settings
        // looked up in the whole tape's (written out once, not per block).
        let settings = self.full.settings_hashes();
        let mut seen: HashMap<*const Tape, u64> = HashMap::new();
        for k in keys {
            let tape = &self.blocks[k];
            let th = *seen.entry(Arc::as_ptr(tape)).or_insert_with(|| {
                let mut s = std::collections::hash_map::DefaultHasher::new();
                tape.fingerprint(settings.as_ref(), &mut s);
                std::hash::Hasher::finish(&s)
            });
            (k, th).hash(h);
        }
    }

    /// `Probe::eval_many` spread over the cores, for many points at once.
    pub fn eval_par(&self, pts: &[Vec3], out: &mut [f32]) {
        const CHUNK: usize = 512;
        if pts.len() <= CHUNK {
            self.probe().eval_many(pts, out);
            return;
        }
        let chunks: Vec<&[Vec3]> = pts.chunks(CHUNK).collect();
        let parts = crate::par::par_map_init(&chunks, || self.probe(), |probe, c| {
            let mut d = vec![0.0f32; c.len()];
            probe.eval_many(c, &mut d);
            d
        });
        for (o, d) in out.chunks_mut(CHUNK).zip(parts) {
            o.copy_from_slice(&d);
        }
    }

    /// Only the air around this field's grid, `grow` out from it on every
    /// side, in regions of cut-down tapes (about `cells` cells across): for
    /// points out of the grid, where a probe reads the whole tape. Each
    /// region's tape gives the whole shape's values there.
    pub fn air_around(&self, grow: f32, cells: f32) -> Field {
        let mut size = Vec3::new(self.n[0] as f32, self.n[1] as f32, self.n[2] as f32) * self.h;
        if !(size.min_element() >= 0.0) {
            size = Vec3::ZERO;
        }
        let region = Aabb::new(self.origin - Vec3::splat(grow), self.origin + size + Vec3::splat(grow));
        let grid = Grid::fit(&region, (region.size().max_element() / cells).max(1e-6));
        let dims = grid.n.map(|n| n.div_ceil(BLOCK * FAR).max(1));
        let mut tapes = vec![self.full.clone(); dims[0] * dims[1] * dims[2]];
        for (k, t) in far_tapes(&self.full, &grid, [0; 3], dims) {
            tapes[k[0] + dims[0] * (k[1] + dims[1] * k[2])] = t;
        }
        let mut f = Field::new(grid.origin, grid.h, grid.n, HashMap::new(), self.full.clone());
        f.far = Some(Box::new(Far::new(dims, tapes)));
        f
    }

    pub fn probe(&self) -> Probe<'_> {
        Probe { field: self, ev: Evaluator::new(&self.full), last: None, set: None }
    }

    /// The thickness of the thin walls (their middle value), found from the
    /// field alone, so walls too thin for the grid to show at all (a sheet of
    /// paper, a sign half a cell thick) are found too. Points spread over the
    /// blocks near the surface are moved onto the surface, then stepped 1.5 cells
    /// into it: past a thin wall they are outside again, beyond a far side that
    /// faces straight back. None when fewer than 4 points find a wall under 1.5
    /// cells over more than 3 cells (sharp edges and tips, whose far side leans
    /// away, do not count, nor crumbs).
    pub fn thin_wall_thickness(&self) -> Option<f32> {
        let found = self.thin_spots();
        let h = self.h;
        // A wall spreads over an area: thin spots within 3 cells (or 6 wall
        // thicknesses) of each other only are a crumb (a tiny ball), left to the
        // crumb check.
        let lo = found.iter().fold(Vec3::splat(f32::MAX), |a, b| a.min(b.0));
        let hi = found.iter().fold(Vec3::splat(f32::MIN), |a, b| a.max(b.0));
        let mut t: Vec<f32> = found.iter().map(|f| f.1).collect();
        if t.len() < 4 {
            return None;
        }
        let thick = wall_thickness(&mut t);
        // (A wall much thinner than a cell may spread over fewer cells: a small cup.)
        ((hi - lo).max_element() >= (h * 3.0).min(thick * 6.0)).then_some(thick)
    }

    /// Spots on the surface with a wall under 1.5 cells behind them, and how
    /// thick it is there (see `thin_wall_thickness`).
    pub fn thin_spots(&self) -> Vec<(Vec3, f32)> {
        self.thin_spots_counted().0
    }

    /// [`Field::thin_spots`], and how many spots on the surface were looked at.
    pub fn thin_spots_counted(&self) -> (Vec<(Vec3, f32)>, usize) {
        self.thin_spots_up_to(4, 200_000)
    }

    /// Thin spots from a finer lattice: at least `lattice` points along each
    /// block side (up to 16), up to about `most` points in all.
    pub fn thin_spots_fine(&self, lattice: usize, most: usize) -> Vec<(Vec3, f32)> {
        self.thin_spots_up_to(lattice, most).0
    }

    fn thin_spots_up_to(&self, least: usize, most: usize) -> (Vec<(Vec3, f32)>, usize) {
        let h = self.h;
        let mut keys: Vec<&[usize; 3]> = self.blocks.keys().collect();
        keys.sort_unstable();
        // At least about 8000 points, so a small object (one block) is covered too.
        let lattice = [4usize, 8, 16].into_iter().filter(|&l| l >= least).find(|l| keys.len() * l * l * l >= 8000).unwrap_or(16);
        let gap = (BLOCK / lattice) as f32 * h;
        // At most about 200 000 points (`most`): skip blocks evenly on huge objects.
        let per = lattice * lattice * lattice;
        let stride = (keys.len() * per / most.max(1)).max(1);
        let mut q: Vec<Vec3> = Vec::new();
        for k in keys.iter().step_by(stride) {
            let base = self.origin + Vec3::new(k[0] as f32, k[1] as f32, k[2] as f32) * (BLOCK as f32 * h);
            for i in 0..per {
                let c = Vec3::new((i % lattice) as f32, ((i / lattice) % lattice) as f32, (i / (lattice * lattice)) as f32);
                q.push(base + (c + 0.5) * gap);
            }
        }
        self.thin_spots_from_counted(&q, gap * 1.8)
    }

    /// Thin spots found from the given points: those within `near` of the
    /// surface are moved onto it and stepped in (see `thin_spots`). A mesh's
    /// vertices make dense seeds where the lattice is sparse: a lattice of 4
    /// cells hit only 3 of 13 rib flanges 3 cells wide.
    pub fn thin_spots_from(&self, q: &[Vec3], near: f32) -> Vec<(Vec3, f32)> {
        self.thin_spots_from_counted(q, near).0
    }

    /// [`Field::thin_spots_from`], and how many spots on the surface were looked at.
    fn thin_spots_from_counted(&self, q: &[Vec3], near: f32) -> (Vec<(Vec3, f32)>, usize) {
        let h = self.h;
        let mut probe = self.probe();
        let grad = |probe: &mut Probe, pts: &[Vec3], e: f32| -> Vec<Vec3> {
            let mut g = Vec::with_capacity(pts.len() * 6);
            for p in pts {
                for a in [Vec3::X, Vec3::Y, Vec3::Z] {
                    g.push(*p + a * e);
                    g.push(*p - a * e);
                }
            }
            let mut d = vec![0.0f32; g.len()];
            probe.eval_many(&g, &mut d);
            d.chunks_exact(6).map(|v| Vec3::new(v[0] - v[1], v[2] - v[3], v[4] - v[5]).normalize_or_zero()).collect()
        };
        let mut d = vec![0.0f32; q.len()];
        probe.eval_many(&q, &mut d);
        // Only points near the surface; then onto it (three steps, for fields
        // that are not exact distances).
        let mut p: Vec<Vec3> = q.iter().zip(&d).filter(|(_, v)| v.abs() < near).map(|(x, _)| *x).collect();
        for _ in 0..3 {
            let mut v = vec![0.0f32; p.len()];
            probe.eval_many(&p, &mut v);
            let g = grad(&mut probe, &p, h * 0.05);
            for i in 0..p.len() {
                p[i] -= g[i] * v[i];
            }
        }
        // Only those that got there: a point in the middle of a solid (where
        // two faces are equally near, the slope says nothing) stays deep
        // inside, and stepping in from it found walls inside a rib's web.
        {
            let mut v = vec![0.0f32; p.len()];
            probe.eval_many(&p, &mut v);
            let mut k = 0;
            p.retain(|_| {
                k += 1;
                v[k - 1].abs() < h * 0.1
            });
        }
        let n = grad(&mut probe, &p, h * 0.05);
        // Step in by a quarter, half, one and one and a half cells: the shortest
        // step that comes out past a wall measures it (a long step can cross a
        // thin cup's wall and land in its hollow, facing any way).
        let mut found: Vec<Option<f32>> = vec![None; p.len()];
        for s in [0.25, 0.5, 1.0, 1.5].map(|k| h * k) {
            let idx: Vec<usize> = (0..p.len()).filter(|&i| found[i].is_none() && n[i] != Vec3::ZERO).collect();
            let far: Vec<Vec3> = idx.iter().map(|&i| p[i] - n[i] * s).collect();
            let mut fd = vec![0.0f32; far.len()];
            probe.eval_many(&far, &mut fd);
            let fg = grad(&mut probe, &far, s * 0.05);
            // The middle of the wall must be inside.
            let mids: Vec<Vec3> = idx.iter().zip(&fd).map(|(&i, &f)| p[i] - n[i] * ((s - f) * 0.5).max(0.0)).collect();
            let mut md = vec![0.0f32; mids.len()];
            probe.eval_many(&mids, &mut md);
            for (k, &i) in idx.iter().enumerate() {
                let t = s - fd[k];
                if fd[k] > 0.0 && fg[k].dot(-n[i]) > 0.985 && t > 0.0 && md[k] < -t * 0.25 {
                    found[i] = Some(t);
                }
            }
        }
        ((0..p.len()).filter_map(|i| found[i].map(|t| (p[i], t))).collect(), p.len())
    }
}

/// The thickness of a wall from the thin spots measured on it: the middle value
/// (a tapered edge, a knife's, runs from nothing upward, and its thinnest bits
/// would ask for absurdly small cells).
pub(crate) fn wall_thickness(t: &mut [f32]) -> f32 {
    t.sort_by(f32::total_cmp);
    t[t.len() / 2]
}

#[derive(Clone, Copy, PartialEq)]
enum Where {
    /// A block near the surface.
    Surface([usize; 3]),
    /// One of the smaller boxes of a block near the surface (see `Field::subs`).
    Sub([usize; 3], usize),
    /// Away from the surface, in a `Far` region (its index).
    Air(usize),
    /// One of the smaller boxes of a `Far` region (see `Far::subs`).
    AirSub(usize, usize),
    /// Elsewhere: the whole shape.
    Full,
}

impl<'a> Probe<'a> {
    /// Whether `p` is inside the grid, where blocks with cut-down tapes are
    /// (outside, the whole tape is read).
    pub fn inside_grid(&mut self, p: Vec3) -> bool {
        !matches!(self.block_of(p), Where::Full)
    }
    fn block_of(&mut self, p: Vec3) -> Where {
        let f = self.field;
        let c = ((p - f.origin) / (f.h * BLOCK as f32)).floor();
        let key = [c.x as usize, c.y as usize, c.z as usize];
        if c.min_element() < 0.0 {
            return Where::Full;
        }
        let (near, subs) = match self.last {
            Some((k, near, subs)) if k == key => (near, subs),
            _ => {
                let near = f.blocks.contains_key(&key);
                let subs = near && f.subs.contains_key(&key);
                self.last = Some((key, near, subs));
                (near, subs)
            }
        };
        if near {
            if subs {
                let per = BLOCK / SUB;
                let cell = (p - f.origin) / f.h;
                let s = [0, 1, 2].map(|a| ((cell[a] - (key[a] * BLOCK) as f32) / SUB as f32).floor().clamp(0.0, (per - 1) as f32) as usize);
                return Where::Sub(key, s[0] + per * (s[1] + per * s[2]));
            }
            return Where::Surface(key);
        }
        match &f.far {
            Some(far) => {
                // (Only inside the grid: each region's tape holds there.)
                let cell = (p - f.origin) / f.h;
                let r = key.map(|k| k / FAR);
                if (0..3).all(|a| cell[a] < f.n[a] as f32 && r[a] < far.dims[a]) {
                    let i = r[0] + far.dims[0] * (r[1] + far.dims[1] * r[2]);
                    if far.subs[i].is_none() {
                        return Where::Air(i);
                    }
                    let per = FAR * BLOCK / AIR_SUB;
                    let s = [0, 1, 2].map(|a| ((cell[a] - (r[a] * FAR * BLOCK) as f32) / AIR_SUB as f32).floor().clamp(0.0, (per - 1) as f32) as usize);
                    Where::AirSub(i, s[0] + per * (s[1] + per * s[2]))
                } else {
                    Where::Full
                }
            }
            None => Where::Full,
        }
    }

    fn evaluator(&mut self, at: Where) -> &mut Evaluator<'a> {
        if self.set == Some(at) {
            return &mut self.ev;
        }
        self.set = Some(at);
        let field: &'a Field = self.field;
        let tape: &'a Tape = match at {
            Where::Surface(k) => &field.blocks[&k],
            Where::Sub(k, i) => match field.subs[&k][i].get_or_init(|| field.sub_tape(k, i)) {
                Some(t) => t,
                None => &field.blocks[&k],
            },
            Where::Air(i) => &field.far.as_ref().unwrap().tapes[i],
            Where::AirSub(r, i) => {
                let far = field.far.as_ref().unwrap();
                match far.subs[r].as_ref().unwrap()[i].get_or_init(|| field.air_sub_tape(r, i)) {
                    Some(t) => t,
                    None => &far.tapes[r],
                }
            }
            Where::Full => &field.full,
        };
        self.ev.set_tape(tape);
        &mut self.ev
    }

    /// Distance at one point.
    pub fn eval(&mut self, p: Vec3) -> f32 {
        let at = self.block_of(p);
        self.evaluator(at).eval(p)
    }

    /// Unit gradient direction (surface normal) at `p`, as `Evaluator::normal`.
    pub fn normal(&mut self, p: Vec3, eps: f32) -> Vec3 {
        let k = [Vec3::new(1.0, -1.0, -1.0), Vec3::new(-1.0, -1.0, 1.0), Vec3::new(-1.0, 1.0, -1.0), Vec3::ONE];
        let pts = [p + k[0] * eps, p + k[1] * eps, p + k[2] * eps, p + k[3] * eps];
        let mut d = [0.0; 4];
        self.eval_many(&pts, &mut d);
        ((k[0] * d[0] + k[1] * d[1] + k[2] * d[2] + k[3] * d[3]) / (4.0 * eps)).normalize_or_zero()
    }

    /// Distance, color and material at one point.
    pub fn sample(&mut self, p: Vec3) -> crate::sdf::Sample {
        let at = self.block_of(p);
        self.evaluator(at).sample(p)
    }

    /// Evaluates points, grouping runs of points in the same block into one batch.
    pub fn eval_many(&mut self, pts: &[Vec3], out: &mut [f32]) {
        let mut i = 0;
        while i < pts.len() {
            let at = self.block_of(pts[i]);
            let mut j = i + 1;
            while j < pts.len() && self.block_of(pts[j]) == at {
                j += 1;
            }
            self.evaluator(at).eval_many(&pts[i..j], &mut out[i..j]);
            i = j;
        }
    }
}

/// The field of `sdf` over `region` without meshing it: tapes cut down to the
/// blocks near the surface, so points there are quick to measure (points
/// elsewhere use the whole shape).
pub fn field_over(sdf: &Sdf, region: &Aabb, voxel: f32) -> Field {
    let tape = Arc::new(Tape::compile(sdf));
    let grid = Grid::fit(region, voxel);
    let n = grid.n;
    let nb = [n[0].div_ceil(BLOCK), n[1].div_ceil(BLOCK), n[2].div_ceil(BLOCK)];
    let (blocks, _) = find_blocks(&tape, &grid, [0; 3], nb);
    Field::new(grid.origin, grid.h, n, blocks.into_iter().collect(), tape)
}

/// A field with the cells `field_over` would have but no blocks found: only
/// for its cell size and the whole shape's values (`eval_whole`,
/// `sample_whole`), when finding the blocks may not be needed.
pub fn bare_field(sdf: &Sdf, voxel: f32) -> Field {
    let grid = Grid::fit(&bounds(sdf), voxel);
    Field::new(grid.origin, grid.h, grid.n, HashMap::new(), Arc::new(Tape::compile(sdf)))
}

/// `field_over`, quick away from the surface too (each region of the air gets
/// a cut-down tape): for tracing rays, whose shadow and in-between steps are
/// mostly in the air.
pub fn field_with_air(sdf: &Sdf, region: &Aabb, voxel: f32) -> Field {
    let mut f = field_over(sdf, region, voxel);
    let grid = Grid { origin: f.origin, h: f.h, n: f.n };
    let dims = f.n.map(|n| n.div_ceil(BLOCK * FAR).max(1));
    let mut tapes = vec![f.full.clone(); dims[0] * dims[1] * dims[2]];
    for (k, t) in far_tapes(&f.full, &grid, [0; 3], dims) {
        tapes[k[0] + dims[0] * (k[1] + dims[1] * k[2])] = t;
    }
    f.far = Some(Box::new(Far::new(dims, tapes)));
    f
}

/// The same field again (as `Field::grid` gave it): for a mesh kept from
/// before, whose shape is unchanged.
pub fn field_again(sdf: &Sdf, (origin, h, n): (Vec3, f32, [usize; 3])) -> Field {
    let tape = Arc::new(Tape::compile(sdf));
    let grid = Grid { origin, h, n };
    let nb = [n[0].div_ceil(BLOCK), n[1].div_ceil(BLOCK), n[2].div_ceil(BLOCK)];
    // An empty shape has an empty grid: nothing to find (splitting an empty
    // range would go on forever).
    if nb.contains(&0) {
        return Field::new(origin, h, n, HashMap::new(), tape);
    }
    let (blocks, _) = find_blocks(&tape, &grid, [0; 3], nb);
    Field::new(origin, h, n, blocks.into_iter().collect(), tape)
}

pub fn mesh_sdf(sdf: &Sdf, voxel: f32) -> (Mesh, Field) {
    mesh_sdf_merged(sdf, voxel, 0, 0)
}

/// Meshes of fewer triangles are not merged when building (see
/// `mesh_sdf_merged`): they simplify quickly as they are.
pub const MERGE_MIN_TRIANGLES: usize = 400_000;

/// `mesh_sdf`, with flat stretches of surface made from bigger cells: up to
/// 2^`levels` cells a side merged into one (see `merge_cells`), when the mesh
/// would have `min_triangles` or more. The field keeps the small cells.
pub fn mesh_sdf_merged(sdf: &Sdf, voxel: f32, levels: u32, min_triangles: usize) -> (Mesh, Field) {
    let b = bounds(sdf);
    if b.is_empty() {
        let full = Arc::new(Tape::compile(sdf));
        return (Mesh::default(), Field::new(Vec3::ZERO, voxel, [0; 3], HashMap::new(), full));
    }
    let tape = Arc::new(Tape::compile(sdf));
    // Bounds are exact for exact distance fields, but operations on approximate
    // ones (rounding a non-uniformly scaled shape, twists, displacement) can reach
    // further. A grid corner inside the shape on the grid's outer boundary would
    // cut the surface open there; when that happens, grow the grid and mesh again.
    let mut b = b;
    let mut first_h = None;
    let (grid, blocks, per_block) = loop {
        let grid = Grid::fit(&b, voxel);
        // The cell cap may already have made cells coarser than `voxel`; measure
        // growth from the first grid's cells.
        let h0 = *first_h.get_or_insert(grid.h);
        let n = grid.n;
        let nb = [n[0].div_ceil(BLOCK), n[1].div_ceil(BLOCK), n[2].div_ceil(BLOCK)];
        let (mut blocks, mut inside) = find_blocks(&tape, &grid, [0; 3], nb);
        // Deterministic output order regardless of thread scheduling.
        blocks.sort_unstable_by_key(|(b, _)| (b[2], b[1], b[0]));
        let per_block: Vec<(Vec<Cell>, Vec<Vert>, u8)> = par_map(&blocks, |(bid, t)| process_block(t, *bid, &grid));
        inside |= per_block.iter().fold(0, |m, r| m | r.2);
        if inside == 0 || grid.h > h0 * 64.0 {
            break (grid, blocks, per_block);
        }
        let grow = (b.size() * 0.25).max(Vec3::splat(4.0 * grid.h));
        for axis in 0..3 {
            if inside & (1 << (2 * axis)) != 0 {
                b.min[axis] -= grow[axis];
            }
            if inside & (2 << (2 * axis)) != 0 {
                b.max[axis] += grow[axis];
            }
        }
    };
    let (origin, h) = (grid.origin, grid.h);
    let field = Field::new(origin, h, grid.n, blocks.into_iter().collect(), tape);

    // Global vertex indices.
    let total: usize = per_block.iter().map(|(_, v, _)| v.len()).sum();
    let mut mesh = Mesh::default();
    mesh.positions.reserve(total);
    mesh.normals.reserve(total);
    mesh.colors.reserve(total);
    mesh.materials.reserve(total);
    let mut index: HashMap<[u32; 3], (u32, [u8; 24])> = HashMap::new();
    for (cells, verts, _) in &per_block {
        let base = mesh.positions.len() as u32;
        for v in verts {
            mesh.positions.push(v.pos.into());
            mesh.normals.push(v.normal.into());
            mesh.colors.push(v.color.into());
            mesh.materials.push(v.material);
        }
        for c in cells {
            index.insert(c.cell, (base + c.first, c.edge_vert));
        }
    }

    // One quad per crossing edge, joining the sheets of the 4 cells around it.
    let mut quads: Vec<[u32; 4]> = Vec::new();
    for (cells, _, _) in &per_block {
        for c in cells {
            for axis in 0..3 {
                if c.edges & (1 << axis) == 0 {
                    continue;
                }
                let (u, w) = AROUND[axis];
                let mut q = [0u32; 4];
                let mut ok = true;
                for (slot, (du, dw)) in q.iter_mut().zip([(0usize, 0usize), (1, 0), (1, 1), (0, 1)]) {
                    let mut cell = c.cell;
                    if (cell[u] as usize) < du || (cell[w] as usize) < dw {
                        ok = false;
                        break;
                    }
                    cell[u] -= du as u32;
                    cell[w] -= dw as u32;
                    let local = axis * 8 + ((du << u) | (dw << w));
                    match index.get(&cell) {
                        Some((first, ev)) if ev[local] != NO_VERT => *slot = first + ev[local] as u32,
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    let inside = c.edges & (8 << axis) != 0;
                    quads.push(if inside { q } else { [q[0], q[3], q[2], q[1]] });
                }
            }
        }
    }
    if levels == 0 || quads.len() * 2 < min_triangles {
        mesh.indices.reserve(quads.len() * 6);
        for q in quads {
            let t = split_quad(&mesh.positions, q);
            mesh.indices.extend_from_slice(&t);
        }
    } else {
        // Every cell, with its first vertex's index in the whole mesh.
        let mut cells = Vec::new();
        let mut base = 0u32;
        for (bc, verts, _) in &per_block {
            for c in bc {
                let n = c.edge_vert.iter().filter(|&&v| v != NO_VERT).max().map_or(0, |&m| m + 1);
                cells.push(crate::merge_cells::CellInfo { cell: c.cell, first: base + c.first, verts: n, mask: c.mask });
            }
            base += verts.len() as u32;
        }
        crate::merge_cells::merge(&mut mesh, &cells, &quads, &field, levels);
    }
    crate::repair::make_manifold(&mut mesh);
    mesh.face_materials = mesh.triangle_materials();
    (mesh, field)
}

/// A quad's two triangles.
pub(crate) fn split_quad(positions: &[[f32; 3]], q: [u32; 4]) -> [u32; 6] {
    let p = |i: u32| Vec3::from(positions[i as usize]);
    let (p0, p1, p2, p3) = (p(q[0]), p(q[1]), p(q[2]), p(q[3]));
    // Split along the shorter diagonal, unless that makes a flat triangle (three
    // corners on one sharp edge) and the other diagonal does not.
    let area2 = |a: Vec3, b: Vec3, c: Vec3| (b - a).cross(c - a).length_squared();
    let flat = |a: f32| a <= 1e-24;
    let split02 = [area2(p0, p1, p2), area2(p0, p2, p3)];
    let split13 = [area2(p0, p1, p3), area2(p1, p2, p3)];
    let degenerate02 = split02.iter().any(|&a| flat(a));
    let degenerate13 = split13.iter().any(|&a| flat(a));
    let use02 = if degenerate02 != degenerate13 { !degenerate02 } else { p0.distance_squared(p2) <= p1.distance_squared(p3) };
    if use02 {
        [q[0], q[1], q[2], q[0], q[2], q[3]]
    } else {
        [q[0], q[1], q[3], q[1], q[2], q[3]]
    }
}

fn corner_offset(ci: usize) -> [usize; 3] {
    [ci & 1, (ci >> 1) & 1, (ci >> 2) & 1]
}

/// Groups a cell's crossing edges into separate sheets of surface. On each
/// face, crossing edges are paired up; a face with 4 crossings is ambiguous and
/// is resolved with the asymptotic decider, which depends only on the face's
/// corner values, so both cells sharing the face agree. Each sheet is a closed
/// loop of edges, which keeps the output manifold.
pub(crate) fn cell_sheets(v: &[f32; 8]) -> ([u8; 24], u8) {
    let inside = |c: usize| v[c] < 0.0;
    let crosses = |axis: usize, c: usize| inside(c) != inside(c | (1 << axis));
    let mut parent: [u8; 24] = std::array::from_fn(|i| i as u8);
    fn find(p: &mut [u8; 24], mut x: u8) -> u8 {
        while p[x as usize] != x {
            x = p[x as usize];
        }
        x
    }
    let mut join = |a: usize, b: usize| {
        let (ra, rb) = (find(&mut parent, a as u8), find(&mut parent, b as u8));
        parent[ra as usize] = rb;
    };
    for a in 0..3 {
        let (u, w) = if a == 0 { (1, 2) } else if a == 1 { (0, 2) } else { (0, 1) };
        for side in 0..2 {
            let q = |bu: usize, bw: usize| (side << a) | (bu << u) | (bw << w);
            let (q00, q10, q01, q11) = (q(0, 0), q(1, 0), q(0, 1), q(1, 1));
            // Face edges as local ids, and which corners they touch.
            let e_u0 = u * 8 + q00;
            let e_u1 = u * 8 + q01;
            let e_w0 = w * 8 + q00;
            let e_w1 = w * 8 + q10;
            let list = [(e_u0, crosses(u, q00)), (e_u1, crosses(u, q01)), (e_w0, crosses(w, q00)), (e_w1, crosses(w, q10))];
            let hits: Vec<usize> = list.iter().filter(|(_, c)| *c).map(|(e, _)| *e).collect();
            match hits.len() {
                2 => join(hits[0], hits[1]),
                4 => {
                    let (a00, a10, a01, a11) = (v[q00], v[q10], v[q01], v[q11]);
                    let saddle = (a00 * a11 - a10 * a01) / (a00 + a11 - a10 - a01);
                    if inside(q00) != (saddle < 0.0) {
                        // Cut off q00 and q11.
                        join(e_u0, e_w0);
                        join(e_u1, e_w1);
                    } else {
                        // Cut off q10 and q01.
                        join(e_u0, e_w1);
                        join(e_u1, e_w0);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = [NO_VERT; 24];
    let mut roots: Vec<u8> = Vec::new();
    for axis in 0..3 {
        for c in 0..8 {
            if c & (1 << axis) != 0 || !crosses(axis, c) {
                continue;
            }
            let id = axis * 8 + c;
            let r = find(&mut parent, id as u8);
            let k = match roots.iter().position(|&x| x == r) {
                Some(k) => k,
                None => {
                    roots.push(r);
                    roots.len() - 1
                }
            };
            out[id] = k as u8;
        }
    }
    (out, roots.len() as u8)
}

/// Dual contouring of one block.
/// Returns the block's cells and vertices, and the outer grid faces on which
/// one of its corners is inside the shape.
fn process_block(tape: &Tape, bid: [usize; 3], grid: &Grid) -> (Vec<Cell>, Vec<Vert>, u8) {
    let (origin, h, n) = (grid.origin, grid.h, grid.n);
    let lo = [bid[0] * BLOCK, bid[1] * BLOCK, bid[2] * BLOCK];
    let hi = [(lo[0] + BLOCK).min(n[0]), (lo[1] + BLOCK).min(n[1]), (lo[2] + BLOCK).min(n[2])];
    let mut ev = Evaluator::new(tape);

    // Corner values.
    let c = [hi[0] - lo[0] + 1, hi[1] - lo[1] + 1, hi[2] - lo[2] + 1];
    let at = |x: usize, y: usize, z: usize| x + c[0] * (y + c[1] * z);
    let corner_pos = |x: usize, y: usize, z: usize| {
        origin + Vec3::new((lo[0] + x) as f32, (lo[1] + y) as f32, (lo[2] + z) as f32) * h
    };
    let mut positions = Vec::with_capacity(c[0] * c[1] * c[2]);
    for z in 0..c[2] {
        for y in 0..c[1] {
            for x in 0..c[0] {
                positions.push(corner_pos(x, y, z));
            }
        }
    }
    let mut vals = vec![0f32; positions.len()];
    ev.eval_many(&positions, &mut vals);
    let mut boundary = 0u8;
    if grid.boundary_mask(lo, hi) != 0 {
        for z in 0..c[2] {
            for y in 0..c[1] {
                for x in 0..c[0] {
                    if vals[at(x, y, z)] < 0.0 {
                        boundary |= grid.boundary_mask([lo[0] + x, lo[1] + y, lo[2] + z], [lo[0] + x, lo[1] + y, lo[2] + z]);
                    }
                }
            }
        }
    }

    // Every crossing edge of the corner lattice: where exactly it crosses, and the normal there.
    let mut edge_slot = vec![u32::MAX; vals.len() * 3];
    let (mut pa, mut pb, mut va, mut vb) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for z in 0..c[2] {
        for y in 0..c[1] {
            for x in 0..c[0] {
                let i = at(x, y, z);
                for axis in 0..3 {
                    let [dx, dy, dz] = corner_offset(1 << axis);
                    if x + dx >= c[0] || y + dy >= c[1] || z + dz >= c[2] {
                        continue;
                    }
                    let j = at(x + dx, y + dy, z + dz);
                    if (vals[i] < 0.0) != (vals[j] < 0.0) {
                        edge_slot[i * 3 + axis] = pa.len() as u32;
                        pa.push(positions[i]);
                        pb.push(positions[j]);
                        va.push(vals[i]);
                        vb.push(vals[j]);
                    }
                }
            }
        }
    }
    let ne = pa.len();
    if ne == 0 {
        return (Vec::new(), Vec::new(), boundary);
    }
    // False position: the field is close to linear along an edge, so this converges fast.
    let mut cross = vec![Vec3::ZERO; ne];
    let mut fv = vec![0f32; ne];
    for iter in 0..3 {
        for e in 0..ne {
            let t = (va[e] / (va[e] - vb[e])).clamp(0.0, 1.0);
            cross[e] = pa[e] + (pb[e] - pa[e]) * t;
        }
        if iter == 2 {
            break;
        }
        ev.eval_many(&cross, &mut fv);
        for e in 0..ne {
            if fv[e] == 0.0 {
                pa[e] = cross[e];
                pb[e] = cross[e];
                va[e] = -1.0;
                vb[e] = 1.0;
            } else if (fv[e] < 0.0) == (va[e] < 0.0) {
                pa[e] = cross[e];
                va[e] = fv[e];
            } else {
                pb[e] = cross[e];
                vb[e] = fv[e];
            }
        }
    }
    let eps = h * 0.05;
    let k = [Vec3::new(1.0, -1.0, -1.0), Vec3::new(-1.0, -1.0, 1.0), Vec3::new(-1.0, 1.0, -1.0), Vec3::ONE];
    let probe: Vec<Vec3> = cross.iter().flat_map(|&p| k.map(|o| p + o * eps)).collect();
    let mut pv = vec![0f32; probe.len()];
    ev.eval_many(&probe, &mut pv);
    let normals: Vec<Vec3> = (0..ne)
        .map(|e| (k[0] * pv[e * 4] + k[1] * pv[e * 4 + 1] + k[2] * pv[e * 4 + 2] + k[3] * pv[e * 4 + 3]).normalize_or_zero())
        .collect();

    // One vertex per sheet per cell, placed where the sheet's tangent planes meet.
    let mut cells = Vec::new();
    let mut verts = Vec::new();
    for z in 0..c[2] - 1 {
        for y in 0..c[1] - 1 {
            for x in 0..c[0] - 1 {
                let mut v = [0f32; 8];
                let mut mask = 0u8;
                for (ci, val) in v.iter_mut().enumerate() {
                    let [dx, dy, dz] = corner_offset(ci);
                    *val = vals[at(x + dx, y + dy, z + dz)];
                    if *val < 0.0 {
                        mask |= 1 << ci;
                    }
                }
                if mask == 0 || mask == 0xff {
                    continue;
                }
                let (edge_vert, sheets) = cell_sheets(&v);
                let first = verts.len() as u32;
                let cell_min = corner_pos(x, y, z);
                let cell_max = cell_min + Vec3::splat(h);
                for s in 0..sheets {
                    let mut q = Qef::default();
                    let (mut mass, mut nsum, mut cnt) = (Vec3::ZERO, Vec3::ZERO, 0.0f32);
                    let mut ns = [Vec3::ZERO; 12];
                    let mut ps = [Vec3::ZERO; 12];
                    for (id, &sv) in edge_vert.iter().enumerate() {
                        if sv != s {
                            continue;
                        }
                        let (axis, ci) = (id / 8, id % 8);
                        let [dx, dy, dz] = corner_offset(ci);
                        let e = edge_slot[at(x + dx, y + dy, z + dz) * 3 + axis] as usize;
                        q.add_plane(cross[e], normals[e], 1.0);
                        mass += cross[e];
                        nsum += normals[e];
                        ns[(cnt as usize).min(11)] = normals[e];
                        ps[(cnt as usize).min(11)] = cross[e];
                        cnt += 1.0;
                    }
                    let mass = mass / cnt;
                    // Planes this close to each other only place the point
                    // along the surface when they are two flat faces meeting
                    // at a low ridge (a blade's middle); on a curve they would
                    // only add noise.
                    let k = (cnt as usize).min(12);
                    let mut p = q.solve(mass.as_dvec3(), 0.02).as_vec3().clamp(cell_min, cell_max);
                    if two_flat_faces(&ns[..k], &ps[..k], &mut |p| ev.normal(p, h * 0.01)) {
                        // Kept only when it lies on the surface, as the ridge does.
                        let fine = q.solve(mass.as_dvec3(), 0.002).as_vec3().clamp(cell_min, cell_max);
                        if ev.eval(fine).abs() < h * 0.01 {
                            p = fine;
                        }
                    }
                    let sample = ev.sample(p);
                    let normal = nsum.normalize_or_zero();
                    verts.push(Vert { pos: p, normal, color: sample.c, material: sample.m });
                }
                let mut edges = 0u8;
                for axis in 0..3 {
                    if (v[0] < 0.0) != (v[1 << axis] < 0.0) {
                        edges |= 1 << axis;
                        if v[0] < 0.0 {
                            edges |= 8 << axis;
                        }
                    }
                }
                cells.push(Cell {
                    cell: [(lo[0] + x) as u32, (lo[1] + y) as u32, (lo[2] + z) as u32],
                    first,
                    edge_vert,
                    edges,
                    mask,
                });
            }
        }
    }
    (cells, verts, boundary)
}

/// Whether these surface normals `ns` at points `ps` (from one cell) come from
/// two flat faces meeting at a crease: each falls within half a degree of one
/// of two directions 4 to 16 degrees apart, at least two by each, and the surface between the two
/// groups has one of those directions too (a curve, like a cylinder, would
/// turn through the ones in between, and a rounded edge past them).
fn two_flat_faces(ns: &[Vec3], ps: &[Vec3], normal: &mut dyn FnMut(Vec3) -> Vec3) -> bool {
    let Some(&a) = ns.first() else { return false };
    let Some(&b) = ns.iter().min_by(|x, y| x.dot(a).total_cmp(&y.dot(a))) else { return false };
    // From 16° on, the planes place the point well without help.
    if a.dot(b) > 4f32.to_radians().cos() || a.dot(b) < 16f32.to_radians().cos() {
        return false;
    }
    let near = 0.5f32.to_radians().cos();
    if !ns.iter().all(|n| n.dot(a) >= near || n.dot(b) >= near) {
        return false;
    }
    // Two of each: one odd sample (by a rounded rim, where the sample's
    // probes straddle the edge) is not a face.
    if ns.iter().filter(|n| n.dot(a) >= near).count() < 2 || ns.iter().filter(|n| n.dot(b) >= near).count() < 2 {
        return false;
    }
    let mid = |d: Vec3| {
        let (sum, k) = ns.iter().zip(ps).filter(|(n, _)| n.dot(d) >= near).fold((Vec3::ZERO, 0.0), |(s, k), (_, p)| (s + *p, k + 1.0));
        sum / k
    };
    let (pa, pb) = (mid(a), mid(b));
    // Between the groups each point has one group's direction; just past
    // each group too (a rounded edge would keep turning there).
    [0.3f32, 0.5, 0.7].iter().all(|&t| {
        let n = normal(pa.lerp(pb, t));
        n.dot(a) >= near || n.dot(b) >= near
    }) && normal(pa.lerp(pb, -0.5)).dot(a) >= near
        && normal(pa.lerp(pb, 1.5)).dot(b) >= near
}
