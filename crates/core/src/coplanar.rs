//! Faces of two objects lying in the same place, facing the same way: in a
//! viewer they flicker and speckle as each wins the depth test in turns
//! (z-fighting). A name board set into the front of a box, its face flush
//! with the box's, showed the box's wood as speckles through its gilt
//! letters.

use glam::{Mat3, Mat4, Vec3};

use crate::bounds::Aabb;
use crate::BuiltObject;

/// Spots read on each object's surface.
const SPOTS: usize = 3000;
/// Faces within this many degrees of each other count as the same way.
const SAME_WAY_COS: f32 = 0.95;

/// One object's faces lying on another's.
#[derive(Clone, Debug)]
pub struct Flush {
    /// The object whose faces were read, and the one they lie on.
    pub path: String,
    pub other: String,
    /// About how much of `path`'s surface lies on `other`'s (square meters),
    /// and where (world).
    pub area: f32,
    pub at: Vec3,
}

struct Placed<'a> {
    obj: &'a BuiltObject,
    world: Mat4,
    inv: Mat4,
    scale: f32,
    bounds: Aabb,
}

/// Pairs of objects (each pair once) whose surfaces lie on each other, facing
/// the same way, over at least a square centimeter.
pub fn flush_faces(built: &[BuiltObject]) -> Vec<Flush> {
    fn walk<'a>(objs: &'a [BuiltObject], parent: Mat4, out: &mut Vec<Placed<'a>>) {
        for o in objs {
            let world = parent * crate::transform_matrix(&o.transform);
            if !o.mesh.indices.is_empty() {
                let bounds = Aabb::from_points(o.mesh.positions.iter().map(|&p| world.transform_point3(Vec3::from(p))));
                let scale = Mat3::from_mat4(world).determinant().abs().cbrt().max(1e-12);
                out.push(Placed { obj: o, world, inv: world.inverse(), scale, bounds });
            }
            walk(&o.children, world, out);
        }
    }
    let mut all = Vec::new();
    walk(built, Mat4::IDENTITY, &mut all);
    let mut pairs = Vec::new();
    for i in 0..all.len() {
        for j in i + 1..all.len() {
            let tol = tolerance(&all[i], &all[j]);
            if !all[i].bounds.expand(tol).intersect(&all[j].bounds.expand(tol)).is_empty() {
                pairs.push((i, j));
            }
        }
    }
    let found: Vec<Option<Flush>> = crate::par::par_map(&pairs, |&(i, j)| {
        // Read on the smaller surface: its spots are denser.
        let (a, b) = if area(all[i].obj) <= area(all[j].obj) { (&all[i], &all[j]) } else { (&all[j], &all[i]) };
        flush_of(a, b)
    });
    let mut out: Vec<Flush> = found.into_iter().flatten().collect();
    out.sort_by(|x, y| y.area.total_cmp(&x.area));
    out
}

/// How near two faces must lie to count as one place: a third of the finer
/// object's cell (both meshes stray up to about a quarter cell from their
/// shapes), at least a tenth of a millimeter.
fn tolerance(a: &Placed, b: &Placed) -> f32 {
    let cell = (a.obj.field.cell_size() * a.scale).min(b.obj.field.cell_size() * b.scale);
    (cell / 3.0).max(1e-4)
}

fn area(o: &BuiltObject) -> f32 {
    o.mesh
        .indices
        .chunks_exact(3)
        .map(|t| {
            let p = |i: u32| Vec3::from(o.mesh.positions[i as usize]);
            (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length() * 0.5
        })
        .sum()
}

/// `a`'s faces lying on `b`'s, facing the same way.
fn flush_of(a: &Placed, b: &Placed) -> Option<Flush> {
    let tol = tolerance(a, b);
    let near = b.bounds.expand(tol);
    let m = &a.obj.mesh;
    let tris: Vec<[Vec3; 3]> = m
        .indices
        .chunks_exact(3)
        .map(|t| [0, 1, 2].map(|k| a.world.transform_point3(Vec3::from(m.positions[t[k] as usize]))))
        .collect();
    let areas: Vec<f32> = tris.iter().map(|q| (q[1] - q[0]).cross(q[2] - q[0]).length() * 0.5).collect();
    let total: f32 = areas.iter().sum();
    if !(total > 0.0) {
        return None;
    }
    // Spots spread by area (the same for every run), on triangles near `b`.
    let per = total / SPOTS as f32;
    let mut probe = b.obj.field.probe();
    let b_normal = Mat3::from_mat4(b.world).inverse().transpose();
    let (mut flush, mut at, mut n_at) = (0.0f32, Vec3::ZERO, 0.0f32);
    let mut carry = 0.0f32;
    for (q, &ar) in tris.iter().zip(&areas) {
        carry += ar;
        let tb = Aabb::from_points(q.iter().copied());
        if tb.intersect(&near).is_empty() {
            carry %= per;
            continue;
        }
        let n_a = (q[1] - q[0]).cross(q[2] - q[0]).normalize_or_zero();
        if n_a == Vec3::ZERO {
            continue;
        }
        let mut k = 0u32;
        while carry >= per {
            carry -= per;
            k += 1;
            // A spread of spots over the triangle.
            let (u, v) = (((k as f32 * 0.618_034) % 1.0), ((k as f32 * 0.414_214 + 0.25) % 1.0));
            let (u, v) = if u + v > 1.0 { (1.0 - u, 1.0 - v) } else { (u, v) };
            let p = q[0] + (q[1] - q[0]) * u + (q[2] - q[0]) * v;
            if !(p.cmpge(near.min).all() && p.cmple(near.max).all()) {
                continue;
            }
            let local = b.inv.transform_point3(p);
            let d = probe.eval(local) * b.scale;
            if d.abs() > tol {
                continue;
            }
            let e = b.obj.field.cell_size() * 0.25;
            let g = Vec3::new(
                probe.eval(local + Vec3::X * e) - probe.eval(local - Vec3::X * e),
                probe.eval(local + Vec3::Y * e) - probe.eval(local - Vec3::Y * e),
                probe.eval(local + Vec3::Z * e) - probe.eval(local - Vec3::Z * e),
            );
            let n_b = (b_normal * g).normalize_or_zero();
            if n_a.dot(n_b) >= SAME_WAY_COS {
                flush += per;
                at += p;
                n_at += 1.0;
            }
        }
    }
    (flush >= 1e-4 && n_at >= 3.0).then(|| Flush { path: a.obj.path.clone(), other: b.obj.path.clone(), area: flush, at: at / n_at })
}
