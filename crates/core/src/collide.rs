//! Collision shapes: simple stand-ins for an object's mesh that a physics engine
//! uses to know where the object is solid. Fitted to the finished mesh, in the
//! object's own space. Every shape holds the whole mesh (no point sticks out),
//! except that a hull is made of points on the mesh, so it can sit a hair inside
//! between them on round parts.

use glam::{Mat3, Quat, Vec3};

/// What was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The simplest shape that fits well, else a hull.
    Auto,
    Box,
    Sphere,
    Capsule,
    Cylinder,
    Hull,
    /// The (simplified) triangles themselves: exact, for things that do not move.
    Mesh,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Option<Kind>> {
        Some(Some(match s {
            "auto" => Kind::Auto,
            "box" => Kind::Box,
            "sphere" => Kind::Sphere,
            "capsule" => Kind::Capsule,
            "cylinder" => Kind::Cylinder,
            "hull" => Kind::Hull,
            "mesh" => Kind::Mesh,
            "none" => return Some(None),
            _ => return None,
        }))
    }
}

#[derive(Clone, Debug)]
pub enum Shape {
    /// `size`: full length along each of the turned axes.
    Box { center: Vec3, rotation: Quat, size: Vec3 },
    Sphere { center: Vec3, radius: f32 },
    /// Along the turned Y axis; `height` is between the two end ball centers.
    Capsule { center: Vec3, rotation: Quat, radius: f32, height: f32 },
    /// Along the turned Y axis; `height` is the full length.
    Cylinder { center: Vec3, rotation: Quat, radius: f32, height: f32 },
    /// A convex shape (no dents): its corner points and outward triangles.
    Hull { points: Vec<Vec3>, triangles: Vec<[u32; 3]> },
    /// Triangles, for things that stay still.
    Mesh { points: Vec<Vec3>, triangles: Vec<[u32; 3]> },
}

impl Shape {
    pub fn name(&self) -> &'static str {
        match self {
            Shape::Box { .. } => "box",
            Shape::Sphere { .. } => "sphere",
            Shape::Capsule { .. } => "capsule",
            Shape::Cylinder { .. } => "cylinder",
            Shape::Hull { .. } => "hull",
            Shape::Mesh { .. } => "mesh",
        }
    }

    /// Room inside the shape (the mesh's own for `Mesh`).
    pub fn volume(&self) -> f32 {
        use std::f32::consts::PI;
        match self {
            Shape::Box { size, .. } => size.x * size.y * size.z,
            Shape::Sphere { radius, .. } => 4.0 / 3.0 * PI * radius.powi(3),
            Shape::Capsule { radius, height, .. } => PI * radius * radius * height + 4.0 / 3.0 * PI * radius.powi(3),
            Shape::Cylinder { radius, height, .. } => PI * radius * radius * height,
            Shape::Hull { points, triangles } | Shape::Mesh { points, triangles } => enclosed_volume(points, triangles),
        }
    }
}

/// The chosen shape, and how well it fits: `fill` is the mesh's room inside over
/// the shape's (1 is a perfect fit; a cup in a hull is far below 1).
#[derive(Clone, Debug)]
pub struct Collider {
    pub shape: Shape,
    /// A hull to use instead when the object is stretched unevenly (a stretched
    /// ball is no longer a ball). None for a flat object.
    pub hull: Option<Shape>,
    pub fill: f32,
}

