//! Primitive distance functions, shared by the reference tree evaluator and the tape.

use std::sync::Arc;

use glam::{Vec2, Vec3};

use crate::interval::Interval;

/// A primitive. Cheap to clone: polygon data is shared.
#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
    Sphere { r: f32 },
    Box { half: Vec3, round: f32 },
    Cylinder { r: f32, half_h: f32, round: f32 },
    Capsule { a: Vec3, b: Vec3, r: f32 },
    /// Capsule with different end radii: the convex hull of two spheres.
    /// `axis` is the unit direction from `a` to `b`, `h` the distance between them;
    /// `sn`/`cs` are the sine and cosine of the side's slope. Requires `h > |r1 - r2|`.
    RoundCone { a: Vec3, axis: Vec3, h: f32, r1: f32, r2: f32, sn: f32, cs: f32 },
    Cone { r1: f32, r2: f32, half_h: f32 },
    Torus { major: f32, minor: f32 },
    /// Arc of a torus in the XZ plane, symmetric around +Z, with round end caps.
    /// `sc` is (sin, cos) of half the arc angle.
    CappedTorus { major: f32, minor: f32, sc: Vec2 },
    Ellipsoid { radii: Vec3 },
    /// A polygon in the XY plane extruded along Z, `half_d` to each side of z = 0.
    /// `round` rounds the top and bottom rims without growing the shape.
    Extrude { poly: Arc<Polygon>, half_d: f32, round: f32 },
    /// A polygon in the (radius, height) half plane revolved around the Y axis.
    Revolve { poly: Arc<Polygon> },
    /// A flat 2D drawing (lines and filled outlines) in the XY plane, pushed
    /// `half_d` to each side of z = 0, like a stamp.
    Drawing { art: Arc<Drawing>, half_d: f32 },
    /// The side of a plane the normal points to: `off - dot(p, n)`.
    /// Only used inside the tape, to cut shapes (`slice`).
    HalfSpace { n: Vec3, off: f32 },
    /// Triangles grown by a ball of radius `r`: a thin sheet (cloth) `2 r` thick.
    Sheet { sheet: Arc<Sheet> },
    /// A drawing thrown onto the first surface a projector meets (a paint
    /// region only), in the sticker's frame: see `sticker`.
    Sticker { map: Arc<crate::sticker::StickerMap> },
    /// The triangles of a mesh file as a solid (`meshShape`, see `source.rs`).
    Mesh { src: Arc<crate::source::MeshSource> },
}

/// Triangles with a tree of boxes around them, to find the nearest quickly.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    tris: Vec<[Vec3; 3]>,
    /// Each triangle's place in the list it was made from.
    ids: Vec<u32>,
    nodes: Vec<SheetNode>,
    pub r: f32,
    pub min: Vec3,
    pub max: Vec3,
}

/// A box of the tree: a leaf holds triangles `first..first + count`; otherwise its
/// two children are at `first` and `first + 1`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SheetNode {
    lo: Vec3,
    hi: Vec3,
    first: u32,
    count: u32,
}

impl Sheet {
    pub fn new(points: &[Vec3], tris: &[[u32; 3]], r: f32) -> Result<Sheet, String> {
        if points.iter().any(|p| !p.is_finite()) {
            return Err("points must contain finite numbers".into());
        }
        let mut list: Vec<([Vec3; 3], u32)> = Vec::with_capacity(tris.len());
        for t in tris {
            if t.iter().any(|&i| i as usize >= points.len()) {
                return Err(format!("triangle {t:?} names a point past the {} given", points.len()));
            }
            list.push((t.map(|i| points[i as usize]), list.len() as u32));
        }
        if list.is_empty() {
            return Err("a sheet needs at least one triangle".into());
        }
        let mut sheet = Sheet { tris: Vec::new(), ids: Vec::new(), nodes: Vec::new(), r, min: Vec3::ZERO, max: Vec3::ZERO };
        sheet.nodes.push(SheetNode { lo: Vec3::ZERO, hi: Vec3::ZERO, first: 0, count: 0 });
        let n = list.len();
        sheet.split(&mut list, 0, 0, n);
        (sheet.tris, sheet.ids) = list.into_iter().unzip();
        sheet.min = sheet.nodes[0].lo - Vec3::splat(r);
        sheet.max = sheet.nodes[0].hi + Vec3::splat(r);
        Ok(sheet)
    }

    fn split(&mut self, list: &mut [([Vec3; 3], u32)], node: usize, a: usize, b: usize) {
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for (t, _) in &list[a..b] {
            for v in t {
                lo = lo.min(*v);
                hi = hi.max(*v);
            }
        }
        if b - a <= 4 {
            self.nodes[node] = SheetNode { lo, hi, first: a as u32, count: (b - a) as u32 };
            return;
        }
        // Halve along the longest side of the box around the middles.
        let mid = |t: &[Vec3; 3]| (t[0] + t[1] + t[2]) / 3.0;
        let (mut clo, mut chi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for (t, _) in &list[a..b] {
            clo = clo.min(mid(t));
            chi = chi.max(mid(t));
        }
        let ext = chi - clo;
        let axis = if ext.x >= ext.y && ext.x >= ext.z { 0 } else if ext.y >= ext.z { 1 } else { 2 };
        let m = (a + b) / 2;
        list[a..b].select_nth_unstable_by(m - a, |x, y| mid(&x.0)[axis].total_cmp(&mid(&y.0)[axis]));
        let first = self.nodes.len();
        self.nodes.push(SheetNode { lo, hi, first: 0, count: 0 });
        self.nodes.push(SheetNode { lo, hi, first: 0, count: 0 });
        self.nodes[node] = SheetNode { lo, hi, first: first as u32, count: 0 };
        self.split(list, first, a, m);
        self.split(list, first + 1, m, b);
    }

    /// The nearest triangle to `p` (its place in the list given to `new`),
    /// the nearest point on it, that point's weights on its corners, and the corners.
    pub fn nearest_triangle(&self, p: Vec3) -> (u32, Vec3, [f32; 3], [Vec3; 3]) {
        let box_d2 = |n: &SheetNode| (n.lo - p).max(p - n.hi).max(Vec3::ZERO).length_squared();
        let mut best = (f32::INFINITY, 0u32, Vec3::ZERO, [1.0, 0.0, 0.0], self.tris[0]);
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let n = &self.nodes[stack[top] as usize];
            if box_d2(n) >= best.0 {
                continue;
            }
            if n.count > 0 {
                for k in n.first as usize..(n.first + n.count) as usize {
                    let t = &self.tris[k];
                    let (q, w) = closest_on_triangle(p, t[0], t[1], t[2]);
                    let d2 = q.distance_squared(p);
                    if d2 < best.0 {
                        best = (d2, self.ids[k], q, w, *t);
                    }
                }
            } else {
                let (c0, c1) = (n.first as usize, n.first as usize + 1);
                let (near, far) = if box_d2(&self.nodes[c0]) <= box_d2(&self.nodes[c1]) { (c0, c1) } else { (c1, c0) };
                if top + 2 <= stack.len() {
                    stack[top] = far as u32;
                    stack[top + 1] = near as u32;
                    top += 2;
                }
            }
        }
        (best.1, best.2, best.3, best.4)
    }

    /// Distance from `p` to the nearest triangle.
    pub fn nearest(&self, p: Vec3) -> f32 {
        let box_d2 = |n: &SheetNode| (n.lo - p).max(p - n.hi).max(Vec3::ZERO).length_squared();
        let mut best = f32::INFINITY;
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let n = &self.nodes[stack[top] as usize];
            if box_d2(n) >= best {
                continue;
            }
            if n.count > 0 {
                for t in &self.tris[n.first as usize..(n.first + n.count) as usize] {
                    let (q, _) = closest_on_triangle(p, t[0], t[1], t[2]);
                    best = best.min(q.distance_squared(p));
                }
            } else {
                // The nearer child last, so it is looked at first.
                let (c0, c1) = (n.first as usize, n.first as usize + 1);
                let (near, far) = if box_d2(&self.nodes[c0]) <= box_d2(&self.nodes[c1]) { (c0, c1) } else { (c1, c0) };
                if top + 2 <= stack.len() {
                    stack[top] = far as u32;
                    stack[top + 1] = near as u32;
                    top += 2;
                }
            }
        }
        best.sqrt()
    }
}

