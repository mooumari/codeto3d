//! Bigger cells where the surface is flat: an adaptive grid made from a fine one.
//!
//! Automatic detail makes a whole object with small cells when a few parts of
//! it are thin (a slot between two keys, a hair-thin rim). Everywhere else those
//! small cells only make triangles that simplification then spends minutes
//! taking out again (a clockwork owl: 3.7 million). Here, after meshing, blocks
//! of 2, 4 or 8 cells a side whose surface is one flat-enough sheet are merged
//! into one cell with one vertex, as an octree would have made them (dual
//! contouring on an octree, Ju et al. 2002). The mesh is still the small
//! cells' mesh, only with each merged block's vertices made one, so it has no
//! cracks where big cells meet small ones.
//!
//! A block merges (level by level: 2 cells a side from single cells, 4 from
//! merged blocks of 2, ...) only when
//! - each of its cells holds one sheet, all of one material and color, with
//!   normals within `MERGE_DEGREES` of their mean (thin walls, edges, corners
//!   and color borders stay small);
//! - its corners' signs pass the topology test of Ju et al. (the merged cell
//!   has one sheet, and every edge, face and the middle of the block agrees
//!   with its corners), so no hole closes and no piece vanishes.
//! Then every triangle the merging changed is checked against the field: on
//! the surface within `NEAR` of a cell and facing as the field does within
//! `MERGE_DEGREES`, and no edge used by more than two triangles. A block that
//! fails is split into the blocks it was merged from (and those into cells),
//! until all pass.

use std::collections::HashMap;

use glam::Vec3;

use crate::mesh::{split_quad, Field, Mesh};
use crate::par::par_map_init;
use crate::qef::Qef;

/// A cell the surface passes through (see `mesh::Cell`).
pub(crate) struct CellInfo {
    pub cell: [u32; 3],
    /// Its first vertex in the mesh.
    pub first: u32,
    /// How many vertices (sheets) it has.
    pub verts: u8,
    /// Which corners are inside (bit `x + 2y + 4z`).
    pub mask: u8,
}

/// The most the normals in a merged block may turn from their mean, and the
/// most a changed triangle may face away from the field.
const MERGE_DEGREES: f32 = 10.0;
/// How far (in cells) a changed triangle may lie off the surface: well under
/// simplification's tolerance (a quarter cell), which then has the rest.
const NEAR: f32 = 0.1;
/// Rounds of checking before failing blocks go straight back to single cells.
const SPLIT_ROUNDS: usize = 4;

/// Directions for a normal from four points (as `Probe::normal`).
const TETRA: [Vec3; 4] = [Vec3::new(1.0, -1.0, -1.0), Vec3::new(-1.0, -1.0, 1.0), Vec3::new(-1.0, 1.0, -1.0), Vec3::ONE];

struct Block {
    /// The small cells' vertices in it.
    verts: Vec<u32>,
    /// The blocks one level down it was merged from (none for level 1).
    children: Vec<u32>,
    /// Where its merged vertex goes, and the normal there.
    pos: Vec3,
    normal: Vec3,
}

