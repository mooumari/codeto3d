//! Shared helpers for the integration tests: a small deterministic RNG and
//! random shape trees.
#![allow(dead_code)]

use codeto3d_core::bounds::{bounds, Aabb};
use codeto3d_core::ir::{Node, NodeKind as N};
use codeto3d_core::sdf::{compile_standalone, Sdf};
use glam::Vec3;

/// Small deterministic RNG (xorshift).
pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn f(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f()
    }
    pub fn v3(&mut self, lo: f32, hi: f32) -> [f32; 3] {
        [self.range(lo, hi), self.range(lo, hi), self.range(lo, hi)]
    }
    pub fn pick(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    pub fn chance(&mut self, p: f32) -> bool {
        self.f() < p
    }
}

pub fn smooth(r: &mut Rng) -> f32 {
    if r.chance(0.4) { 0.0 } else { r.range(0.01, 0.4) }
}

pub fn color(r: &mut Rng) -> String {
    format!("#{:06x}", r.next() & 0xff_ffff)
}

pub fn random_prim(r: &mut Rng) -> Node {
    let kind = match r.pick(11) {
        0 => N::Sphere { radius: r.range(0.1, 1.0) },
        1 => N::Box { size: r.v3(0.1, 1.5), round: if r.chance(0.5) { 0.0 } else { r.range(0.0, 0.1) } },
        2 => N::Cylinder { radius: r.range(0.1, 0.8), height: r.range(0.1, 1.5), round: r.range(0.0, 0.05) },
        3 => N::Capsule { from: r.v3(-0.8, 0.8), to: r.v3(-0.8, 0.8), radius: r.range(0.05, 0.4), radius_end: None },
        4 => N::Cone { bottom_radius: r.range(0.0, 0.8), top_radius: r.range(0.05, 0.8), height: r.range(0.1, 1.5) },
        5 => N::Torus { major_radius: r.range(0.2, 0.8), minor_radius: r.range(0.05, 0.3), arc_degrees: None },
        6 => N::Capsule {
            from: r.v3(-0.8, 0.8),
            to: r.v3(-0.8, 0.8),
            radius: r.range(0.05, 0.5),
            radius_end: Some(r.range(0.0, 0.5)),
        },
        7 => N::Torus {
            major_radius: r.range(0.2, 0.8),
            minor_radius: r.range(0.05, 0.3),
            arc_degrees: Some(r.range(10.0, 360.0)),
        },
        8 => {
            let center = [r.range(-0.3, 0.3), r.range(-0.3, 0.3)];
            N::Extrude { points: random_polygon(r, center, 0.8), depth: r.range(0.1, 1.2), round: r.range(0.0, 0.08) }
        }
        9 => {
            let size = r.range(0.2, 0.6);
            let center = [r.range(size, 0.8), r.range(-0.3, 0.3)];
            N::Revolve { points: random_polygon(r, center, size) }
        }
        _ => N::Ellipsoid { radii: r.v3(0.1, 0.9) },
    };
    named(r, kind)
}

/// A random simple polygon: corners at increasing angles around `center`, at most
/// `size` away from it (so revolve profiles centered at x >= size stay at r >= 0).
pub fn random_polygon(r: &mut Rng, center: [f32; 2], size: f32) -> Vec<[f32; 2]> {
    let n = 3 + r.pick(10);
    // Evenly spread angles with some jitter: gaps stay under 180 degrees, so the
    // polygon is star-shaped around `center`, and never crosses itself.
    let angles: Vec<f32> = (0..n).map(|i| (i as f32 + r.range(0.0, 0.4)) / n as f32 * std::f32::consts::TAU).collect();
    let mut pts: Vec<[f32; 2]> = Vec::with_capacity(n);
    for a in angles {
        let d = r.range(0.3, 1.0) * size;
        pts.push([center[0] + d * a.cos(), center[1] + d * a.sin()]);
    }
    if r.chance(0.5) {
        pts.reverse();
    }
    pts
}

/// Names are labels only; sometimes add one so the tape's pass-through is exercised.
pub fn named(r: &mut Rng, kind: N) -> Node {
    Node { name: r.chance(0.2).then(|| "part".to_string()), kind }
}