/// The nearest point of triangle abc to p, and its weights on a, b, c.
pub fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> (Vec3, [f32; 3]) {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, [1.0, 0.0, 0.0]);
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, [0.0, 1.0, 0.0]);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (a + ab * v, [1.0 - v, v, 0.0]);
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, [0.0, 0.0, 1.0]);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (a + ac * w, [1.0 - w, 0.0, w]);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (b + (c - b) * w, [0.0, 1.0 - w, w]);
    }
    let den = 1.0 / (va + vb + vc);
    let (v, w) = (vb * den, vc * den);
    (a + ab * v + ac * w, [1.0 - v - w, v, w])
}

/// One polygon edge, precomputed for the distance loop.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Edge {
    /// Start vertex.
    v: Vec2,
    /// Previous vertex minus this one.
    e: Vec2,
    /// The previous vertex itself. `v + e` can round to a slightly different
    /// point, and then a corner shared by two edges sits at two heights: a
    /// level line through it was counted by neither edge, so a whole row of
    /// points beside the outline read as inside (a 40-corner ellipse's door
    /// slab grew a sheet at the side and lost a piece).
    end: Vec2,
    /// 1 / |e|^2
    inv_ee: f32,
    /// Not part of the surface (a revolve profile's edge along the axis): counts
    /// for inside/outside only.
    hidden: bool,
}

/// A closed, simple 2D polygon with an exact signed distance (negative inside).
#[derive(Clone, Debug, PartialEq)]
pub struct Polygon {
    edges: Box<[Edge]>,
    pub min: Vec2,
    pub max: Vec2,
    /// For an outline of many corners: which edges each cell needs.
    grid: Option<Arc<PolyGrid>>,
}

/// A grid over a polygon (and around it): per cell the edges that can be
/// nearest to a point in it, and those that cross it, so a point tries a few
/// edges, not all (a pond of 300 corners cut into a ground made every point
/// of a leaf's slide onto it pay 300 edges). The same distance as trying all.
struct PolyGrid {
    g0: Vec2,
    cell: f32,
    nx: usize,
    ny: usize,
    /// Per cell: its edges (a range in `items`), a point in it, and whether
    /// that point is inside.
    cells: Vec<(u32, u32, Vec2, bool)>,
    items: Vec<u32>,
    /// Runs of `RUN` edges in order, each with the box round its surface
    /// edges: for points out past the grid (outside the outline), whose
    /// nearest edge is found trying only runs whose box is nearer than the
    /// best so far (a pine's six smooth tiers, each point of one tier out
    /// past the others' grids: every edge of each, ten times the work).
    runs: Vec<(Vec2, Vec2, u32)>,
}

/// Edges per run in `PolyGrid::runs`.
const RUN: usize = 8;

// Made from the edges: says nothing of its own (the edges compare and print).
impl PartialEq for PolyGrid {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl std::fmt::Debug for PolyGrid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("grid")
    }
}

/// Below this many corners, trying every edge is quick enough.
const POLY_GRID_MIN: usize = 32;
/// Most edge-to-cell measures in making a polygon's grid (cells times edges).
const POLY_GRID_WORK: f32 = 3.0e7;

type P64 = (f64, f64);

fn orient(a: P64, b: P64, c: P64) -> i32 {
    let v = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    if v > 0.0 {
        1
    } else if v < 0.0 {
        -1
    } else {
        0
    }
}

/// Whether `c`, known to be on the line through `a` and `b`, lies on the segment.
fn on_segment(a: P64, b: P64, c: P64) -> bool {
    c.0 >= a.0.min(b.0) && c.0 <= a.0.max(b.0) && c.1 >= a.1.min(b.1) && c.1 <= a.1.max(b.1)
}

impl Polygon {
    /// Builds a polygon from its corners (either winding; the last corner connects
    /// back to the first). Repeated consecutive corners are dropped.
    pub fn new(points: &[Vec2]) -> Result<Polygon, String> {
        Self::build(points, false, true)
    }

    /// An outline that may cross itself: only for fills, whose inside comes from
    /// the winding count rather than from this outline alone.
    fn crossing_allowed(points: &[Vec2]) -> Result<Polygon, String> {
        Self::build(points, false, false)
    }

    /// A profile to revolve around the axis x = 0. Edges lying on the axis are not
    /// surface once revolved, so distances ignore them.
    pub fn profile(points: &[Vec2]) -> Result<Polygon, String> {
        Self::build(points, true, true)
    }