/// The shape written for an object whose world matrix is `world`: round shapes
/// become the hull under a stretch that is not the same every way (a stretched
/// ball is no ball), and a box too unless the stretch runs along its own axes.
pub fn written(c: &Collider, world: glam::Mat4) -> &Shape {
    let m = Mat3::from_mat4(world);
    let fits = |r: Quat| {
        let a = m * Mat3::from_quat(r);
        let (x, y, z) = (a.x_axis, a.y_axis, a.z_axis);
        let big = x.length().max(y.length()).max(z.length()).max(1e-12);
        x.dot(y).abs().max(y.dot(z).abs()).max(z.dot(x).abs()) <= 1e-4 * big * big
    };
    let (lx, ly, lz) = (m.x_axis.length(), m.y_axis.length(), m.z_axis.length());
    let big = lx.max(ly).max(lz).max(1e-12);
    let even = (lx - ly).abs().max((ly - lz).abs()) <= 1e-4 * big && fits(Quat::IDENTITY);
    let keep = match &c.shape {
        Shape::Hull { .. } | Shape::Mesh { .. } => true,
        Shape::Box { rotation, .. } => fits(*rotation),
        _ => even,
    };
    match (&c.hull, keep) {
        (Some(h), false) => h,
        _ => &c.shape,
    }
}

/// A simple shape is chosen over the hull when it is at most this much bigger.
const AUTO_SLACK: f32 = 1.15;
/// A later turn must give a shape this much smaller to win, so the object's own
/// axes win ties (no odd turns from rounding).
const TIE: f32 = 0.99;
/// Directions the hull points are picked along (also its most corners; physics
/// engines often allow at most 255).
const HULL_DIRECTIONS: usize = 200;
/// Most corners a hull may have (physics engines often allow at most 255).
const MAX_HULL_POINTS: usize = 255;

/// Fits a collision shape to a closed mesh. `simple`: the triangles for `Mesh`.
/// None when the mesh is empty.
pub fn fit(kind: Kind, positions: &[[f32; 3]], indices: &[u32], simple: Option<(&[[f32; 3]], &[u32])>) -> Option<Collider> {
    if positions.is_empty() || indices.is_empty() {
        return None;
    }
    let pts: Vec<Vec3> = positions.iter().map(|&p| Vec3::from(p)).collect();
    let mesh_volume = enclosed_volume(&pts, &triangles_of(indices)).abs();
    let size = bounds_size(&pts);
    let hull = refined_hull(&pts, size);
    let hull_shape = hull.map(|(points, triangles)| Shape::Hull { points, triangles });
    // The point set the simple shapes are fitted to: the hull's corners hold every
    // far point, and are few.
    let few: Vec<Vec3> = match &hull_shape {
        Some(Shape::Hull { points, .. }) => points.clone(),
        _ => pts.clone(),
    };
    let mut frames = frames(&few);
    if let Some(Shape::Hull { points, triangles }) = &hull_shape {
        frames.extend(face_frames(points, triangles));
    }
    let shape = match kind {
        Kind::Box => best_box(&pts, &frames),
        Kind::Sphere => sphere(&pts, &few),
        Kind::Capsule => best_round(&pts, &few, &frames, true),
        Kind::Cylinder => best_round(&pts, &few, &frames, false),
        Kind::Hull => hull_shape.clone().unwrap_or_else(|| best_box(&pts, &frames)),
        Kind::Mesh => {
            let (p, i) = simple.unwrap_or((positions, indices));
            Shape::Mesh { points: p.iter().map(|&p| Vec3::from(p)).collect(), triangles: triangles_of(i) }
        }
        Kind::Auto => {
            // A capsule hardly longer than wide is a ball: say so.
            let capsule = match best_round(&pts, &few, &frames, true) {
                Shape::Capsule { height, radius, .. } if height < radius * 0.1 => sphere(&pts, &few),
                c => c,
            };
            let simple = [sphere(&pts, &few), capsule, best_box(&pts, &frames), best_round(&pts, &few, &frames, false)];
            let smallest = simple.into_iter().min_by(|a, b| a.volume().total_cmp(&b.volume())).unwrap();
            match &hull_shape {
                Some(h) if smallest.volume() > AUTO_SLACK * h.volume() => h.clone(),
                _ => smallest,
            }
        }
    };
    let room = shape.volume().abs();
    let fill = if room > 0.0 { (mesh_volume / room).min(1.0) } else { 1.0 };
    Some(Collider { shape, hull: hull_shape, fill })
}

fn triangles_of(indices: &[u32]) -> Vec<[u32; 3]> {
    indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect()
}