pub fn random_node(r: &mut Rng, depth: u32) -> Node {
    if depth == 0 || r.chance(0.25) {
        return random_prim(r);
    }
    let kid = |r: &mut Rng| Box::new(random_node(r, depth - 1));
    let kind = match r.pick(16) {
        14 => N::RadialRepeat { child: kid(r), count: 1 + r.pick(8) as u32 },
        15 => N::Slice { child: kid(r), normal: r.v3(-1.0, 1.0), offset: r.range(-0.4, 0.4) },
        0 | 1 => N::Union { children: (0..2 + r.pick(3)).map(|_| random_node(r, depth - 1)).collect(), smooth: smooth(r) },
        2 => N::Intersect { children: (0..2).map(|_| random_node(r, depth - 1)).collect(), smooth: smooth(r) },
        3 => N::Subtract { base: kid(r), cuts: (0..1 + r.pick(2)).map(|_| random_node(r, depth - 1)).collect(), smooth: smooth(r) },
        4 | 5 => N::Transform {
            child: kid(r),
            translate: Some(r.v3(-1.0, 1.0)),
            rotate: Some(r.v3(-180.0, 180.0)),
            scale: Some(if r.chance(0.5) { let s = r.range(0.4, 1.8); [s, s, s] } else { r.v3(0.4, 1.8) }),
        },
        6 => N::Mirror { child: kid(r), axes: ["x", "y", "z", "xz", "xyz"][r.pick(5)].to_string() },
        7 => N::Repeat {
            child: kid(r),
            spacing: r.v3(0.3, 1.2),
            count: [1 + r.pick(4) as u32, 1 + r.pick(3) as u32, 1 + r.pick(3) as u32],
        },
        8 => N::Twist { child: kid(r), degrees_per_unit: r.range(-300.0, 300.0) },
        9 => N::Bend { child: kid(r), degrees_per_unit: r.range(-150.0, 150.0) },
        10 => N::Round { child: kid(r), radius: r.range(0.0, 0.1) },
        11 => N::Shell { child: kid(r), thickness: r.range(0.02, 0.2) },
        12 => N::Displace { child: kid(r), amplitude: r.range(-0.15, 0.15), frequency: r.range(0.5, 6.0), seed: r.pick(100) as u32 },
        _ => N::Color { child: kid(r), color: color(r) },
    };
    named(r, kind)
}

/// A random tree that uses the same pieces several times: as they are, in other
/// colors, grown, as cuts and as paint regions (the tape works each out once).
pub fn reused_tree(r: &mut Rng) -> Sdf {
    let a = random_node(r, 3);
    let b = random_node(r, 3);
    let col = |r: &mut Rng, n: &Node| Node { name: None, kind: N::Color { child: Box::new(n.clone()), color: color(r) } };
    let mut children = vec![a.clone()];
    for _ in 0..2 + r.pick(3) {
        let kind = match r.pick(6) {
            0 => col(r, &a).kind,
            1 => N::Round { child: Box::new(col(r, &a)), radius: r.range(0.0, 0.08) },
            2 => N::Intersect { children: vec![col(r, &a), b.clone()], smooth: smooth(r) },
            3 => N::Subtract { base: Box::new(col(r, &b)), cuts: vec![a.clone()], smooth: smooth(r) },
            4 => N::Paint { child: Box::new(a.clone()), region: Box::new(col(r, &b)), blend: r.range(0.0, 0.05), feather: None, cover: false },
            _ => N::Transform { child: Box::new(col(r, &a)), translate: Some(r.v3(-0.5, 0.5)), rotate: None, scale: None },
        };
        children.push(Node { name: None, kind });
    }
    let node = Node { name: None, kind: N::Union { children, smooth: smooth(r) } };
    compile_standalone(&node, Vec3::new(0.5, 0.5, 0.5)).expect("reused tree must compile")
}

/// The shape's bounds, or a unit box when they are empty (everything cut away), so
/// tests always have finite space to sample.
pub fn test_bounds(sdf: &Sdf) -> Aabb {
    let b = bounds(sdf);
    if b.min.is_finite() && b.max.is_finite() && !b.is_empty() {
        b
    } else {
        Aabb::centered(Vec3::ONE)
    }
}

pub fn random_tree(r: &mut Rng) -> Sdf {
    let node = random_node(r, 4);
    compile_standalone(&node, Vec3::new(0.5, 0.5, 0.5)).expect("random tree must compile")
}