    fn build(points: &[Vec2], axis_hidden: bool, check_crossing: bool) -> Result<Polygon, String> {
        if points.iter().any(|p| !p.is_finite()) {
            return Err("points must contain finite numbers".into());
        }
        let mut pts: Vec<Vec2> = Vec::with_capacity(points.len());
        for &p in points {
            if pts.last() != Some(&p) {
                pts.push(p);
            }
        }
        while pts.len() > 1 && pts.first() == pts.last() {
            pts.pop();
        }
        if pts.len() < 3 {
            return Err(format!("a polygon needs at least 3 different points, got {}", pts.len()));
        }
        let (min, max) = pts.iter().fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(a, b), &p| (a.min(p), b.max(p)));
        let n = pts.len();
        let p64 = |i: usize| (pts[i % n].x as f64, pts[i % n].y as f64);
        let area = (0..n)
            .map(|i| {
                let (a, b) = (p64(i), p64(i + 1));
                a.0 * b.1 - b.0 * a.1
            })
            .sum::<f64>()
            * 0.5;
        let extent = (max - min).max_element() as f64;
        if area.abs() <= 1e-9 * extent * extent {
            return Err("the polygon has zero area (are all points on one line?)".into());
        }
        // Self-intersection: compare every pair of edges. Skipped for very large
        // polygons to keep compilation fast.
        if check_crossing && n <= 2000 {
            for i in 0..n {
                for j in i + 1..n {
                    let (a, b, c, d) = (p64(i), p64(i + 1), p64(j), p64(j + 1));
                    let hit = if j == i + 1 || (i == 0 && j == n - 1) {
                        // Neighbors share a corner. They only overlap if one folds back
                        // along the other.
                        let (s, x, y) = if j == i + 1 { (b, a, d) } else { (a, b, c) };
                        orient(s, x, y) == 0 && (x.0 - s.0) * (y.0 - s.0) + (x.1 - s.1) * (y.1 - s.1) > 0.0
                    } else {
                        let (o1, o2, o3, o4) = (orient(a, b, c), orient(a, b, d), orient(c, d, a), orient(c, d, b));
                        (o1 * o2 < 0 && o3 * o4 < 0)
                            || (o1 == 0 && on_segment(a, b, c))
                            || (o2 == 0 && on_segment(a, b, d))
                            || (o3 == 0 && on_segment(c, d, a))
                            || (o4 == 0 && on_segment(c, d, b))
                    };
                    if hit {
                        let at = |k: usize| format!("[{}, {}]", pts[k % n].x, pts[k % n].y);
                        return Err(format!(
                            "the polygon crosses itself (edge from point {i} {} to {} {} meets edge from point {j} {} to {} {}; points counted from 0 as the engine got them: an outline made with curve() has many points for each one written, so go by the coordinates)",
                            at(i),
                            (i + 1) % n,
                            at(i + 1),
                            at(j),
                            (j + 1) % n,
                            at(j + 1)
                        ));
                    }
                }
            }
        }
        let edges = (0..n)
            .map(|i| {
                let (v, prev) = (pts[i], pts[(i + n - 1) % n]);
                let e = prev - v;
                let hidden = axis_hidden && v.x <= 0.0 && prev.x <= 0.0;
                Edge { v, e, end: prev, inv_ee: 1.0 / e.length_squared(), hidden }
            })
            .collect();
        let mut poly = Polygon { edges, min, max, grid: None };
        if n >= POLY_GRID_MIN {
            poly.grid = Some(Arc::new(poly.make_grid()));
        }
        Ok(poly)
    }

    fn make_grid(&self) -> PolyGrid {
        let n = self.edges.len();
        let ext = (self.max - self.min).max_element();
        // Around the outline too, half its size each way: near it is where
        // questions are asked; farther points try every edge.
        let g0 = self.min - Vec2::splat(ext * 0.5);
        let size = self.max - self.min + Vec2::splat(ext);
        // Cells a few edges long: a smooth outline has many short edges, and
        // a cell as wide as a thin wall (a bowl's, from a smooth revolve) held
        // both its sides' edges, dozens a point (three times as slow as the
        // same bowl from a few hand-placed points). Not so many cells that
        // making them (every edge for every cell) costs much.
        let mut lens: Vec<f32> = self.edges.iter().filter(|e| !e.hidden).map(|e| e.e.length()).collect();
        let half_way = lens.len() / 2;
        let mid = if lens.is_empty() { ext } else { *lens.select_nth_unstable_by(half_way, f32::total_cmp).1 };
        let by_edges = size.max_element() / (mid * 1.5).max(ext * 1e-3);
        let most = (POLY_GRID_WORK / n as f32).sqrt().min(256.0);
        let k = ((n as f32).sqrt() * 2.0).max(by_edges.min(most)).ceil().clamp(8.0, 256.0);
        let cell = size.max_element() / k;
        let (nx, ny) = (((size.x / cell).ceil() as usize).max(1), ((size.y / cell).ceil() as usize).max(1));
        let half = cell * std::f32::consts::FRAC_1_SQRT_2;
        let mut cells = Vec::with_capacity(nx * ny);
        let mut items = Vec::new();
        // Edges in runs, each with the box round its surface edges (for the
        // nearest) and round all its edges (for those near a cell): a cell
        // looks only into runs near it, not at every edge (a pine's twelve
        // smooth outlines of 170 corners took 0.8 s to make, each pine).
        let run_box = |i: usize, surface: bool| {
            self.edges[i..(i + RUN).min(n)]
                .iter()
                .filter(|e| !surface || !e.hidden)
                .fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(lo, hi), e| (lo.min(e.v.min(e.end)), hi.max(e.v.max(e.end))))
        };
        let all_runs: Vec<(Vec2, Vec2, usize)> = (0..n).step_by(RUN).map(|i| {
            let (lo, hi) = run_box(i, false);
            (lo, hi, i)
        }).collect();
        let runs: Vec<(Vec2, Vec2, u32)> = (0..n)
            .step_by(RUN)
            .filter_map(|i| {
                let (lo, hi) = run_box(i, true);
                (lo.x <= hi.x).then_some((lo, hi, i as u32))
            })
            .collect();
        let gap = |lo: Vec2, hi: Vec2, p: Vec2| (lo - p).max(p - hi).max(Vec2::ZERO).length();
        let mut row_edges: Vec<usize> = Vec::new();
        for y in 0..ny {
            // The edges reaching into this row's height: the only ones a
            // point in it can cross on its way out to the left.
            let (ylo, yhi) = (g0.y + y as f32 * cell, g0.y + (y + 1) as f32 * cell);
            row_edges.clear();
            row_edges.extend((0..n).filter(|&i| {
                let e = &self.edges[i];
                e.v.y.min(e.end.y) <= yhi && e.v.y.max(e.end.y) >= ylo
            }));
            for x in 0..nx {
                let c = g0 + (Vec2::new(x as f32, y as f32) + 0.5) * cell;
                let mut near2 = f32::INFINITY;
                for &(lo, hi, i) in &runs {
                    let g = gap(lo, hi, c);
                    if g * g > near2 {
                        continue;
                    }
                    for e in self.edges[i as usize..(i as usize + RUN).min(n)].iter().filter(|e| !e.hidden) {
                        near2 = near2.min(e.dist2(c));
                    }
                }
                let near = near2.sqrt();
                // The nearest edge to any point in the cell is within `near +
                // half` of it, so within `near + 2 half` of the middle; every
                // edge that meets the cell is within `half` of the middle.
                let reach = (near + 2.0 * half + cell * 1e-3).max(half * 1.001);
                let start = items.len() as u32;
                for &(lo, hi, i) in &all_runs {
                    if gap(lo, hi, c) > reach * 1.001 + cell * 1e-3 {
                        continue;
                    }
                    for (j, e) in self.edges[i..(i + RUN).min(n)].iter().enumerate() {
                        let di = e.dist2(c).sqrt();
                        if di <= near + 2.0 * half + cell * 1e-3 || di <= half * 1.001 {
                            items.push((i + j) as u32);
                        }
                    }
                }
                // A point in the cell clear of every edge, inside or out
                // (only edges meeting the cell can be that near it).
                let mine = &items[start as usize..];
                let at = [Vec2::ZERO, Vec2::new(0.13, 0.29), Vec2::new(-0.31, 0.17), Vec2::new(0.23, -0.37)]
                    .iter()
                    .map(|o| c + *o * cell)
                    .find(|&q| mine.iter().all(|&i| self.edges[i as usize].dist2(q) > (cell * 1e-3) * (cell * 1e-3)))
                    .unwrap_or(c);
                cells.push((start, items.len() as u32 - start, at, self.inside_among(at, &row_edges)));
            }
        }
        PolyGrid { g0, cell, nx, ny, cells, items, runs }
    }

    /// Its corners in order (None for a revolve's profile, whose edges on the
    /// axis are not surface).
    pub fn corners(&self) -> Option<Vec<Vec2>> {
        (!self.edges.iter().any(|e| e.hidden)).then(|| self.edges.iter().map(|e| e.v).collect())
    }

    /// Exact signed distance (Inigo Quilez's sdPolygon: the nearest edge for the
    /// size, a crossing count for the sign, so either winding works).
    #[inline]
    pub fn dist(&self, p: Vec2) -> f32 {
        if let Some(g) = &self.grid {
            let q = (p - g.g0) / g.cell;
            if q.x >= 0.0 && q.y >= 0.0 && q.x < g.nx as f32 && q.y < g.ny as f32 {
                let (start, len, at, inside) = g.cells[q.y as usize * g.nx + q.x as usize];
                let (mut d2, mut on_hidden) = (f32::INFINITY, f32::INFINITY);
                let mut inside = inside;
                for &i in &g.items[start as usize..(start + len) as usize] {
                    let ed = &self.edges[i as usize];
                    if ed.hidden {
                        on_hidden = on_hidden.min(ed.dist2(p));
                    } else {
                        d2 = d2.min(ed.dist2(p));
                    }
                    if crossing(at, p, ed.v, ed.end) != 0 {
                        inside = !inside;
                    }
                }
                // On a hidden edge (a revolve's axis) the side is a convention,
                // and the distance is not small: decide it as trying all does.
                if on_hidden > (g.cell * 1e-4) * (g.cell * 1e-4) {
                    return if inside { -d2.sqrt() } else { d2.sqrt() };
                }
            } else if p.is_finite() {
                // Out past the grid, so outside the outline's box: outside it,
                // as far as its nearest surface edge.
                let mut d2 = f32::INFINITY;
                for &(lo, hi, i) in &g.runs {
                    let gap = (lo - p).max(p - hi).max(Vec2::ZERO);
                    if gap.length_squared() >= d2 {
                        continue;
                    }
                    let i = i as usize;
                    for ed in &self.edges[i..(i + RUN).min(self.edges.len())] {
                        if !ed.hidden {
                            d2 = d2.min(ed.dist2(p));
                        }
                    }
                }
                return d2.sqrt();
            }
        }
        self.dist_all(p)
    }

    /// Whether `p` is inside, counting crossings as `dist_all` does but only
    /// over the edges given (those reaching to `p`'s height: no other edge
    /// can count).
    fn inside_among(&self, p: Vec2, edges: &[usize]) -> bool {
        let mut inside = false;
        for &i in edges {
            let ed = &self.edges[i];
            let w = p - ed.v;
            let c0 = p.y >= ed.v.y;
            let c1 = p.y < ed.end.y;
            let c2 = ed.e.x * w.y > ed.e.y * w.x;
            if (c0 && c1 && c2) || (!c0 && !c1 && !c2) {
                inside = !inside;
            }
        }
        inside
    }

    /// The same, trying every edge.
    fn dist_all(&self, p: Vec2) -> f32 {
        let mut d2 = f32::INFINITY;
        let mut inside = false;
        for ed in self.edges.iter() {
            let w = p - ed.v;
            if !ed.hidden {
                let b = w - ed.e * (w.dot(ed.e) * ed.inv_ee).clamp(0.0, 1.0);
                d2 = d2.min(b.length_squared());
            }
            let c0 = p.y >= ed.v.y;
            let c1 = p.y < ed.end.y;
            let c2 = ed.e.x * w.y > ed.e.y * w.x;
            if (c0 && c1 && c2) || (!c0 && !c1 && !c2) {
                inside = !inside;
            }
        }
        if inside {
            -d2.sqrt()
        } else {
            d2.sqrt()
        }
    }

    /// Its corners in order, edges on a revolve's axis too.
    pub fn points(&self) -> Vec<Vec2> {
        self.edges.iter().map(|e| e.v).collect()
    }

    /// Number of corners.
    pub fn len(&self) -> usize {
        self.edges.len()
    }

    pub fn is_empty(&self) -> bool {
        self.edges.is_empty()
    }
}