fn bounds_size(pts: &[Vec3]) -> f32 {
    let (lo, hi) = pts.iter().fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), &p| (lo.min(p), hi.max(p)));
    (hi - lo).length().max(1e-9)
}

/// Room inside a closed, outward-facing triangle mesh.
fn enclosed_volume(points: &[Vec3], triangles: &[[u32; 3]]) -> f32 {
    let c = points.iter().copied().sum::<Vec3>() / points.len().max(1) as f32;
    triangles
        .iter()
        .map(|t| {
            let [a, b, d] = t.map(|i| points[i as usize] - c);
            a.dot(b.cross(d)) / 6.0
        })
        .sum()
}

/// Turns to try the boxes and rounds in: the object's own axes, and its main
/// directions (where its points spread out most).
fn frames(pts: &[Vec3]) -> Vec<Quat> {
    let mut out = vec![Quat::IDENTITY];
    if let Some(q) = main_directions(pts) {
        if q.angle_between(Quat::IDENTITY) > 1e-3 {
            out.push(q);
        }
    }
    out
}

/// Turns lined up with the hull's biggest flat sides and their edges: a turned box
/// is found exactly this way, even when its main directions are unclear (a stick
/// with a square end can spin around its length).
fn face_frames(points: &[Vec3], triangles: &[[u32; 3]]) -> Vec<Quat> {
    let mut sides: Vec<(f32, [Vec3; 3])> = triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| points[i as usize]);
            ((b - a).cross(c - a).length(), [a, b, c])
        })
        .collect();
    sides.sort_by(|x, y| y.0.total_cmp(&x.0));
    let mut out: Vec<Quat> = Vec::new();
    for (_, [a, b, c]) in sides.iter().take(8) {
        let n = (*b - *a).cross(*c - *a).normalize_or_zero();
        for e in [*b - *a, *c - *b, *a - *c] {
            let x = (e - n * e.dot(n)).normalize_or_zero();
            if x == Vec3::ZERO || n == Vec3::ZERO {
                continue;
            }
            let q = Quat::from_mat3(&Mat3::from_cols(x, n.cross(x), n)).normalize();
            // Turns that give the same box (a quarter turn apart) are tried once.
            if q.is_finite() && !out.iter().any(|o| same_box_turn(*o, q)) {
                out.push(q);
            }
        }
    }
    out
}

/// Whether two turns line up the same three axes (in any order and direction).
fn same_box_turn(a: Quat, b: Quat) -> bool {
    let (ma, mb) = (Mat3::from_quat(a), Mat3::from_quat(b));
    [ma.x_axis, ma.y_axis, ma.z_axis].iter().all(|u| [mb.x_axis, mb.y_axis, mb.z_axis].iter().any(|v| u.dot(*v).abs() > 0.9999))
}

fn main_directions(pts: &[Vec3]) -> Option<Quat> {
    let n = pts.len() as f32;
    let mean = pts.iter().copied().sum::<Vec3>() / n;
    let mut c = [[0.0f32; 3]; 3];
    for p in pts {
        let d = (*p - mean).to_array();
        for i in 0..3 {
            for j in 0..3 {
                c[i][j] += d[i] * d[j] / n;
            }
        }
    }
    let axes = jacobi(c)?;
    let (x, y) = (axes[0], axes[1]);
    let z = x.cross(y);
    let m = Mat3::from_cols(x, y, z);
    let q = Quat::from_mat3(&m).normalize();
    q.is_finite().then_some(q)
}