/// Merges flat blocks of cells (see the module notes) and sets `mesh.indices`
/// from `quads` (one per crossing edge, over the small cells' vertices).
/// Vertices no triangle uses any more are dropped.
pub(crate) fn merge(mesh: &mut Mesh, cells: &[CellInfo], quads: &[[u32; 4]], field: &Field, levels: u32) {
    let watch = crate::Watch::start();
    let h = field.cell_size();
    let origin = field.origin();
    let n_fine = mesh.positions.len() as u32;
    let by_cell: HashMap<[u32; 3], u32> = cells.iter().enumerate().map(|(i, c)| (c.cell, i as u32)).collect();
    let cos_merge = MERGE_DEGREES.to_radians().cos();

    // The signs at the small cells' corners over a block (k cells a side, from
    // small cell `lo`): from the cells the surface passes through, then spread
    // through the cells it does not (all their corners alike). None if some
    // corner stays unknown.
    let signs = |lo: [u32; 3], k: u32| -> Option<Vec<bool>> {
        let s = (k + 1) as usize;
        let at = |x: u32, y: u32, z: u32| x as usize + s * (y as usize + s * z as usize);
        let mut known: Vec<Option<bool>> = vec![None; s * s * s];
        let mut empty = Vec::new();
        for z in 0..k {
            for y in 0..k {
                for x in 0..k {
                    match by_cell.get(&[lo[0] + x, lo[1] + y, lo[2] + z]) {
                        Some(&ci) => {
                            let m = cells[ci as usize].mask;
                            for c in 0..8u32 {
                                known[at(x + (c & 1), y + ((c >> 1) & 1), z + ((c >> 2) & 1))] = Some(m & (1 << c) != 0);
                            }
                        }
                        None => empty.push([x, y, z]),
                    }
                }
            }
        }
        loop {
            let mut changed = false;
            for &[x, y, z] in &empty {
                let corners = (0..8u32).map(|c| at(x + (c & 1), y + ((c >> 1) & 1), z + ((c >> 2) & 1)));
                let Some(v) = corners.clone().find_map(|i| known[i]) else { continue };
                for i in corners {
                    if known[i].is_none() {
                        known[i] = Some(v);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        known.into_iter().collect()
    };

    // Ju et al.'s test on a block's corners, edge middles, face middles and
    // middle (the signs at every half block).
    let safe = |sg: &[bool], k: u32| -> bool {
        let s = (k + 1) as usize;
        let half = (k / 2) as usize;
        let at = |i: usize, j: usize, l: usize| sg[i * half + s * (j * half + s * l * half)];
        // The merged cell: not all alike (the sheet would vanish), one sheet,
        // and no face with four crossings (two sheets meeting there).
        let v: [f32; 8] = std::array::from_fn(|c| if at((c & 1) * 2, ((c >> 1) & 1) * 2, ((c >> 2) & 1) * 2) { -1.0 } else { 1.0 });
        if v.iter().all(|&x| x == v[0]) {
            return false;
        }
        for a in 0..3 {
            let (u, w) = ((a + 1) % 3, (a + 2) % 3);
            for side in 0..2 {
                let q = |bu: usize, bw: usize| v[(side << a) | (bu << u) | (bw << w)] < 0.0;
                let crossings = (q(0, 0) != q(1, 0)) as u8 + (q(1, 0) != q(1, 1)) as u8 + (q(1, 1) != q(0, 1)) as u8 + (q(0, 1) != q(0, 0)) as u8;
                if crossings == 4 {
                    return false;
                }
            }
        }
        if crate::mesh::cell_sheets(&v).1 != 1 {
            return false;
        }
        // Every point of the 3x3x3 lattice: where all the corners of the
        // smallest edge, face or block holding it agree, it must agree too.
        for l in 0..3 {
            for j in 0..3 {
                for i in 0..3 {
                    let mid = [i, j, l];
                    let span: Vec<[usize; 2]> = mid.iter().map(|&m| if m == 1 { [0, 2] } else { [m, m] }).collect();
                    let mut first = None;
                    let mut alike = true;
                    for &x in &span[0] {
                        for &y in &span[1] {
                            for &z in &span[2] {
                                let sgn = at(x, y, z);
                                match first {
                                    None => first = Some(sgn),
                                    Some(f) if f != sgn => alike = false,
                                    _ => {}
                                }
                            }
                        }
                    }
                    if alike && first != Some(at(i, j, l)) {
                        return false;
                    }
                }
            }
        }
        true
    };

    // Level by level: blocks of 2 from cells, of 4 from blocks of 2, ...
    let mut blocks: Vec<Block> = Vec::new();
    // Per level, the merged blocks by key; and the keys holding any surface.
    let mut merged_at: HashMap<[u32; 3], u32> = HashMap::new();
    for level in 1..=levels {
        let k = 1u32 << level;
        let mut groups: HashMap<[u32; 3], Vec<u32>> = HashMap::new();
        for (i, c) in cells.iter().enumerate() {
            groups.entry(c.cell.map(|x| x >> level)).or_default().push(i as u32);
        }
        let mut keys: Vec<[u32; 3]> = groups.keys().copied().collect();
        keys.sort_unstable_by_key(|k| (k[2], k[1], k[0]));
        let below = std::mem::take(&mut merged_at);
        // Each candidate: its children (merged blocks one level down) must
        // cover every part of it the surface passes through.
        let found = par_map_init(&keys, || field.probe(), |probe, key| -> Option<(Vec<u32>, Vec<u32>, Vec3, Vec3)> {
            let members = &groups[key];
            let mut children = Vec::new();
            if level > 1 {
                let mut child_keys: Vec<[u32; 3]> = members.iter().map(|&ci| cells[ci as usize].cell.map(|x| x >> (level - 1))).collect();
                child_keys.sort_unstable();
                child_keys.dedup();
                for ck in child_keys {
                    children.push(*below.get(&ck)?);
                }
            }
            let mut verts = Vec::with_capacity(members.len());
            for &ci in members {
                let c = &cells[ci as usize];
                if c.verts != 1 {
                    return None;
                }
                verts.push(c.first);
            }
            let v0 = verts[0] as usize;
            let (m0, c0) = (mesh.materials[v0], mesh.colors[v0]);
            let mut sum = Vec3::ZERO;
            for &v in &verts {
                let v = v as usize;
                if mesh.materials[v] != m0 {
                    return None;
                }
                if !crate::simplify::same_color(mesh.colors[v], c0) {
                    return None;
                }
                sum += Vec3::from(mesh.normals[v]);
            }
            let n = sum.normalize_or_zero();
            if n == Vec3::ZERO || verts.iter().any(|&v| Vec3::from(mesh.normals[v as usize]).dot(n) < cos_merge) {
                return None;
            }
            let lo = key.map(|x| x * k);
            if !safe(&signs(lo, k)?, k) {
                return None;
            }
            // Where the planes through its vertices meet best (on a flat
            // stretch: the plane, near their middle), inside the block, then
            // onto the surface.
            let mut q = Qef::default();
            let mut mass = Vec3::ZERO;
            for &v in &verts {
                let p = Vec3::from(mesh.positions[v as usize]);
                q.add_plane(p, Vec3::from(mesh.normals[v as usize]), 1.0);
                mass += p;
            }
            let mass = mass / verts.len() as f32;
            let bmin = origin + Vec3::new(lo[0] as f32, lo[1] as f32, lo[2] as f32) * h;
            let bmax = bmin + Vec3::splat(k as f32 * h);
            let mut p = q.solve(mass.as_dvec3(), 0.02).as_vec3().clamp(bmin, bmax);
            for _ in 0..2 {
                let d = probe.eval(p);
                let g = probe.normal(p, h * 0.05);
                p = (p - g * d).clamp(bmin, bmax);
            }
            Some((verts, children, p, n))
        });
        let mut any = false;
        for (key, f) in keys.iter().zip(found) {
            let Some((verts, children, pos, normal)) = f else { continue };
            merged_at.insert(*key, blocks.len() as u32);
            blocks.push(Block { verts, children, pos, normal });
            any = true;
        }
        if !any {
            break;
        }
    }
    if blocks.is_empty() {
        for &q in quads {
            mesh.indices.extend_from_slice(&split_quad(&mesh.positions, q));
        }
        return;
    }
    // One vertex per block (after the small cells' ones), with the field's
    // color and material there.
    {
        let samples = par_map_init(&blocks, || field.probe(), |probe, b| probe.sample(b.pos));
        for (b, s) in blocks.iter().zip(samples) {
            mesh.positions.push(b.pos.into());
            mesh.normals.push(b.normal.into());
            mesh.colors.push(s.c.into());
            mesh.materials.push(s.m);
        }
    }
    let vertex = |b: u32| n_fine + b;
    // The blocks in use: those not merged into a bigger one.
    let mut parent = vec![u32::MAX; blocks.len()];
    for (i, b) in blocks.iter().enumerate() {
        for &c in &b.children {
            parent[c as usize] = i as u32;
        }
    }
    let mut active: Vec<bool> = parent.iter().map(|&p| p == u32::MAX).collect();
    // Each small vertex to its block's vertex.
    let mut rep: Vec<u32> = (0..mesh.positions.len() as u32).collect();
    for (i, b) in blocks.iter().enumerate() {
        if active[i] {
            for &v in &b.verts {
                rep[v as usize] = vertex(i as u32);
            }
        }
    }
    // The quads around each small vertex.
    let mut start = vec![0u32; n_fine as usize + 1];
    for q in quads {
        for &v in q {
            start[v as usize + 1] += 1;
        }
    }
    for i in 0..n_fine as usize {
        start[i + 1] += start[i];
    }
    let mut around = vec![0u32; start[n_fine as usize] as usize];
    {
        let mut fill = start.clone();
        for (qi, q) in quads.iter().enumerate() {
            for &v in q {
                around[fill[v as usize] as usize] = qi as u32;
                fill[v as usize] += 1;
            }
        }
    }
    let quads_of = |v: u32| &around[start[v as usize] as usize..start[v as usize + 1] as usize];
    let cos_face = MERGE_DEGREES.to_radians().cos();
    let near = NEAR * h;
    let e = h * 0.05;
    let merged = |t: &[u32]| t.iter().any(|&v| v >= n_fine);
    // Per quad its triangles (none, one or two), as the blocks are now.
    let mut qt: Vec<([u32; 6], u8)> = vec![([0; 6], 0); quads.len()];
    // Uses of each edge at a merged vertex, and triangles by their corners:
    // an edge used three times, or two triangles over the same corners, is a
    // place where the surface would touch itself.
    let mut uses: HashMap<(u32, u32), u32> = HashMap::new();
    let mut sets: HashMap<[u32; 3], u32> = HashMap::new();
    let key = |t: &[u32]| {
        let mut s = [t[0], t[1], t[2]];
        s.sort_unstable();
        s
    };
    let count = |t: &[u32], by: i32, uses: &mut HashMap<(u32, u32), u32>, sets: &mut HashMap<[u32; 3], u32>| {
        if !merged(t) {
            return;
        }
        for i in 0..3 {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            let u = uses.entry((a.min(b), a.max(b))).or_insert(0);
            *u = (*u as i32 + by) as u32;
        }
        let s = sets.entry(key(t)).or_insert(0);
        *s = (*s as i32 + by) as u32;
    };
    // (A triangle's verdict on the field depends on its corners only: kept.)
    let mut verdict: HashMap<[u32; 3], bool> = HashMap::new();
    let mut dirty: Vec<u32> = (0..quads.len() as u32).collect();
    let mut stamp = vec![0usize; quads.len()];
    let mut round = 0;
    loop {
        round += 1;
        for &qi in &dirty {
            let (old, n) = qt[qi as usize];
            for t in old[..n as usize * 3].chunks_exact(3) {
                count(t, -1, &mut uses, &mut sets);
            }
            let q = quads[qi as usize];
            let r = q.map(|v| rep[v as usize]);
            let mut out = ([0u32; 6], 0u8);
            if r == q {
                out = (split_quad(&mesh.positions, q), 2);
            } else {
                // Corners merged into one: a triangle, or nothing.
                let mut poly = [0u32; 4];
                let mut len = 0;
                for i in 0..4 {
                    if r[i] != r[(i + 1) % 4] {
                        poly[len] = r[i];
                        len += 1;
                    }
                }
                if len == 4 && poly[0] != poly[2] && poly[1] != poly[3] {
                    out = (split_quad(&mesh.positions, poly), 2);
                } else if len == 3 && poly[0] != poly[2] {
                    out.0[..3].copy_from_slice(&poly[..3]);
                    out.1 = 1;
                }
            }
            for t in out.0[..out.1 as usize * 3].chunks_exact(3) {
                count(t, 1, &mut uses, &mut sets);
            }
            qt[qi as usize] = out;
        }
        // The new triangles with a merged corner, checked against the field.
        let mut fresh: Vec<[u32; 3]> = Vec::new();
        for &qi in &dirty {
            let (t, n) = qt[qi as usize];
            for t in t[..n as usize * 3].chunks_exact(3) {
                let t = [t[0], t[1], t[2]];
                if merged(&t) && !verdict.contains_key(&t) {
                    verdict.insert(t, true);
                    fresh.push(t);
                }
            }
        }
        let mut pts = Vec::with_capacity(fresh.len() * 20);
        for t in &fresh {
            let p = t.map(|v| Vec3::from(mesh.positions[v as usize]));
            let c = (p[0] + p[1] + p[2]) / 3.0;
            pts.extend_from_slice(&[c, (p[0] + p[1]) * 0.5, (p[1] + p[2]) * 0.5, (p[2] + p[0]) * 0.5]);
            // The normal in its middle and near each merged corner (a corner
            // left small sits where it sat: often by a sharp edge, whose other
            // side the samples near it would see).
            for k in 0..4 {
                let at = if k == 0 { c } else { p[k - 1] * 0.8 + (p[k % 3] + p[(k + 1) % 3]) * 0.1 };
                let at = if k == 0 || t[k - 1] >= n_fine { at } else { c };
                pts.extend(TETRA.map(|o| at + o * e));
            }
        }
        let mut d = vec![0.0f32; pts.len()];
        field.eval_par(&pts, &mut d);
        for (k, t) in fresh.iter().enumerate() {
            let p = t.map(|v| Vec3::from(mesh.positions[v as usize]));
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            let g = &d[k * 20..k * 20 + 20];
            let off = g[..4].iter().any(|x| x.abs() > near);
            let turned = n.length_squared() <= (h * h * 1e-6).powi(2)
                || g[4..].chunks_exact(4).any(|s| {
                    let f = (TETRA[0] * s[0] + TETRA[1] * s[1] + TETRA[2] * s[2] + TETRA[3] * s[3]).normalize_or_zero();
                    f.dot(n.normalize()) < cos_face
                });
            verdict.insert(*t, !(off || turned));
        }
        // Split the blocks at bad triangles (all bad ones are new: the
        // others passed before and their corners stayed): into the blocks they
        // were merged from, or (after a few rounds) straight into cells.
        let mut split: Vec<u32> = Vec::new();
        for &qi in &dirty {
            let (t, n) = qt[qi as usize];
            for t in t[..n as usize * 3].chunks_exact(3) {
                if !merged(t) {
                    continue;
                }
                let over = (0..3).any(|i| {
                    let (a, b) = (t[i], t[(i + 1) % 3]);
                    uses.get(&(a.min(b), a.max(b))).is_some_and(|&u| u > 2)
                });
                if verdict[&[t[0], t[1], t[2]]] && !over && sets[&key(t)] <= 1 {
                    continue;
                }
                for &v in t {
                    if v >= n_fine && active[(v - n_fine) as usize] {
                        let b = (v - n_fine) as usize;
                        active[b] = false;
                        split.push(b as u32);
                    }
                }
            }
        }
        if split.is_empty() {
            break;
        }
        // A split can make its neighbors' triangles fail in turn, one block a
        // round (a flat plate with engraving took 143 rounds): after a while
        // the blocks next to a split one go with it.
        if round >= 3 * SPLIT_ROUNDS {
            for i in 0..split.len() {
                for &v in &blocks[split[i] as usize].verts {
                    for &qi in quads_of(v) {
                        let (t, n) = qt[qi as usize];
                        for &w in &t[..n as usize * 3] {
                            if w >= n_fine && active[(w - n_fine) as usize] {
                                active[(w - n_fine) as usize] = false;
                                split.push(w - n_fine);
                            }
                        }
                    }
                }
            }
        }
        dirty.clear();
        for b in split {
            let b = b as usize;
            for &v in &blocks[b].verts {
                rep[v as usize] = v;
            }
            if round < SPLIT_ROUNDS {
                for &c in &blocks[b].children {
                    active[c as usize] = true;
                    for &v in &blocks[c as usize].verts {
                        rep[v as usize] = vertex(c);
                    }
                }
            }
            for &v in &blocks[b].verts {
                for &qi in quads_of(v) {
                    if stamp[qi as usize] != round {
                        stamp[qi as usize] = round;
                        dirty.push(qi);
                    }
                }
            }
        }
        dirty.sort_unstable();
    }
    let tris: Vec<u32> = qt.iter().flat_map(|(t, n)| t[..*n as usize * 3].to_vec()).collect();
    // Drop the vertices no triangle uses.
    let mut remap = vec![u32::MAX; mesh.positions.len()];
    let mut out = Mesh::default();
    for &v in &tris {
        if remap[v as usize] == u32::MAX {
            remap[v as usize] = out.positions.len() as u32;
            out.positions.push(mesh.positions[v as usize]);
            out.normals.push(mesh.normals[v as usize]);
            out.colors.push(mesh.colors[v as usize]);
            out.materials.push(mesh.materials[v as usize]);
        }
    }
    out.indices = tris.iter().map(|&v| remap[v as usize]).collect();
    if std::env::var_os("CODETO3D_TIMES").is_some() {
        let used = active.iter().filter(|&&a| a).count();
        eprintln!(
            "    merge cells: {} triangles -> {} ({used} merged blocks, {round} rounds) in {:.2} s",
            quads.len() * 2,
            out.indices.len() / 3,
            watch.secs()
        );
    }
    *mesh = out;
}