impl Prim {
    /// A round cone from `a` (radius `r1`) to `b` (radius `r2`). When one end sphere
    /// contains the other, it is just the bigger sphere.
    pub fn round_cone(a: Vec3, b: Vec3, r1: f32, r2: f32) -> Prim {
        if r1 == r2 {
            return Prim::Capsule { a, b, r: r1 };
        }
        let h = a.distance(b);
        if h <= (r1 - r2).abs() * (1.0 + 1e-5) {
            let (c, r) = if r1 >= r2 { (a, r1) } else { (b, r2) };
            return Prim::Capsule { a: c, b: c, r };
        }
        let sn = (r1 - r2) / h;
        Prim::RoundCone { a, axis: (b - a) / h, h, r1, r2, sn, cs: (1.0 - sn * sn).sqrt() }
    }

    /// An arc of a torus; `arc_deg` >= 360 gives the full torus.
    pub fn capped_torus(major: f32, minor: f32, arc_deg: f32) -> Prim {
        if arc_deg >= 360.0 {
            return Prim::Torus { major, minor };
        }
        let (s, c) = (arc_deg.to_radians() * 0.5).sin_cos();
        Prim::CappedTorus { major, minor, sc: Vec2::new(s, c) }
    }

    #[inline]
    pub fn dist(&self, p: Vec3) -> f32 {
        match *self {
            Prim::Sphere { r } => p.length() - r,
            Prim::Box { half, round } => {
                let q = p.abs() - (half - Vec3::splat(round));
                q.max(Vec3::ZERO).length() + q.max_element().min(0.0) - round
            }
            Prim::Cylinder { r, half_h, round } => {
                let d = Vec2::new(Vec2::new(p.x, p.z).length() - r + round, p.y.abs() - half_h + round);
                d.x.max(d.y).min(0.0) + d.max(Vec2::ZERO).length() - round
            }
            Prim::Capsule { a, b, r } => {
                let pa = p - a;
                let ba = b - a;
                let h = (pa.dot(ba) / ba.dot(ba).max(1e-12)).clamp(0.0, 1.0);
                (pa - ba * h).length() - r
            }
            Prim::RoundCone { a, axis, h, r1, r2, sn, cs } => {
                // Inigo Quilez's round cone, in the 2D frame (distance from the
                // axis, position along it).
                let pa = p - a;
                let y = pa.dot(axis);
                let q = Vec2::new((pa - axis * y).length(), y);
                let k = q.dot(Vec2::new(-sn, cs));
                if k < 0.0 {
                    q.length() - r1
                } else if k > cs * h {
                    (q - Vec2::new(0.0, h)).length() - r2
                } else {
                    q.dot(Vec2::new(cs, sn)) - r1
                }
            }
            Prim::Cone { r1, r2, half_h } => {
                let q = Vec2::new(Vec2::new(p.x, p.z).length(), p.y);
                let k1 = Vec2::new(r2, half_h);
                let k2 = Vec2::new(r2 - r1, 2.0 * half_h);
                let ca = Vec2::new(q.x - q.x.min(if q.y < 0.0 { r1 } else { r2 }), q.y.abs() - half_h);
                let cb = q - k1 + k2 * ((k1 - q).dot(k2) / k2.dot(k2)).clamp(0.0, 1.0);
                let sign = if cb.x < 0.0 && ca.y < 0.0 { -1.0 } else { 1.0 };
                sign * ca.dot(ca).min(cb.dot(cb)).sqrt()
            }
            Prim::Torus { major, minor } => Vec2::new(Vec2::new(p.x, p.z).length() - major, p.y).length() - minor,
            Prim::CappedTorus { major, minor, sc } => {
                // Inigo Quilez's capped torus, turned to lie in XZ around +Z.
                let q = Vec2::new(p.x.abs(), p.z);
                let k = if sc.y * q.x > sc.x * q.y { q.dot(sc) } else { q.length() };
                (p.length_squared() + major * major - 2.0 * major * k).max(0.0).sqrt() - minor
            }
            Prim::Extrude { ref poly, half_d, round } => {
                let w = Vec2::new(poly.dist(Vec2::new(p.x, p.y)) + round, p.z.abs() - half_d + round);
                w.x.max(w.y).min(0.0) + w.max(Vec2::ZERO).length() - round
            }
            Prim::Revolve { ref poly } => poly.dist(Vec2::new(Vec2::new(p.x, p.z).length(), p.y)),
            Prim::Drawing { ref art, half_d } => {
                let w = Vec2::new(art.dist(Vec2::new(p.x, p.y)), p.z.abs() - half_d);
                w.x.max(w.y).min(0.0) + w.max(Vec2::ZERO).length()
            }
            Prim::HalfSpace { n, off } => off - p.dot(n),
            Prim::Sheet { ref sheet } => sheet.nearest(p) - sheet.r,
            Prim::Mesh { ref src } => src.dist(p),
            Prim::Sticker { ref map } => map.dist(p),
            Prim::Ellipsoid { radii } => {
                let k0 = (p / radii).length();
                let k1 = (p / (radii * radii)).length();
                if k1 < 1e-12 { -radii.min_element() } else { k0 * (k0 - 1.0) / k1 }
            }
        }
    }

