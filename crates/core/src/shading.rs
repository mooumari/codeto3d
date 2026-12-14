//! Shading normals for export.
//!
//! Smooth surfaces should shade smoothly and sharp edges should stay crisp. A
//! vertex sitting on a sharp edge gets one copy per side, each with that side's
//! normal. Edges are sharp when the triangles on either side meet at more than
//! `CREASE_DEGREES`. Vertices on no sharp edge keep the field's normal, which
//! is more accurate than averaging triangles.
//!
//! Vertices on a border between materials are split the same way, so each
//! material's triangles get their own color there instead of bleeding into
//! their neighbors.

use glam::Vec3;

use crate::mesh::{Field, Mesh};

pub const CREASE_DEGREES: f32 = 50.0;
/// In a mesh made exactly, sides meeting at more than this are a sharp edge
/// (a post's prism has 24 sides or more: 15 degrees apart at most).
const EXACT_SMOOTH_DEGREES: f32 = 18.0;

/// A flat triangle facing more than this away from its vertex's normal gets a
/// copy of the vertex with its own normal: on a flat face any lean shows.
const DETACH_FLAT_DEGREES: f32 = 5.0;
/// A triangle is flat when the field's normal near its corner is within this
/// of its own direction (cosine of 2°).
const FLAT_DOT: f32 = 0.9994;

/// A triangle whose field normal (near a corner) is within this of its own
/// direction (cosine of 30°) is sure which side of an edge it is on.
/// Two triangles both on flat faces meet at a sharp edge from this bend on.
const FLAT_CREASE_DEGREES: f32 = 8.0;
const SURE_DOT: f32 = 0.866;

pub fn split_creases(mesh: &Mesh) -> Mesh {
    split_creases_map(mesh, None, false).0
}