/// Eigenvectors of a symmetric 3x3 matrix (Jacobi turns).
fn jacobi(mut a: [[f32; 3]; 3]) -> Option<[Vec3; 3]> {
    let mut v = [[1.0f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..50 {
        let (mut p, mut q, mut big) = (0, 1, 0.0f32);
        for i in 0..3 {
            for j in i + 1..3 {
                if a[i][j].abs() > big {
                    (p, q, big) = (i, j, a[i][j].abs());
                }
            }
        }
        let scale = a[0][0].abs() + a[1][1].abs() + a[2][2].abs();
        if big <= 1e-12 * scale.max(1e-30) {
            break;
        }
        let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
        let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
        let t = if theta == 0.0 { 1.0 } else { t };
        let (c, s) = (1.0 / (t * t + 1.0).sqrt(), t / (t * t + 1.0).sqrt());
        let mut b = a;
        for k in 0..3 {
            b[k][p] = c * a[k][p] - s * a[k][q];
            b[k][q] = s * a[k][p] + c * a[k][q];
        }
        let mut d = b;
        for k in 0..3 {
            d[p][k] = c * b[p][k] - s * b[q][k];
            d[q][k] = s * b[p][k] + c * b[q][k];
        }
        a = d;
        for row in v.iter_mut() {
            let (vp, vq) = (row[p], row[q]);
            row[p] = c * vp - s * vq;
            row[q] = s * vp + c * vq;
        }
    }
    let col = |i: usize| Vec3::new(v[0][i], v[1][i], v[2][i]).normalize();
    let out = [col(0), col(1), col(2)];
    out.iter().all(|c| c.is_finite()).then_some(out)
}

fn best_box(pts: &[Vec3], frames: &[Quat]) -> Shape {
    frames
        .iter()
        .map(|&r| {
            let inv = r.inverse();
            let (lo, hi) = pts.iter().fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), &p| {
                let q = inv * p;
                (lo.min(q), hi.max(q))
            });
            // A flat object still gets a box with some thickness.
            let size = (hi - lo).max(Vec3::splat((hi - lo).max_element() * 1e-3));
            Shape::Box { center: r * ((lo + hi) * 0.5), rotation: r, size }
        })
        .reduce(|best, s| if s.volume() < best.volume() * TIE { s } else { best })
        .unwrap()
}

/// A small ball around all points (a few percent over the smallest). The middle
/// is found from `few` (the hull corners), then it grows to hold every point.
fn sphere(pts: &[Vec3], few: &[Vec3]) -> Shape {
    let (center, _) = enclosing_ball(few);
    let radius = pts.iter().map(|p| p.distance(center)).fold(0.0, f32::max);
    Shape::Sphere { center, radius }
}

fn enclosing_ball(pts: &[Vec3]) -> (Vec3, f32) {
    let far = |c: Vec3| pts.iter().copied().max_by(|a, b| a.distance_squared(c).total_cmp(&b.distance_squared(c))).unwrap();
    let (lo, hi) = pts.iter().fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), &p| (lo.min(p), hi.max(p)));
    let mut c = (lo + hi) * 0.5;
    let mut best = (c, far(c).distance(c));
    // Step toward the farthest point by less each time; this closes in on the
    // smallest ball.
    for i in 1..=400 {
        c += (far(c) - c) / (i as f32 + 1.0);
        let r = far(c).distance(c);
        if r < best.1 {
            best = (c, r);
        }
    }
    best
}

/// The same in a plane: the smallest circle around 2D points.
fn enclosing_circle(pts: &[glam::Vec2]) -> (glam::Vec2, f32) {
    let far = |c: glam::Vec2| pts.iter().copied().max_by(|a, b| a.distance_squared(c).total_cmp(&b.distance_squared(c))).unwrap();
    let (lo, hi) = pts.iter().fold((glam::Vec2::splat(f32::INFINITY), glam::Vec2::splat(f32::NEG_INFINITY)), |(lo, hi), &p| (lo.min(p), hi.max(p)));
    let mut c = (lo + hi) * 0.5;
    let mut best = (c, far(c).distance(c));
    for i in 1..=400 {
        c += (far(c) - c) / (i as f32 + 1.0);
        let r = far(c).distance(c);
        if r < best.1 {
            best = (c, r);
        }
    }
    best
}