    /// Conservative range of `dist` over a box of points.
    pub fn interval(&self, b: [Interval; 3]) -> Interval {
        if b.iter().any(|i| !i.is_finite()) {
            return Interval::EVERYTHING;
        }
        match *self {
            Prim::Mesh { ref src } => src.interval(b),
            // Not an exact distance: where the drawing, the surface seen and its
            // slope meet, the field can change a little faster than 1 per meter.
            Prim::Sticker { ref map } => {
                let c = Vec3::new(b[0].mid(), b[1].mid(), b[2].mid());
                let r = Vec3::new(b[0].radius(), b[1].radius(), b[2].radius()).length() * 2.0;
                let d = map.dist(c);
                Interval::new(d - r, d + r)
            }
            // A non-exact field: bound its formula with interval arithmetic.
            Prim::Ellipsoid { radii } => {
                let q = [b[0].scale(1.0 / radii.x), b[1].scale(1.0 / radii.y), b[2].scale(1.0 / radii.z)];
                let w = [
                    b[0].scale(1.0 / (radii.x * radii.x)),
                    b[1].scale(1.0 / (radii.y * radii.y)),
                    b[2].scale(1.0 / (radii.z * radii.z)),
                ];
                let k0 = (q[0].sqr() + q[1].sqr() + q[2].sqr()).sqrt();
                let k1 = (w[0].sqr() + w[1].sqr() + w[2].sqr()).sqrt();
                // k0 / k1 lies between the smallest and largest radius, so the
                // value is (k0 - 1) times something in that range. Tight even
                // where dividing the ranges is loose (k0 and k1 move together).
                let (rmin, rmax) = (radii.min_element(), radii.max_element());
                let at = |k: f32, lo: bool| (k - 1.0) * if (k >= 1.0) == lo { rmin } else { rmax };
                let e = rmax * 1e-5;
                let by_k0 = Interval::new(at(k0.lo, true) - e, at(k0.hi, false) + e);
                if k1.lo < 1e-12 {
                    // The box contains the center, where the formula switches branch.
                    return by_k0;
                }
                let f = (k0 * (k0 - Interval::point(1.0))).div(k1);
                Interval::new(f.lo.max(by_k0.lo), f.hi.min(by_k0.hi).max(f.lo.max(by_k0.lo)))
            }
            // Exact distance fields change by at most 1 per unit of distance,
            // so the value at the box center +- the half diagonal bounds the whole box.
            // Boxes, cylinders and spheres also run their formula on the ranges: much
            // tighter on thin boxes of points (two flat faces close together), and
            // the two bounds together are tighter than either.
            _ => {
                let c = Vec3::new(b[0].mid(), b[1].mid(), b[2].mid());
                let r = Vec3::new(b[0].radius(), b[1].radius(), b[2].radius()).length();
                let d = self.dist(c);
                let lip = Interval::new(d - r, d + r);
                let exact = match *self {
                    Prim::Sphere { r } => Some((b[0].sqr() + b[1].sqr() + b[2].sqr()).sqrt().shift(-r)),
                    Prim::Box { half, round } => Some(box_interval(b, Vec3::ZERO, half - Vec3::splat(round)).shift(-round)),
                    Prim::Cylinder { r, half_h, round } => {
                        let z = Interval::point(0.0);
                        let dx = (b[0].sqr() + b[2].sqr()).sqrt().shift(round - r);
                        let dy = b[1].abs().shift(round - half_h);
                        Some(dx.max(dy).min(z) + (dx.max(z).sqr() + dy.max(z).sqr()).sqrt() - Interval::point(round))
                    }
                    // A flat shape pushed out along z: its flat distance changes no
                    // faster than across the box's xy side, and the way along z is
                    // exact. The two join by a formula that grows with each, so
                    // their ends give its ends. (Between two flat faces close
                    // together the boxes are thin wide slabs: from the whole box's
                    // size alone a leaf above a pond's floor took seconds per gap.)
                    Prim::Extrude { ref poly, half_d, round } => Some(flat_pushed(b, |q| poly.dist(q), half_d, round)),
                    Prim::Drawing { ref art, half_d } => Some(flat_pushed(b, |q| art.dist(q), half_d, 0.0)),
                    _ => None,
                };
                let lip = match exact {
                    Some(e) if e.lo <= lip.hi && lip.lo <= e.hi => Interval::new(e.lo.max(lip.lo), e.hi.min(lip.hi)),
                    _ => lip,
                };
                // An exact distance is never less than the distance to a box around
                // the shape (outside: the box is nearer; inside: deeper in the box).
                // Tight where the shape is flat against its box: a cone's base, the
                // ends of a revolved or extruded profile.
                let boxed = matches!(
                    *self,
                    Prim::Cone { .. } | Prim::Capsule { .. } | Prim::RoundCone { .. } | Prim::Torus { .. } | Prim::CappedTorus { .. } | Prim::Revolve { .. } | Prim::Sheet { .. }
                ) || matches!(*self, Prim::Extrude { .. });
                // A drawing's distance is capped at `pad`, so near its box it can
                // be a little less than the distance to the box, but never less
                // than the smaller of the two (the field is monotone in the flat
                // distance, and a box is the same formula over a rectangle).
                let cap = match *self {
                    Prim::Drawing { ref art, .. } => Some(art.pad),
                    _ => None,
                };
                if boxed || cap.is_some() {
                    let bb = crate::bounds::prim_bounds(self);
                    let floor = box_interval(b, bb.center(), bb.size() * 0.5).lo.min(cap.unwrap_or(f32::INFINITY));
                    if floor <= lip.hi {
                        return Interval::new(lip.lo.max(floor), lip.hi);
                    }
                }
                lip
            }
        }
    }
}

/// The range of an extruded shape's field (see `Prim::dist`) over a box of
/// points, from its flat distance `flat` (which changes no faster than 1 per
/// meter) and the exact way along z.
fn flat_pushed(b: [Interval; 3], flat: impl Fn(Vec2) -> f32, half_d: f32, round: f32) -> Interval {
    let c = Vec2::new(b[0].mid(), b[1].mid());
    let r = Vec2::new(b[0].radius(), b[1].radius()).length();
    let d = flat(c);
    let z = b[2].abs();
    let join = |x: f32, y: f32| {
        let w = Vec2::new(x + round, y + round);
        w.x.max(w.y).min(0.0) + w.max(Vec2::ZERO).length() - round
    };
    Interval::new(join(d - r, z.lo - half_d), join(d + r, z.hi - half_d))
}

/// The exact range of a box's distance field (box centered at `c`, half size
/// `half`) over a box of points.
fn box_interval(b: [Interval; 3], c: Vec3, half: Vec3) -> Interval {
    let q = [b[0].shift(-c.x).abs().shift(-half.x), b[1].shift(-c.y).abs().shift(-half.y), b[2].shift(-c.z).abs().shift(-half.z)];
    let z = Interval::point(0.0);
    let out = (q[0].max(z).sqr() + q[1].max(z).sqr() + q[2].max(z).sqr()).sqrt();
    out + q[0].max(q[1]).max(q[2]).min(z)
}

/// One straight piece of a drawn line: a 2D capsule whose radius goes from `r1`
/// at `a` to `r2` at the other end (Inigo Quilez's round cone, in 2D).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seg {
    a: Vec2,
    axis: Vec2,
    h: f32,
    r1: f32,
    r2: f32,
    sn: f32,
    cs: f32,
}

impl Seg {
    fn new(a: Vec2, b: Vec2, r1: f32, r2: f32) -> Seg {
        let h = a.distance(b);
        if h <= (r1 - r2).abs() * (1.0 + 1e-5) || h < 1e-9 {
            // One end's circle holds the other: just that circle.
            let (c, r) = if r1 >= r2 { (a, r1) } else { (b, r2) };
            return Seg { a: c, axis: Vec2::X, h: 0.0, r1: r, r2: r, sn: 0.0, cs: 1.0 };
        }
        let sn = (r1 - r2) / h;
        Seg { a, axis: (b - a) / h, h, r1, r2, sn, cs: (1.0 - sn * sn).sqrt() }
    }

    #[inline]
    fn dist(&self, p: Vec2) -> f32 {
        let pa = p - self.a;
        let y = pa.dot(self.axis);
        let q = Vec2::new(pa.perp_dot(self.axis).abs(), y);
        let k = q.dot(Vec2::new(-self.sn, self.cs));
        if k < 0.0 {
            q.length() - self.r1
        } else if k > self.cs * self.h {
            (q - Vec2::new(0.0, self.h)).length() - self.r2
        } else {
            q.dot(Vec2::new(self.cs, self.sn)) - self.r1
        }
    }

    fn bbox(&self) -> (Vec2, Vec2) {
        let b = self.a + self.axis * self.h;
        ((self.a - self.r1).min(b - self.r2), (self.a + self.r1).max(b + self.r2))
    }
}

/// A flat drawing: lines (each a run of points with a radius at every point)
/// and filled outlines. Its distance is exact up to `pad` and never more than
/// `pad` (plus the way to its padded box outside it; inside a filled outline,
/// never below `-pad`): a grid of cells, each listing only the pieces that can
/// be nearest inside it, keeps it fast with thousands of pieces. A filled
/// outline counts edge by edge, so a cell near a long outline (a gear's
/// hundreds of teeth) tries only the few edges close to it.
#[derive(Debug, PartialEq)]
pub struct Drawing {
    segs: Vec<Seg>,
    fills: Vec<Fill>,
    /// Every filled outline's edges in one list.
    edges: Vec<Edge>,
    /// The drawing's own box (pieces included, no padding).
    pub min: Vec2,
    pub max: Vec2,
    pad: f32,
    /// The grid: corner, cell size, cells across and up.
    g0: Vec2,
    cell: f32,
    nx: usize,
    ny: usize,
    cells: Vec<Cell>,
    /// Segment indices and edge indices, in the ranges cells and blocks give.
    items: Vec<u32>,
    blocks: Vec<Block>,
}