/// Like [`split_creases`], also returning the original vertex of every output vertex.
///
/// With the `field` the mesh was made from, sharpness is judged on the true
/// surface: each triangle corner gets the field's normal measured a little way
/// into that triangle, and two triangles are on different sides of a sharp edge
/// when those normals disagree. Each side's normal is the average of its corner
/// normals. Without the field, triangles' own normals are used, which misjudges
/// long thin triangles reaching away from a small rounded edge.
///
/// A mesh made `exact`ly from flat sides is judged by its triangles' own
/// directions (each lies on its side; a post's sides are within a few
/// degrees of round): a sample by the corner of a thin one can land on the
/// edge where a rail meets a leg, and glue the leg's shading to the rail's.
pub fn split_creases_map(mesh: &Mesh, field: Option<&Field>, exact: bool) -> (Mesh, Vec<u32>) {
    let nv = mesh.positions.len();
    let tri: Vec<[u32; 3]> = mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let pos = |i: u32| Vec3::from(mesh.positions[i as usize]);
    // Area-weighted face normals.
    let fnorm: Vec<Vec3> = tri.iter().map(|t| (pos(t[1]) - pos(t[0])).cross(pos(t[2]) - pos(t[0]))).collect();
    // Corner normals from the field (triangle f, corner k at index f * 3 + k).
    let corner_info: Option<(Vec<Vec3>, Vec<bool>)> = field.filter(|_| !exact).map(|f| {
        let h = f.cell_size();
        let e = h * 0.05;
        let mut pts = Vec::with_capacity(tri.len() * 18);
        for t in &tri {
            let c = (pos(t[0]) + pos(t[1]) + pos(t[2])) / 3.0;
            for &v in t {
                let p = pos(v);
                let to = c - p;
                let q = p + to.normalize_or_zero() * (to.length() * 0.5).min(h * 0.5);
                for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                    pts.push(q + axis * e);
                    pts.push(q - axis * e);
                }
            }
        }
        // And halfway from each triangle's middle to its corners, to tell
        // triangles on flat faces (below; the middle alone would pass any
        // small triangle on a curve).
        let corners = pts.len();
        for t in &tri {
            let c = (pos(t[0]) + pos(t[1]) + pos(t[2])) / 3.0;
            for &v in t {
                let q = (c + pos(v)) * 0.5;
                for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                    pts.push(q + axis * e);
                    pts.push(q - axis * e);
                }
            }
        }
        let mut d = vec![0.0; pts.len()];
        f.probe().eval_many(&pts, &mut d);
        let grad = |g: &[f32]| Vec3::new(g[0] - g[1], g[2] - g[3], g[4] - g[5]).normalize_or_zero();
        let mid_flat: Vec<bool> = d[corners..]
            .chunks_exact(18)
            .enumerate()
            .map(|(f, g)| {
                let own = fnorm[f].normalize_or_zero();
                own != Vec3::ZERO && g.chunks_exact(6).all(|g| grad(g).dot(own) >= FLAT_DOT)
            })
            .collect();
        let cn: Vec<Vec3> = d[..corners]
            .chunks_exact(6)
            .enumerate()
            .map(|(i, g)| {
                let n = grad(g);
                if n == Vec3::ZERO || !n.is_finite() { fnorm[i / 3].normalize_or_zero() } else { n }
            })
            .collect();
        (cn, mid_flat)
    });
    let (corner_n, mid_flat) = match corner_info {
        Some((c, m)) => (Some(c), m),
        None => (None, Vec::new()),
    };
    // The angle of face f at its corner v.
    let corner_angle = |f: usize, v: u32| -> f32 {
        let t = tri[f];
        let k = t.iter().position(|&w| w == v).unwrap_or(0);
        let (a, b) = (pos(t[(k + 1) % 3]) - pos(v), pos(t[(k + 2) % 3]) - pos(v));
        a.angle_between(b)
    };
    // The normal used to judge sharpness for face f at vertex v.
    let judge = |f: usize, v: u32| -> Vec3 {
        match &corner_n {
            Some(cn) => cn[f * 3 + tri[f].iter().position(|&w| w == v).unwrap_or(0)],
            None => fnorm[f].normalize_or_zero(),
        }
    };
    let cos_limit = CREASE_DEGREES.to_radians().cos();
    // An exact mesh's sides meet smoothly only on a post made as a prism
    // (its sides 15 degrees apart at most): a rail meeting a post at 41
    // degrees took the post's shading.
    let cos_join = if exact { EXACT_SMOOTH_DEGREES.to_radians().cos() } else { cos_limit };
    let cos_flat = FLAT_CREASE_DEGREES.to_radians().cos();
    let detach_flat = DETACH_FLAT_DEGREES.to_radians().cos();
    let cos_limit_near = DETACH_FLAT_DEGREES.to_radians().cos();
    let tri_mat = mesh.triangle_materials();
    // Sides of sharp color borders split like materials.
    let region = |f: u32| mesh.face_regions.get(f as usize).copied().unwrap_or(0);
    let mut probe = field.map(|f| f.probe());
    let h = field.map(|f| f.cell_size()).unwrap_or(0.0);

    // Faces around each vertex (CSR).
    let mut start = vec![0u32; nv + 1];
    for t in &tri {
        for &v in t {
            start[v as usize + 1] += 1;
        }
    }
    for i in 0..nv {
        start[i + 1] += start[i];
    }
    let mut fill = start.clone();
    let mut around = vec![0u32; tri.len() * 3];
    for (f, t) in tri.iter().enumerate() {
        for &v in t {
            around[fill[v as usize] as usize] = f as u32;
            fill[v as usize] += 1;
        }
    }
    // Vertices on a color border: their faces span more than one region.
    let on_region_border: Vec<bool> = (0..nv)
        .map(|v| {
            let fs = &around[start[v] as usize..start[v + 1] as usize];
            fs.iter().any(|&f| region(f) != region(fs[0]))
        })
        .collect();

    let mut indices = mesh.indices.clone();
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(nv);
    let mut colors = mesh.colors.clone();
    let mut materials = mesh.materials.clone();
    // Extra copies of split vertices: (source vertex, normal, color, material).
    let mut extra: Vec<(u32, Vec3, [f32; 3], u32)> = Vec::new();
    let mut group = Vec::new();
    let mut parent = Vec::new();
    let mut geo = Vec::new();
    let mut dirs: Vec<Vec3> = Vec::new();
    let mut sums: Vec<Vec3> = Vec::new();
    let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
    for v in 0..nv {
        let fs = &around[start[v] as usize..start[v + 1] as usize];
        // Union faces around v that share an edge (v, w) and meet smoothly.
        parent.clear();
        parent.extend(0..fs.len());
        geo.clear();
        geo.extend(0..fs.len());
        fn find(p: &mut [usize], mut x: usize) -> usize {
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        // Each triangle's direction at v: its field normal near this corner, or
        // its own direction when the two disagree (a thin sliver along a sharp
        // edge, whose sample lands on the edge itself and points between sides).
        dirs.clear();
        dirs.extend(fs.iter().map(|&f| {
            let own = fnorm[f as usize].normalize_or_zero();
            // A triangle on a flat face (by its middle): its own direction. On
            // a long thin one the corner sample can land by the face's edge,
            // pointing between two sides, and glue them together.
            if mid_flat.get(f as usize).copied().unwrap_or(false) {
                return own;
            }
            let n = judge(f as usize, v as u32);
            if n.dot(own) >= SURE_DOT { n } else { own }
        }));
        // Join neighbors that meet smoothly, most alike first. Two groups only
        // join when their average directions agree too, so a triangle halfway
        // between two sides (a bevel on a sharp edge) cannot glue them together.
        pairs.clear();
        for i in 0..fs.len() {
            for j in i + 1..fs.len() {
                let (ti, tj) = (tri[fs[i] as usize], tri[fs[j] as usize]);
                if ti.iter().any(|&w| w != v as u32 && tj.contains(&w)) {
                    let d = dirs[i].dot(dirs[j]);
                    // Two flat faces meet at a sharp edge from a smaller bend
                    // (a low roof's ridge): no curve lies between them.
                    let both_flat = mid_flat.get(fs[i] as usize).copied().unwrap_or(false) && mid_flat.get(fs[j] as usize).copied().unwrap_or(false);
                    if d >= cos_join && !(both_flat && d < cos_flat) {
                        pairs.push((d, i, j));
                    }
                }
            }
        }
        pairs.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        sums.clear();
        sums.extend_from_slice(&dirs);
        for &(_, i, j) in pairs.iter() {
            let (a, b) = (find(&mut geo, i), find(&mut geo, j));
            if a != b {
                if sums[a].normalize_or_zero().dot(sums[b].normalize_or_zero()) < cos_join {
                    continue;
                }
                geo[a] = b;
                let sa = sums[a];
                sums[b] += sa;
            }
            if tri_mat[fs[i] as usize] == tri_mat[fs[j] as usize] && region(fs[i]) == region(fs[j]) {
                let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                parent[a] = b;
            }
        }
        group.clear();
        for i in 0..fs.len() {
            group.push(find(&mut parent, i));
        }
        let mut roots: Vec<usize> = group.clone();
        roots.sort_unstable();
        roots.dedup();
        if roots.is_empty() {
            normals.push(mesh.normals[v]);
        }
        let geo_roots = {
            let mut g: Vec<usize> = (0..fs.len()).map(|i| find(&mut geo, i)).collect();
            g.sort_unstable();
            g.dedup();
            g.len()
        };
        for (k, &r) in roots.iter().enumerate() {
            let idx = if k == 0 { v as u32 } else { (nv + extra.len()) as u32 };
            let member = group.iter().position(|&g| g == r).unwrap();
            let n = if geo_roots == 1 {
                let field = Vec3::from(mesh.normals[v]);
                let avg: Vec3 = fs.iter().map(|&f| fnorm[f as usize]).sum::<Vec3>().normalize_or_zero();
                // All on one flat face (each triangle's middle agrees with its
                // own direction, and they agree with each other): the face's
                // direction. The field at a corner near the face's edge leans.
                let one_face = !mid_flat.is_empty()
                    && fs.iter().all(|&f| mid_flat[f as usize] && fnorm[f as usize].normalize_or_zero().dot(avg) >= FLAT_DOT);
                // (An exact mesh: its triangles all in one plane. A post's
                // top flush with a rail's showed as a ring: the field's
                // normal on the post's rim leans.)
                let one_face = one_face || (exact && fs.iter().all(|&f| fnorm[f as usize].normalize_or_zero().dot(avg) >= FLAT_DOT));
                // Trust the field normal unless the triangles disagree with it badly.
                if one_face || field.dot(avg) <= 0.5 { avg } else { field }
            } else {
                // One side of a sharp edge: the average of its corner normals.
                let gr = find(&mut geo, member);
                match &corner_n {
                    // A triangle whose middle lies on a flat face counts with
                    // its own direction: its corner sample can land almost on
                    // the face's edge on a long thin triangle and lean toward
                    // the next face, which smeared a bar's long sides.
                    Some(_) => (0..fs.len())
                        .filter(|&i| find(&mut geo, i) == gr)
                        // Weighed by size, so a tiny cut-off corner cannot pull a big face.
                        .map(|i| {
                            let f = fnorm[fs[i] as usize];
                            if mid_flat[fs[i] as usize] { f } else { dirs[i] * f.length() }
                        })
                        .sum::<Vec3>()
                        .normalize_or_zero(),
                    // An exact mesh: each side by its angle at the corner (by
                    // size, one long sliver up a post's side outweighed the
                    // side next to it, and the post's shading leaned: slanted
                    // stripes where rails meet round legs).
                    None if exact => (0..fs.len())
                        .filter(|&i| find(&mut geo, i) == gr)
                        .map(|i| fnorm[fs[i] as usize].normalize_or_zero() * corner_angle(fs[i] as usize, v as u32))
                        .sum::<Vec3>()
                        .normalize_or_zero(),
                    None => (0..fs.len())
                        .filter(|&i| find(&mut geo, i) == gr)
                        .map(|i| fnorm[fs[i] as usize])
                        .sum::<Vec3>()
                        .normalize_or_zero(),
                }
            };
            // Flat triangles have no direction; fall back to the field's normal.
            let n = if n == Vec3::ZERO { Vec3::from(mesh.normals[v]) } else { n };
            // This copy's material, and a color from that material's side.
            let m = tri_mat[fs[member] as usize];
            let mut color = mesh.colors[v];
            let regions_here = fs.iter().any(|&f| region(f) != region(fs[0]));
            if regions_here {
                // On a color border: the field's color on this side, sampled at
                // the middle of each of its triangles (each lies wholly on this
                // side; a point near v could land on the border line itself).
                // The sample closest to this side's own (off-border) vertices
                // wins; a small patch with none averages them.
                let faces: Vec<u32> = fs.iter().zip(&group).filter(|(_, g)| **g == r).map(|(&f, _)| f).collect();
                let p = pos(v as u32);
                // This side's own vertices (off the border), nearest first.
                let mut inner: Vec<(f32, Vec3)> = faces
                    .iter()
                    .flat_map(|&f| tri[f as usize])
                    .filter(|&w| w != v as u32 && !on_region_border[w as usize])
                    .map(|w| (pos(w).distance_squared(p), Vec3::from(mesh.colors[w as usize])))
                    .collect();
                inner.sort_by(|a, b| a.0.total_cmp(&b.0));
                if let Some(pr) = probe.as_mut() {
                    let samples: Vec<Vec3> = faces
                        .iter()
                        .map(|&f| {
                            let t = tri[f as usize];
                            Vec3::from(pr.sample((pos(t[0]) + pos(t[1]) + pos(t[2])) / 3.0).c)
                        })
                        .collect();
                    let best = match inner.first() {
                        None => samples.iter().sum::<Vec3>() / samples.len() as f32,
                        Some(&(_, reference)) => {
                            let best = *samples.iter().min_by(|a, b| a.distance_squared(reference).total_cmp(&b.distance_squared(reference))).unwrap();
                            // Slivers hugging the border can all sample the
                            // other side: then the nearest own vertex is closer
                            // to the truth.
                            if crate::simplify::color_jump(best.into(), reference.into()) { reference } else { best }
                        }
                    };
                    color = best.into();
                }
            } else if mesh.materials[v] != m {
                let same_side = fs
                    .iter()
                    .zip(&group)
                    .filter(|(_, g)| **g == r)
                    .flat_map(|(&f, _)| tri[f as usize])
                    .find(|&w| w != v as u32 && mesh.materials[w as usize] == m);
                if let Some(w) = same_side {
                    color = mesh.colors[w as usize];
                } else if let Some(pr) = probe.as_mut() {
                    // Every corner here sits on the border (a thin strip of this
                    // side): the field's color inside this side's triangles, where
                    // it shows this material (a gold edge's color stayed and
                    // colored the dark side gold up to it).
                    let (mut sum, mut n) = (Vec3::ZERO, 0);
                    for (&f, _) in fs.iter().zip(&group).filter(|(_, g)| **g == r) {
                        let t = tri[f as usize];
                        let s = pr.sample((pos(t[0]) + pos(t[1]) + pos(t[2])) / 3.0);
                        if s.m == m {
                            sum += s.c;
                            n += 1;
                        }
                    }
                    if n > 0 {
                        color = (sum / n as f32).into();
                    }
                }
            }
            if k == 0 {
                normals.push(n.into());
                colors[v] = color;
                materials[v] = m;
            } else {
                extra.push((v as u32, n, color, m));
                for (i, &f) in fs.iter().enumerate() {
                    if group[i] == r {
                        for c in 0..3 {
                            if mesh.indices[f as usize * 3 + c] == v as u32 {
                                indices[f as usize * 3 + c] = idx;
                            }
                        }
                    }
                }
            }
            // A long flat triangle (the field near its corner agrees with its own
            // direction) leaning away from this copy's normal would shade as a
            // smear across its whole length: a long flat triangle reaching from
            // a small rounded edge. It gets its own copy, shared with others
            // facing its way. (Curved triangles keep the smooth normal.)
            if corner_n.is_some() {
                let p = pos(v as u32);
                let long = |f: u32| tri[f as usize].iter().any(|&w| pos(w).distance(p) > 3.0 * h);
                // Flat: the field near each of its corners agrees with its own direction.
                let flat = |f: u32| {
                    let own = fnorm[f as usize].normalize_or_zero();
                    corner_n.as_ref().is_some_and(|cn| (0..3).all(|k| cn[f as usize * 3 + k].dot(own) >= FLAT_DOT))
                };
                let leans = |i: usize| dirs[i].dot(n) < detach_flat && long(fs[i]) && flat(fs[i]);
                let mut away: Vec<usize> = (0..fs.len()).filter(|&i| group[i] == r && leans(i)).collect();
                while let Some(&i0) = away.first() {
                    let d0 = dirs[i0];
                    let (same, rest): (Vec<usize>, Vec<usize>) = away.iter().partition(|&&i| i == i0 || dirs[i].dot(d0) >= cos_limit_near);
                    away = rest;
                    let cn = same.iter().map(|&i| dirs[i]).sum::<Vec3>().normalize_or_zero();
                    if cn == Vec3::ZERO {
                        continue;
                    }
                    let idx = (nv + extra.len()) as u32;
                    extra.push((v as u32, cn, color, m));
                    for &i in &same {
                        let f = fs[i] as usize;
                        for c in 0..3 {
                            if mesh.indices[f * 3 + c] == v as u32 {
                                indices[f * 3 + c] = idx;
                            }
                        }
                    }
                }
            }
        }
    }
    let mut res = Mesh {
        positions: mesh.positions.clone(),
        normals,
        colors,
        materials,
        indices,
        face_materials: tri_mat,
        face_regions: mesh.face_regions.clone(),
    };
    let mut source: Vec<u32> = (0..nv as u32).collect();
    for (src, n, c, m) in extra {
        res.positions.push(mesh.positions[src as usize]);
        res.normals.push(n.into());
        res.colors.push(c);
        res.materials.push(m);
        source.push(src);
    }
    (res, source)
}