/// The smallest capsule (or cylinder) lying along one of the frames' axes.
fn best_round(pts: &[Vec3], few: &[Vec3], frames: &[Quat], capsule: bool) -> Shape {
    let mut best: Option<Shape> = None;
    for &r in frames {
        // Turn so the chosen axis becomes Y.
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            let turn = r * Quat::from_rotation_arc(Vec3::Y, axis);
            let inv = turn.inverse();
            let few_flat: Vec<glam::Vec2> = few.iter().map(|&p| inv * p).map(|p| glam::Vec2::new(p.x, p.z)).collect();
            let (c2, _) = enclosing_circle(&few_flat);
            let local: Vec<Vec3> = pts.iter().map(|&p| inv * p).collect();
            let flat: Vec<glam::Vec2> = local.iter().map(|p| glam::Vec2::new(p.x, p.z)).collect();
            let radius = flat.iter().map(|f| f.distance(c2)).fold(1e-6, f32::max);
            let (lo, hi) = if capsule {
                // Each point is inside if it is within the end balls' reach.
                let (mut top, mut bottom) = (f32::NEG_INFINITY, f32::INFINITY);
                for (p, f) in local.iter().zip(&flat) {
                    let side = (radius * radius - f.distance_squared(c2)).max(0.0).sqrt();
                    top = top.max(p.y - side);
                    bottom = bottom.min(p.y + side);
                }
                if top < bottom {
                    let mid = (top + bottom) * 0.5;
                    (mid, mid)
                } else {
                    (bottom, top)
                }
            } else {
                local.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| (lo.min(p.y), hi.max(p.y)))
            };
            let center = turn * Vec3::new(c2.x, (lo + hi) * 0.5, c2.y);
            let height = (hi - lo).max(if capsule { 0.0 } else { radius * 1e-3 });
            let shape = if capsule {
                Shape::Capsule { center, rotation: turn, radius, height }
            } else {
                Shape::Cylinder { center, rotation: turn, radius, height }
            };
            if best.as_ref().map_or(true, |b| shape.volume() < b.volume() * TIE) {
                best = Some(shape);
            }
        }
    }
    best.unwrap()
}

/// A hull of the mesh: first of the farthest points along many directions, then
/// the mesh points still outside it added (farthest first, up to the corner
/// limit), a few rounds, so it sits at most a hair inside the mesh.
fn refined_hull(pts: &[Vec3], size: f32) -> Option<(Vec<Vec3>, Vec<[u32; 3]>)> {
    let mut chosen = support_points(pts);
    let mut best = hull(&chosen, size)?;
    let tol = size * 0.001;
    for _ in 0..4 {
        let (hp, ht) = &best;
        let planes: Vec<(Vec3, f32)> = ht
            .iter()
            .filter_map(|t| {
                let [a, b, c] = t.map(|i| hp[i as usize]);
                let n = (b - a).cross(c - a).normalize_or_zero();
                (n != Vec3::ZERO).then(|| (n, n.dot(a)))
            })
            .collect();
        // Per face, the mesh point farthest outside it.
        let mut far: Vec<(f32, Vec3)> = vec![(tol, Vec3::ZERO); planes.len()];
        for &q in pts {
            let (k, d) = planes.iter().enumerate().map(|(k, (n, d))| (k, n.dot(q) - d)).fold((0, f32::NEG_INFINITY), |m, x| if x.1 > m.1 { x } else { m });
            if d > far[k].0 {
                far[k] = (d, q);
            }
        }
        let mut add: Vec<(f32, Vec3)> = far.into_iter().filter(|f| f.1 != Vec3::ZERO).collect();
        let room = (MAX_HULL_POINTS).saturating_sub(hp.len());
        if add.is_empty() || room == 0 {
            break;
        }
        add.sort_by(|a, b| b.0.total_cmp(&a.0));
        chosen = hp.clone();
        chosen.extend(add.into_iter().take(room).map(|a| a.1));
        match hull(&chosen, size) {
            Some(h) if h.0.len() <= MAX_HULL_POINTS => best = h,
            _ => break,
        }
    }
    Some(best)
}

