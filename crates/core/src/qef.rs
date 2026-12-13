//! Quadratic error functions: sums of squared distances to planes.
//!
//! Used twice: dual contouring places each vertex where it best fits the
//! surface's tangent planes (which lands it on sharp edges and corners), and
//! mesh simplification uses the same quadrics to measure how far a collapse
//! moves the surface (Garland-Heckbert).

use glam::{DVec3, Vec3};

/// error(x) = xᵀAx - 2bᵀx + c, with A symmetric.
#[derive(Clone, Copy, Debug, Default)]
pub struct Qef {
    /// xx, xy, xz, yy, yz, zz
    pub a: [f64; 6],
    pub b: [f64; 3],
    pub c: f64,
    /// Total weight added, to turn the sum into a mean.
    pub w: f64,
}

impl Qef {
    /// Adds the squared distance to the plane through `p` with unit normal `n`.
    pub fn add_plane(&mut self, p: Vec3, n: Vec3, w: f64) {
        let n = n.as_dvec3();
        let d = n.dot(p.as_dvec3());
        let a = &mut self.a;
        a[0] += w * n.x * n.x;
        a[1] += w * n.x * n.y;
        a[2] += w * n.x * n.z;
        a[3] += w * n.y * n.y;
        a[4] += w * n.y * n.z;
        a[5] += w * n.z * n.z;
        self.b[0] += w * n.x * d;
        self.b[1] += w * n.y * d;
        self.b[2] += w * n.z * d;
        self.c += w * d * d;
        self.w += w;
    }

    pub fn add(&self, o: &Qef) -> Qef {
        let mut r = *self;
        for i in 0..6 {
            r.a[i] += o.a[i];
        }
        for i in 0..3 {
            r.b[i] += o.b[i];
        }
        r.c += o.c;
        r.w += o.w;
        r
    }

    fn mat(&self) -> [[f64; 3]; 3] {
        let a = &self.a;
        [[a[0], a[1], a[2]], [a[1], a[3], a[4]], [a[2], a[4], a[5]]]
    }

    pub fn eval(&self, x: DVec3) -> f64 {
        let m = self.mat();
        let ax = DVec3::new(
            m[0][0] * x.x + m[0][1] * x.y + m[0][2] * x.z,
            m[1][0] * x.x + m[1][1] * x.y + m[1][2] * x.z,
            m[2][0] * x.x + m[2][1] * x.y + m[2][2] * x.z,
        );
        (x.dot(ax) - 2.0 * x.dot(DVec3::from(self.b)) + self.c).max(0.0)
    }

    /// Minimizer closest to `around`. Directions in which the planes barely
    /// constrain the point (eigenvalues under `rel` times the largest) are left
    /// at `around`. This keeps flat regions from sliding and makes the solve
    /// stable when the planes are nearly parallel.
    pub fn solve(&self, around: DVec3, rel: f64) -> DVec3 {
        let m = self.mat();
        let (vals, vecs) = sym_eigen(m);
        let max = vals.iter().fold(0.0f64, |a, &v| a.max(v.abs()));
        if max <= 0.0 {
            return around;
        }
        // r = b - A·around
        let r = DVec3::from(self.b)
            - DVec3::new(
                m[0][0] * around.x + m[0][1] * around.y + m[0][2] * around.z,
                m[1][0] * around.x + m[1][1] * around.y + m[1][2] * around.z,
                m[2][0] * around.x + m[2][1] * around.y + m[2][2] * around.z,
            );
        let mut x = around;
        for k in 0..3 {
            if vals[k].abs() > rel * max {
                let v = DVec3::new(vecs[0][k], vecs[1][k], vecs[2][k]);
                x += v * (v.dot(r) / vals[k]);
            }
        }
        x
    }
}

/// Eigen decomposition of a symmetric 3x3 matrix (cyclic Jacobi).
/// Returns eigenvalues and eigenvectors as columns: vecs[i][k] is component i of vector k.
pub fn sym_eigen(mut a: [[f64; 3]; 3]) -> ([f64; 3], [[f64; 3]; 3]) {
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..24 {
        let off = a[0][1] * a[0][1] + a[0][2] * a[0][2] + a[1][2] * a[1][2];
        let diag = a[0][0] * a[0][0] + a[1][1] * a[1][1] + a[2][2] * a[2][2];
        if off <= 1e-24 * diag.max(1e-300) {
            break;
        }
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if a[p][q].abs() < 1e-300 {
                continue;
            }
            let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
            let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
            let t = if theta == 0.0 { 1.0 } else { t };
            let c = 1.0 / (t * t + 1.0).sqrt();
            let s = t * c;
            // A' = Jᵀ A J
            for k in 0..3 {
                let (akp, akq) = (a[k][p], a[k][q]);
                a[k][p] = c * akp - s * akq;
                a[k][q] = s * akp + c * akq;
            }
            for k in 0..3 {
                let (apk, aqk) = (a[p][k], a[q][k]);
                a[p][k] = c * apk - s * aqk;
                a[q][k] = s * apk + c * aqk;
            }
            for row in v.iter_mut() {
                let (vkp, vkq) = (row[p], row[q]);
                row[p] = c * vkp - s * vkq;
                row[q] = s * vkp + c * vkq;
            }
        }
    }
    ([a[0][0], a[1][1], a[2][2]], v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_of_three_planes() {
        let mut q = Qef::default();
        let c = Vec3::new(0.3, -0.2, 0.5);
        q.add_plane(c, Vec3::X, 1.0);
        q.add_plane(c, Vec3::Y, 1.0);
        q.add_plane(c, Vec3::Z, 1.0);
        let x = q.solve(DVec3::ZERO, 1e-3);
        assert!((x - c.as_dvec3()).length() < 1e-9, "{x}");
        assert!(q.eval(x) < 1e-12);
    }

    #[test]
    fn edge_keeps_free_axis_at_hint() {
        let mut q = Qef::default();
        let n1 = Vec3::new(1.0, 1.0, 0.0).normalize();
        let n2 = Vec3::new(1.0, -1.0, 0.0).normalize();
        q.add_plane(Vec3::new(1.0, 0.0, 0.0), n1, 1.0);
        q.add_plane(Vec3::new(1.0, 0.0, 0.0), n2, 1.0);
        let x = q.solve(DVec3::new(0.0, 0.0, 0.7), 1e-3);
        assert!((x - DVec3::new(1.0, 0.0, 0.7)).length() < 1e-9, "{x}");
    }

    #[test]
    fn eigen_reconstructs() {
        let m = [[4.0, 1.0, -2.0], [1.0, 3.0, 0.5], [-2.0, 0.5, 1.0]];
        let (vals, v) = sym_eigen(m);
        for i in 0..3 {
            for j in 0..3 {
                let s: f64 = (0..3).map(|k| v[i][k] * vals[k] * v[j][k]).sum();
                assert!((s - m[i][j]).abs() < 1e-9);
            }
        }
    }
}