#[derive(Debug, PartialEq)]
struct Cell {
    /// Line segments that can be nearest here: a range in `items`.
    segs: (u32, u32),
    /// Filled outlines that matter here: a range in `blocks`.
    blocks: (u32, u32),
    /// A point in the cell whose inside or outside is known for every block:
    /// from it, counting the edges crossed on the way tells any other point's.
    at: Vec2,
}

/// A filled area: one or more closed outlines (a letter "O" is two). A point
/// is inside where the outlines wind around it a nonzero number of times (as
/// fonts are drawn): an inner outline running the other way is a hole, and
/// outlines that overlap simply join.
#[derive(Debug, PartialEq)]
struct Fill {
    contours: Vec<Polygon>,
    min: Vec2,
    max: Vec2,
}

impl Fill {
    fn new(contours: &[Vec<Vec2>]) -> Result<Fill, String> {
        if contours.is_empty() {
            return Err("has no outlines".into());
        }
        let contours = contours
            .iter()
            .enumerate()
            .map(|(i, c)| Polygon::crossing_allowed(c).map_err(|e| if contours.len() > 1 { format!("outline {i}: {e}") } else { e }))
            .collect::<Result<Vec<_>, _>>()?;
        let (min, max) = contours.iter().fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(a, b), c| (a.min(c.min), b.max(c.max)));
        Ok(Fill { contours, min, max })
    }

    fn edges(&self) -> impl Iterator<Item = &Edge> {
        self.contours.iter().flat_map(|c| c.edges.iter())
    }

    /// Exact signed distance: to the nearest edge, negative inside.
    fn dist(&self, p: Vec2) -> f32 {
        let d = self.edges().map(|e| e.dist2(p)).fold(f32::INFINITY, f32::min).sqrt();
        if winding(self.edges(), p) != 0 {
            -d
        } else {
            d
        }
    }
}

/// How many times the edges wind around `p` (each edge running from `v` to
/// `v + e`; counterclockwise around it counts +1).
fn winding<'a>(edges: impl Iterator<Item = &'a Edge>, p: Vec2) -> i32 {
    let mut w = 0;
    for ed in edges {
        let (a, b) = (ed.v, ed.end);
        let left = (b - a).perp_dot(p - a);
        if a.y <= p.y {
            if b.y > p.y && left > 0.0 {
                w += 1;
            }
        } else if b.y <= p.y && left < 0.0 {
            w -= 1;
        }
    }
    w
}

/// One filled area in one cell.
#[derive(Debug, PartialEq)]
struct Block {
    /// How many times its outlines wind around the cell's `at` point.
    winding: i32,
    /// The outline's edges near the cell (every one touching it among them):
    /// a range in `items`.
    edges: (u32, u32),
}

/// How the winding count changes going from `r` to `p` across the edge from
/// `a` to `b`: +1 coming to its left side, -1 to its right, 0 not crossing.
/// A corner exactly on the line through `r` and `p` counts on one fixed side,
/// so two edges meeting there are never both counted or both missed.
#[inline]
fn crossing(r: Vec2, p: Vec2, a: Vec2, b: Vec2) -> i32 {
    let rp = p - r;
    let side = |q: Vec2| rp.perp_dot(q - r) >= 0.0;
    if side(a) == side(b) {
        return 0;
    }
    let ab = b - a;
    let p_left = ab.perp_dot(p - a) >= 0.0;
    if (ab.perp_dot(r - a) >= 0.0) == p_left {
        0
    } else if p_left {
        1
    } else {
        -1
    }
}

impl Edge {
    #[inline]
    fn dist2(&self, p: Vec2) -> f32 {
        let w = p - self.v;
        (w - self.e * (w.dot(self.e) * self.inv_ee).clamp(0.0, 1.0)).length_squared()
    }

    fn bbox(&self) -> (Vec2, Vec2) {
        (self.v.min(self.end), self.v.max(self.end))
    }
}

impl Drawing {
    /// The width of its thinnest line (the average of a tapered piece's two
    /// ends), or None when it has no lines (only filled outlines).
    pub fn thinnest_line(&self) -> Option<f32> {
        self.segs.iter().map(|s| s.r1 + s.r2).min_by(f32::total_cmp)
    }