/// The farthest point along many directions spread over a ball: the corners of
/// a hull that holds the mesh up to the gaps between directions.
fn support_points(pts: &[Vec3]) -> Vec<Vec3> {
    let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
    let mut out: Vec<Vec3> = Vec::new();
    for i in 0..HULL_DIRECTIONS {
        let y = 1.0 - 2.0 * (i as f32 + 0.5) / HULL_DIRECTIONS as f32;
        let r = (1.0 - y * y).sqrt();
        let a = golden * i as f32;
        let d = Vec3::new(r * a.cos(), y, r * a.sin());
        // Ties (a whole straight side or flat cap is farthest) go to the point
        // farthest along a second, fixed direction: an end, a true corner, never
        // one partway along.
        let tie = Vec3::new(0.5377, 0.2341, -0.8099);
        let key = |q: &Vec3| (q.dot(d) as f64) + 1e-5 * (q.dot(tie) as f64);
        let p = pts.iter().copied().max_by(|a, b| key(a).total_cmp(&key(b))).unwrap();
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// One face of a hull being wrapped: corners (outward order) and plane.
struct Face {
    v: [usize; 3],
    n: glam::DVec3,
    d: f64,
}

/// How far a point is outside the faces' planes.
fn out_of(faces: &[Face], q: glam::DVec3) -> f64 {
    faces.iter().map(|f| f.n.dot(q) - f.d).fold(f64::NEG_INFINITY, f64::max)
}

/// Wraps the points `ids` of `p`, farthest point first. None when they are flat.
fn wrap(p: &[glam::DVec3], ids: &[usize], size: f64, eps: f64) -> Option<Vec<Face>> {
    use glam::DVec3;
    let i0 = ids.iter().copied().min_by(|&a, &b| p[a].x.total_cmp(&p[b].x))?;
    let i1 = ids.iter().copied().max_by(|&a, &b| p[a].distance_squared(p[i0]).total_cmp(&p[b].distance_squared(p[i0])))?;
    let line = (p[i1] - p[i0]).normalize_or_zero();
    let off_line = |q: DVec3| {
        let d = q - p[i0];
        (d - line * d.dot(line)).length()
    };
    let i2 = ids.iter().copied().max_by(|&a, &b| off_line(p[a]).total_cmp(&off_line(p[b])))?;
    let n = (p[i1] - p[i0]).cross(p[i2] - p[i0]).normalize_or_zero();
    let i3 = ids.iter().copied().max_by(|&a, &b| (p[a] - p[i0]).dot(n).abs().total_cmp(&(p[b] - p[i0]).dot(n).abs()))?;
    if off_line(p[i2]) < size * 1e-3 || (p[i3] - p[i0]).dot(n).abs() < size * 1e-3 {
        return None;
    }
    let face = |a: usize, b: usize, c: usize| {
        let n = (p[b] - p[a]).cross(p[c] - p[a]).normalize_or_zero();
        Face { v: [a, b, c], n, d: n.dot(p[a]) }
    };
    let inner = (p[i0] + p[i1] + p[i2] + p[i3]) * 0.25;
    let mut faces: Vec<Face> = [[i0, i1, i2], [i0, i1, i3], [i0, i2, i3], [i1, i2, i3]]
        .iter()
        .map(|&[a, b, c]| {
            let f = face(a, b, c);
            if f.n.dot(inner) - f.d > 0.0 { face(a, c, b) } else { f }
        })
        .collect();
    let mut left: Vec<usize> = ids.iter().copied().filter(|i| ![i0, i1, i2, i3].contains(i)).collect();
    loop {
        // Points inside now stay inside.
        left.retain(|&i| out_of(&faces, p[i]) > eps);
        let Some(k) = (0..left.len()).max_by(|&a, &b| out_of(&faces, p[left[a]]).total_cmp(&out_of(&faces, p[left[b]]))) else {
            break;
        };
        let i = left.swap_remove(k);
        let seen: Vec<bool> = faces.iter().map(|f| f.n.dot(p[i]) - f.d > eps).collect();
        // The rim: edges of seen faces whose other side is not seen.
        let mut edges = std::collections::HashSet::new();
        for (f, _) in faces.iter().zip(&seen).filter(|(_, &s)| s) {
            for k in 0..3 {
                edges.insert((f.v[k], f.v[(k + 1) % 3]));
            }
        }
        let rim: Vec<(usize, usize)> = edges.iter().copied().filter(|&(a, b)| !edges.contains(&(b, a))).collect();
        let mut kept: Vec<Face> = faces.into_iter().zip(&seen).filter(|(_, &s)| !s).map(|(f, _)| f).collect();
        kept.extend(rim.into_iter().map(|(a, b)| face(a, b, i)));
        faces = kept;
    }
    Some(faces)
}

/// Convex hull: points added one by one, always the one farthest out next (this
/// keeps the faces from going thin and flat). None when the points are flat.
fn hull(pts: &[Vec3], size: f32) -> Option<(Vec<Vec3>, Vec<[u32; 3]>)> {
    use glam::DVec3;
    let size = size as f64;
    let eps = size * 1e-12;
    // Points almost on top of each other are one.
    let mut orig: Vec<DVec3> = Vec::new();
    for q in pts {
        let q = q.as_dvec3();
        if orig.iter().all(|o| o.distance(q) > size * 1e-4) {
            orig.push(q);
        }
    }
    // Each point nudged by a tiny fixed random amount, so no four lie exactly in
    // a plane (a can's straight sides, a flat cap): those cases fold or double the
    // faces. The hull uses the nudged points (they move by 0.002% of the size at
    // most), so its faces agree with its corners exactly.
    let nudge = |i: usize| {
        let h = |k: u64| {
            let mut z = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ k.wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 30)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        };
        DVec3::new(h(1), h(2), h(3)) * (size * 2e-5)
    };
    let p: Vec<DVec3> = orig.iter().enumerate().map(|(i, &q)| q + nudge(i)).collect();
    if p.len() < 4 {
        return None;
    }
    let ids: Vec<usize> = (0..p.len()).collect();
    let faces = wrap(&p, &ids, size, eps)?;
    // Keep only the corners used, numbered in order.
    let mut map = std::collections::HashMap::new();
    let mut points = Vec::new();
    let triangles = faces
        .iter()
        .map(|f| {
            f.v.map(|i| {
                *map.entry(i).or_insert_with(|| {
                    points.push(p[i].as_vec3());
                    points.len() as u32 - 1
                })
            })
        })
        .collect();
    Some((points, triangles))
}

/// Whether a hull is sound: closed (2V-4 triangles, every edge used once each
/// way) and convex (every corner on or inside every face's plane).
pub fn hull_is_sound(points: &[Vec3], triangles: &[[u32; 3]]) -> Result<(), String> {
    if triangles.len() != 2 * points.len().saturating_sub(2) {
        return Err(format!("{} triangles for {} corners", triangles.len(), points.len()));
    }
    let mut edges = std::collections::HashSet::new();
    for t in triangles {
        for k in 0..3 {
            if !edges.insert((t[k], t[(k + 1) % 3])) {
                return Err(format!("edge {:?} used twice the same way", (t[k], t[(k + 1) % 3])));
            }
        }
    }
    if edges.iter().any(|&(a, b)| !edges.contains(&(b, a))) {
        return Err("not closed".into());
    }
    let size = bounds_size(points);
    for t in triangles {
        let [a, b, c] = t.map(|i| points[i as usize]);
        let n = (b - a).cross(c - a);
        if n.length() < 1e-12 {
            continue;
        }
        let n = n.normalize();
        let worst = points.iter().map(|p| n.dot(*p - a)).fold(f32::NEG_INFINITY, f32::max);
        if worst > size * 1e-4 {
            return Err(format!("a corner is {worst} outside face {t:?}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube_mesh(half: Vec3, at: Vec3) -> (Vec<[f32; 3]>, Vec<u32>) {
        let mut p = Vec::new();
        for i in 0..8 {
            let s = Vec3::new(if i & 1 == 0 { -1.0 } else { 1.0 }, if i & 2 == 0 { -1.0 } else { 1.0 }, if i & 4 == 0 { -1.0 } else { 1.0 });
            p.push((at + s * half).to_array());
        }
        let idx = vec![0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5];
        (p, idx)
    }

    #[test]
    fn a_box_gets_a_box_and_the_hull_has_its_corners() {
        let (p, i) = cube_mesh(Vec3::new(0.5, 0.2, 0.1), Vec3::new(1.0, 2.0, 3.0));
        let c = fit(Kind::Auto, &p, &i, None).unwrap();
        match c.shape {
            Shape::Box { center, size, .. } => {
                assert!(center.distance(Vec3::new(1.0, 2.0, 3.0)) < 1e-4, "{center}");
                assert!(size.distance(Vec3::new(1.0, 0.4, 0.2)) < 1e-4, "{size}");
            }
            s => panic!("{s:?}"),
        }
        assert!((c.fill - 1.0).abs() < 1e-3, "{}", c.fill);
        let Some(Shape::Hull { points, triangles }) = c.hull else { panic!() };
        assert_eq!(points.len(), 8);
        assert_eq!(triangles.len(), 12);
    }

    /// Every face outward, and closed (a closed hull of V corners has 2V-4 triangles).
    fn sound(pts: &[Vec3], tris: &[[u32; 3]]) {
        let c = pts.iter().copied().sum::<Vec3>() / pts.len() as f32;
        assert_eq!(tris.len(), 2 * pts.len() - 4);
        for t in tris {
            let [a, b, d] = t.map(|i| pts[i as usize]);
            assert!((b - a).cross(d - a).dot(a - c) > 0.0, "face {a} {b} {d} points in");
        }
    }

    #[test]
    fn hull_of_many_points_lying_flat() {
        // A grid on every side of a box, and a can: most points share a plane.
        let mut p = Vec::new();
        for i in 0..=8 {
            for j in 0..=8 {
                let (u, v) = (i as f32 / 8.0 - 0.5, j as f32 / 8.0 - 0.5);
                for q in [[u, v, 0.5], [u, v, -0.5], [u, 0.5, v], [u, -0.5, v], [0.5, u, v], [-0.5, u, v]] {
                    p.push(Vec3::from(q) * Vec3::new(0.6, 0.3, 0.2));
                }
            }
        }
        for k in 0..60 {
            let a = k as f32 / 60.0 * std::f32::consts::TAU;
            for y in [-0.15f32, 0.0, 0.15] {
                p.push(Vec3::new(2.0 + 0.2 * a.cos(), y, 0.2 * a.sin()));
            }
        }
        for m in 4..=p.len() {
            if let Some((pts, tris)) = hull(&p[..m], bounds_size(&p)) {
                sound(&pts, &tris);
            }
        }
        let (pts, tris) = hull(&support_points(&p), bounds_size(&p)).unwrap();
        sound(&pts, &tris);
    }

    #[test]
    fn hull_is_outward_and_closed() {
        // Points on a ball: every hull triangle faces away from the middle.
        let mut p = Vec::new();
        for i in 0..400 {
            let y = 1.0 - 2.0 * (i as f32 + 0.5) / 400.0;
            let r = (1.0 - y * y).sqrt();
            let a = i as f32 * 2.399963;
            p.push(Vec3::new(r * a.cos(), y, r * a.sin()));
        }
        let (pts, tris) = hull(&support_points(&p), 2.0).unwrap();
        assert!(pts.len() <= HULL_DIRECTIONS);
        for t in &tris {
            let [a, b, c] = t.map(|i| pts[i as usize]);
            assert!((b - a).cross(c - a).dot(a) > 0.0);
        }
        sound(&pts, &tris);
        let v = enclosed_volume(&pts, &tris);
        let ball = 4.0 / 3.0 * std::f32::consts::PI;
        assert!(v > 0.9 * ball && v <= ball, "{v} vs {ball}");
    }
}