    /// `lines`: runs of [x, y, radius] points (one point is a dot). `fills`:
    /// filled areas, each one or more closed outlines (holes run the other way).
    pub fn new(lines: &[Vec<[f32; 3]>], fills: &[Vec<Vec<Vec2>>]) -> Result<Drawing, String> {
        let mut segs = Vec::new();
        for (li, l) in lines.iter().enumerate() {
            if l.is_empty() {
                return Err(format!("line {li} has no points"));
            }
            if l.iter().flatten().any(|v| !v.is_finite()) {
                return Err(format!("line {li}: points must be finite numbers"));
            }
            if let Some(p) = l.iter().find(|p| p[2] < 0.0) {
                return Err(format!("line {li}: radius {} < 0", p[2]));
            }
            let v = |p: &[f32; 3]| Vec2::new(p[0], p[1]);
            if l.len() == 1 {
                segs.push(Seg::new(v(&l[0]), v(&l[0]), l[0][2], l[0][2]));
            }
            for w in l.windows(2) {
                segs.push(Seg::new(v(&w[0]), v(&w[1]), w[0][2], w[1][2]));
            }
        }
        let fills = fills.iter().enumerate().map(|(i, f)| Fill::new(f).map_err(|e| format!("fill {i}: {e}"))).collect::<Result<Vec<_>, _>>()?;
        if segs.is_empty() && fills.is_empty() {
            return Err("the drawing is empty".into());
        }
        let mut edges = Vec::new();
        let mut edge_fill = Vec::new();
        for (fi, f) in fills.iter().enumerate() {
            let before = edges.len();
            edges.extend(f.edges().copied());
            edge_fill.extend(std::iter::repeat_n(fi as u32, edges.len() - before));
        }
        let seg_boxes: Vec<(Vec2, Vec2)> = segs.iter().map(|s| s.bbox()).collect();
        let edge_boxes: Vec<(Vec2, Vec2)> = edges.iter().map(Edge::bbox).collect();
        let (min, max) = seg_boxes
            .iter()
            .copied()
            .chain(fills.iter().map(|f| (f.min, f.max)))
            .fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(a, b), (lo, hi)| (a.min(lo), b.max(hi)));
        let ext = (max - min).max_element().max(1e-6);
        let max_r = segs.iter().map(|s| s.r1.max(s.r2)).fold(0.0f32, f32::max);
        let pad = (ext * 0.15).max(max_r * 6.0);
        let g0 = min - pad;
        let size = max - min + 2.0 * pad;
        // About four cells per piece, at most 256 x 256.
        let target = ((seg_boxes.len() + edge_boxes.len()) * 4).clamp(16, 65536) as f32;
        let cell = (size.x * size.y / target).sqrt().max(size.max_element() / 256.0);
        let nx = ((size.x / cell).ceil() as usize).max(1);
        let ny = ((size.y / cell).ceil() as usize).max(1);
        // Candidates: pieces whose box comes within `pad` of the cell.
        let spread = |boxes: &[(Vec2, Vec2)]| {
            let mut cand: Vec<Vec<u32>> = vec![Vec::new(); nx * ny];
            for (i, (lo, hi)) in boxes.iter().enumerate() {
                let c0 = ((*lo - pad - g0) / cell).floor().max(Vec2::ZERO);
                let c1 = ((*hi + pad - g0) / cell).floor();
                for y in c0.y as usize..=(c1.y.max(0.0) as usize).min(ny - 1) {
                    for x in c0.x as usize..=(c1.x.max(0.0) as usize).min(nx - 1) {
                        cand[y * nx + x].push(i as u32);
                    }
                }
            }
            cand
        };
        let seg_cand = spread(&seg_boxes);
        let edge_cand = spread(&edge_boxes);
        let fill_cand = spread(&fills.iter().map(|f| (f.min, f.max)).collect::<Vec<_>>());
        let mut d = Drawing { segs, fills, edges, min, max, pad, g0, cell, nx, ny, cells: Vec::new(), items: Vec::new(), blocks: Vec::new() };
        let hd = cell * std::f32::consts::FRAC_1_SQRT_2;
        let gap = |(blo, bhi): (Vec2, Vec2), lo: Vec2| (blo - (lo + cell)).max(lo - bhi).max(Vec2::ZERO).length();
        // Lowest a piece can be in the cell: by its distance at the center, or by
        // the gap to its box when the cell is outside the box (inside a filled
        // outline the distance is below zero, so no gap counts).
        let lowest = |at_c: f32, gap: f32| if gap > 0.0 { (at_c - hd).max(gap) } else { at_c - hd };
        let mut seg_near = Vec::new();
        let mut fill_near = Vec::new();
        let mut edge_near = Vec::new();
        for y in 0..ny {
            for x in 0..nx {
                let k = y * nx + x;
                let lo = g0 + Vec2::new(x as f32, y as f32) * cell;
                let c = lo + cell * 0.5;
                seg_near.clear();
                seg_near.extend(seg_cand[k].iter().map(|&i| (i, d.segs[i as usize].dist(c), gap(seg_boxes[i as usize], lo))));
                fill_near.clear();
                fill_near.extend(fill_cand[k].iter().map(|&i| {
                    let f = &d.fills[i as usize];
                    (i, f.dist(c), gap((f.min, f.max), lo))
                }));
                // Somewhere in the cell the drawing is at most this far: a piece
                // that is always farther can never be the nearest.
                let upper = seg_near.iter().chain(fill_near.iter()).map(|n| n.1 + hd).fold(pad, f32::min);
                let seg_start = d.items.len() as u32;
                d.items.extend(seg_near.iter().filter(|n| lowest(n.1, n.2) <= upper).map(|n| n.0));
                let seg_len = d.items.len() as u32 - seg_start;
                fill_near.retain(|n| lowest(n.1, n.2) <= upper);
                // The point the insides are known at: the center, unless it lies
                // (nearly) on an outline, where inside and outside are unsure.
                let ok = |r: Vec2| fill_near.iter().all(|n| d.fills[n.0 as usize].dist(r).abs() > cell * 1e-3);
                let at = [Vec2::ZERO, Vec2::new(0.137, 0.291), Vec2::new(-0.311, 0.173), Vec2::new(0.227, -0.389)]
                    .map(|o| c + o * cell)
                    .into_iter()
                    .find(|&r| ok(r))
                    .unwrap_or(c);
                let block_start = d.blocks.len() as u32;
                for n in &fill_near {
                    edge_near.clear();
                    edge_near.extend(
                        edge_cand[k]
                            .iter()
                            .filter(|&&e| edge_fill[e as usize] == n.0)
                            .map(|&e| (e, d.edges[e as usize].dist2(c).sqrt(), gap(edge_boxes[e as usize], lo))),
                    );
                    // The outline's nearest edge anywhere in the cell is among
                    // those that can come below this.
                    let reach = edge_near.iter().map(|e| e.1 + hd).fold(pad, f32::min) + cell * 1e-4;
                    let start = d.items.len() as u32;
                    d.items.extend(edge_near.iter().filter(|e| (e.1 - hd).max(e.2) <= reach).map(|e| e.0));
                    let len = d.items.len() as u32 - start;
                    let winding = winding(d.fills[n.0 as usize].edges(), at);
                    if len > 0 || winding != 0 {
                        d.blocks.push(Block { winding, edges: (start, len) });
                    }
                }
                d.cells.push(Cell { segs: (seg_start, seg_len), blocks: (block_start, d.blocks.len() as u32 - block_start), at });
            }
        }
        Ok(d)
    }

    /// Signed distance (negative inside), capped at `pad` beyond the drawing
    /// and at `-pad` deep inside a filled outline.
    #[inline]
    pub fn dist(&self, p: Vec2) -> f32 {
        let g = (p - self.g0) / self.cell;
        let (x, y) = (g.x.floor(), g.y.floor());
        if x < 0.0 || y < 0.0 || x >= self.nx as f32 || y >= self.ny as f32 {
            let hi = self.g0 + Vec2::new(self.nx as f32, self.ny as f32) * self.cell;
            return self.pad + (self.g0 - p).max(p - hi).max(Vec2::ZERO).length();
        }
        let cell = &self.cells[y as usize * self.nx + x as usize];
        let mut d = self.pad;
        let (start, len) = cell.segs;
        for &i in &self.items[start as usize..(start + len) as usize] {
            d = d.min(self.segs[i as usize].dist(p));
        }
        let (start, len) = cell.blocks;
        for b in &self.blocks[start as usize..(start + len) as usize] {
            let (mut d2, mut w) = (f32::INFINITY, b.winding);
            for &i in &self.items[b.edges.0 as usize..(b.edges.0 + b.edges.1) as usize] {
                let e = &self.edges[i as usize];
                d2 = d2.min(e.dist2(p));
                w += crossing(cell.at, p, e.v, e.end);
            }
            let v = d2.sqrt().min(self.pad);
            d = d.min(if w != 0 { -v } else { v });
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every primitive's interval holds every value inside its box of points.
    #[test]
    fn intervals_hold_every_value() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let tri = Arc::new(Polygon::new(&[Vec2::new(0.1, -0.2), Vec2::new(0.4, -0.1), Vec2::new(0.2, 0.3)]).unwrap());
        // A concave L.
        let ell = Arc::new(
            Polygon::new(&[Vec2::new(-0.4, -0.3), Vec2::new(0.4, -0.3), Vec2::new(0.4, -0.1), Vec2::new(-0.2, -0.1), Vec2::new(-0.2, 0.4), Vec2::new(-0.4, 0.4)]).unwrap(),
        );
        let prims = [
            Prim::Sphere { r: 0.3 },
            Prim::Box { half: Vec3::new(0.3, 0.1, 0.2), round: 0.0 },
            Prim::Box { half: Vec3::new(0.3, 0.1, 0.2), round: 0.05 },
            Prim::Cylinder { r: 0.2, half_h: 0.3, round: 0.0 },
            Prim::Cylinder { r: 0.2, half_h: 0.3, round: 0.04 },
            Prim::Capsule { a: Vec3::new(-0.2, 0.0, 0.1), b: Vec3::new(0.3, 0.2, 0.0), r: 0.1 },
            Prim::Cone { r1: 0.3, r2: 0.05, half_h: 0.2 },
            Prim::Cone { r1: 0.0, r2: 0.25, half_h: 0.3 },
            Prim::round_cone(Vec3::new(0.0, -0.2, 0.0), Vec3::new(0.1, 0.3, 0.0), 0.15, 0.05),
            Prim::Torus { major: 0.3, minor: 0.08 },
            Prim::capped_torus(0.3, 0.06, 200.0),
            Prim::Revolve { poly: tri.clone() },
            Prim::Extrude { poly: tri.clone(), half_d: 0.1, round: 0.0 },
            Prim::Extrude { poly: tri, half_d: 0.1, round: 0.03 },
            Prim::Extrude { poly: ell.clone(), half_d: 0.2, round: 0.0 },
            Prim::Extrude { poly: ell, half_d: 0.2, round: 0.05 },
            // Leaf strokes and a filled square: capped at `pad` near its box.
            Prim::Drawing {
                art: Arc::new(
                    Drawing::new(
                        &[vec![[0.0, 0.0, 0.01], [0.3, 0.2, 0.04], [0.5, 0.1, 0.0]], vec![[-0.2, 0.3, 0.02], [0.1, -0.3, 0.005]]],
                        &[vec![vec![Vec2::new(-0.4, -0.4), Vec2::new(-0.1, -0.4), Vec2::new(-0.1, -0.1), Vec2::new(-0.4, -0.1)]]],
                    )
                    .unwrap(),
                ),
                half_d: 0.02,
            },
        ];
        for prim in &prims {
            for _ in 0..4000 {
                let c = Vec3::new(rnd() - 0.5, rnd() - 0.5, rnd() - 0.5) * 1.2;
                let h = Vec3::new(rnd(), rnd(), rnd()) * if rnd() < 0.5 { 0.02 } else { 0.3 };
                let b = [Interval::new(c.x - h.x, c.x + h.x), Interval::new(c.y - h.y, c.y + h.y), Interval::new(c.z - h.z, c.z + h.z)];
                let iv = prim.interval(b);
                for _ in 0..12 {
                    let p = c + (Vec3::new(rnd(), rnd(), rnd()) * 2.0 - Vec3::ONE) * h;
                    let d = prim.dist(p);
                    assert!(d >= iv.lo - 1e-5 && d <= iv.hi + 1e-5, "{prim:?}: {d} at {p} outside {iv:?} for box {c} +- {h}");
                }
            }
        }
    }

    /// An outline of many corners answers through its grid exactly as trying
    /// every edge does: inside and out, near it and around it.
    #[test]
    fn polygon_grid_matches_every_edge() {
        let mut seed = 0x1234_5678_9abc_def1u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        // A wavy pond (with a deep bay) and a revolve's profile on the axis.
        let pond: Vec<Vec2> = (0..300)
            .map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 300.0;
                let r = 3.0 + 0.4 * (a * 5.0).sin() + if (a - 1.0).abs() < 0.3 { -2.0 } else { 0.0 };
                Vec2::new(6.0, 5.0) + Vec2::from_angle(a) * r * Vec2::new(1.3, 1.0)
            })
            .collect();
        let mut prof: Vec<Vec2> = vec![Vec2::new(0.0, -1.0)];
        prof.extend((0..60).map(|k| Vec2::new(0.5 + 0.2 * (k as f32 * 0.4).sin(), -1.0 + k as f32 / 30.0)));
        prof.push(Vec2::new(0.0, 1.0));
        for poly in [Polygon::new(&pond).unwrap(), Polygon::profile(&prof).unwrap()] {
            assert!(poly.grid.is_some());
            let (lo, hi) = (poly.min - (poly.max - poly.min), poly.max + (poly.max - poly.min));
            for _ in 0..200_000 {
                let p = lo + (hi - lo) * Vec2::new(rnd(), rnd());
                let (a, b) = (poly.dist(p), poly.dist_all(p));
                assert!(a == b || (a.abs() < 1e-5 && b.abs() < 1e-5), "{a} vs {b} at {p}");
            }
            // On the corners and edges' middles, nudged.
            for e in poly.edges.iter() {
                for q in [e.v, e.v + e.e * 0.5, e.v + Vec2::splat(1e-4), e.v - Vec2::splat(1e-4)] {
                    let (a, b) = (poly.dist(q), poly.dist_all(q));
                    assert!(a == b || (a.abs() < 1e-3 && b.abs() < 1e-3), "{a} vs {b} at {q}");
                }
            }
        }
    }

    /// The grid finds the same nearest piece as trying every piece: the exact
    /// distance wherever it is under `pad`, and `pad` (or more, outside) beyond.
    #[test]
    fn drawing_grid_matches_trying_every_piece() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        // Hundreds of thin wavy lines, dots and a few leaves over a 1 x 0.6 panel.
        let mut lines = Vec::new();
        for _ in 0..300 {
            let (x, y) = (rnd(), rnd() * 0.6);
            let n = 1 + (rnd() * 6.0) as usize;
            let mut l = Vec::new();
            for k in 0..n {
                l.push([x + k as f32 * 0.01, y + (k as f32 * 1.3).sin() * 0.01, 0.0005 + rnd() * 0.002]);
            }
            lines.push(l);
        }
        let mut fills: Vec<Vec<Vec2>> = (0..20)
            .map(|_| {
                let c = Vec2::new(rnd(), rnd() * 0.6);
                (0..7).map(|k| c + Vec2::from_angle(k as f32 * 0.9) * (0.004 + 0.006 * (k % 2) as f32)).collect()
            })
            .collect();
        // One big blob, many cells across.
        fills.push((0..40).map(|k| Vec2::new(0.5, 0.3) + Vec2::from_angle(k as f32 * 0.157) * 0.12).collect());
        // A gear: hundreds of corners, deeper inside than `pad`.
        fills.push(
            (0..600)
                .map(|k| {
                    let r = if (k / 3) % 2 == 0 { 0.3 } else { 0.32 };
                    Vec2::new(0.4, 0.4) + Vec2::from_angle(k as f32 * std::f32::consts::TAU / 600.0) * r
                })
                .collect(),
        );
        let mut areas: Vec<Vec<Vec<Vec2>>> = fills.iter().map(|f| vec![f.clone()]).collect();
        // A ring (an outline with a hole running the other way), and two
        // outlines overlapping each other (they join, no hole where they meet).
        let circle = |c: Vec2, r: f32, ccw: bool| -> Vec<Vec2> {
            (0..48).map(|k| c + Vec2::from_angle(k as f32 * std::f32::consts::TAU / 48.0 * if ccw { 1.0 } else { -1.0 }) * r).collect()
        };
        areas.push(vec![circle(Vec2::new(0.2, 0.45), 0.05, true), circle(Vec2::new(0.2, 0.45), 0.03, false)]);
        areas.push(vec![circle(Vec2::new(0.8, 0.45), 0.05, true), circle(Vec2::new(0.84, 0.45), 0.05, true)]);
        let d = Drawing::new(&lines, &areas).unwrap();
        // The ring's hole is outside, the overlap of the pair inside.
        let (ring, pair) = (&d.fills[d.fills.len() - 2], &d.fills[d.fills.len() - 1]);
        assert!(ring.dist(Vec2::new(0.2, 0.45)) > 0.0 && ring.dist(Vec2::new(0.2, 0.49)) < 0.0);
        assert!(pair.dist(Vec2::new(0.82, 0.45)) < -0.025);
        let tried = d.cells.iter().map(|c| c.segs.1 as usize + d.blocks[c.blocks.0 as usize..(c.blocks.0 + c.blocks.1) as usize].iter().map(|b| b.edges.1 as usize).sum::<usize>()).sum::<usize>();
        assert!(tried < d.cells.len() * 12, "cells list few pieces: {tried} over {} cells", d.cells.len());
        let brute = |p: Vec2| d.segs.iter().map(|s| s.dist(p)).chain(d.fills.iter().map(|f| f.dist(p))).fold(f32::INFINITY, f32::min);
        // Points anywhere, and points in and near each piece (deep inside a
        // filled outline too, where a careless grid drops it).
        let near: Vec<Vec2> = d.segs.iter().map(|s| s.a).chain(areas.iter().map(|a| a[0].iter().sum::<Vec2>() / a[0].len() as f32)).collect();
        for k in 0..40000 {
            let p = if k % 2 == 0 {
                Vec2::new(rnd() * 1.6 - 0.3, rnd() * 1.2 - 0.3)
            } else {
                near[(rnd() * near.len() as f32) as usize % near.len()] + (Vec2::new(rnd(), rnd()) - 0.5) * 0.2
            };
            let (got, want) = (d.dist(p), brute(p));
            if want.abs() < d.pad {
                assert!((got - want).abs() < 1e-6, "at {p}: grid {got}, every piece {want}");
            } else if want < 0.0 {
                assert!(got <= -d.pad + 1e-6 && got >= want - 1e-6, "at {p}: grid {got}, every piece {want}, pad {}", d.pad);
            } else {
                assert!(got >= d.pad - 1e-6 && got <= want + 1e-6, "at {p}: grid {got}, every piece {want}, pad {}", d.pad);
            }
        }
    }
}
