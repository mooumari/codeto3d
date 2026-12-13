//! Texture baking: paints the exact shape's colors and fine bumps into pictures
//! laid over an unwrapped mesh (see `uv`).
//!
//! For every pixel of the picture we find the spot on the mesh it covers, slide
//! that spot onto the exact surface, and read the surface there: its color goes
//! into the color picture, and the way it faces (compared with the smooth mesh)
//! goes into the normal picture. So engraved lines, small dents and sharp color
//! borders show up even where the mesh is too coarse to carry them.

use glam::{Mat3, Mat4, Vec2, Vec3};

use crate::interval::Interval;
use crate::mesh::Field;
use crate::{transform_matrix, BuiltObject};
use crate::uv::Unwrapped;

/// The baked pictures, `size` x `size`, rows from the top (v = 0).
pub struct Baked {
    pub size: u32,
    /// Base color, sRGB bytes, 3 per pixel.
    pub base: Vec<u8>,
    /// Tangent-space normals, 3 bytes per pixel (128,128,255 is "no bump").
    pub normal: Vec<u8>,
    /// glTF occlusion/metal/rough: red is how open the spot is to the room's
    /// light (ambient occlusion, as the field preview darkens cracks; 255 is
    /// fully open), green roughness, blue metalness, 3 bytes per pixel.
    pub metal_rough: Vec<u8>,
    /// How solid each pixel is (1 byte per pixel), when a layer changes how
    /// see-through a material is (dirt on glass); None otherwise.
    pub alpha: Option<Vec<u8>>,
}

const NO_TRI: u32 = u32::MAX;

/// The objects next to the one being baked (world space), cut into boxes,
/// each with only the parts that matter inside it, so many small neighbors
/// (a crate full of apples) stay cheap to ask.
///
/// The boxes are worked out only when a question lands in them: a big object
/// (a pyramid with trees all round) has a quarter million boxes, while its
/// questions (a few thousand spots, or a picture's pixels) touch a few. Each
/// box comes out of the same halvings as if all were made at once, so the
/// answers are the same.
pub struct Near {
    full: std::sync::Arc<crate::tape::Tape>,
    origin: Vec3,
    cell: f32,
    dims: [i32; 3],
    cells: Vec<std::sync::OnceLock<Leaf>>,
    /// The halvings worked out so far (not single boxes), by their range of
    /// boxes: what was found there.
    nodes: std::sync::Mutex<std::collections::HashMap<([i32; 3], [i32; 3]), NearCell>>,
    reach: f32,
}

#[derive(Clone)]
enum NearCell {
    /// Nothing within the box: at least this far.
    Far(f32),
    /// The parts that matter within the box, and the least they can give
    /// anywhere in it.
    Some(std::sync::Arc<crate::tape::Tape>, f32),
}

/// Boxes per side a box with a long tape is cut into again.
const SUB: usize = 4;
/// A box's tape longer than this is cut again (see `Leaf`).
const SUB_OPS: usize = 64;

/// One box, as asked for: what it holds, and when its tape is long (many
/// neighbors close together: the statues and kings in a facade's boxes),
/// `SUB`^3 smaller boxes inside it, each with its own cut-down tape and the
/// least it can give, made when first asked. The 3-meter boxes of a big
/// scene held tapes of thousands of steps; a dirt or crack spot needs only
/// the parts near it, and none where they are all farther than the object's
/// own surface (see `NearProbe::min_with`).
struct Leaf {
    cell: NearCell,
    subs: Option<Box<[std::sync::OnceLock<f32>]>>,
}

impl Near {
    /// `region`: where the questions will be asked (world box); `cell`: box
    /// size; `reach`: distances beyond this do not matter (a box farther than
    /// that from every neighbor answers with its lower bound).
    pub fn new(full: crate::tape::Tape, region: crate::bounds::Aabb, cell: f32, reach: f32) -> Near {
        let size = region.size();
        let dims = [0, 1, 2].map(|a| ((size[a] / cell).ceil() as i32).clamp(1, 64));
        let cell = (0..3).map(|a| size[a] / dims[a] as f32).fold(cell * 0.01, f32::max);
        let cells = (0..dims[0] * dims[1] * dims[2]).map(|_| std::sync::OnceLock::new()).collect();
        Near { full: std::sync::Arc::new(full), origin: region.min, cell, dims, cells, nodes: Default::default(), reach }
    }

    /// What box `i` holds: found by halving the whole range down to it (the
    /// longest side first, as always), each half given only the parts that
    /// still matter in the half before it. Halvings are kept for the next box.
    fn cell_at(&self, i: [i32; 3]) -> NearCell {
        use crate::interval::Interval;
        let (mut lo, mut hi) = ([0; 3], self.dims);
        let mut tape = self.full.clone();
        let mut scratch: Option<crate::tape::IntervalScratch> = None;
        loop {
            let single = (0..3).all(|a| hi[a] - lo[a] == 1);
            let known = if single { None } else { self.nodes.lock().unwrap().get(&(lo, hi)).cloned() };
            let found = match known {
                Some(n) => n,
                None => {
                    let s = scratch.get_or_insert_with(Default::default);
                    let a = self.origin + Vec3::new(lo[0] as f32, lo[1] as f32, lo[2] as f32) * self.cell;
                    let b = self.origin + Vec3::new(hi[0] as f32, hi[1] as f32, hi[2] as f32) * self.cell;
                    let iv = tape.eval_interval([Interval::new(a.x, b.x), Interval::new(a.y, b.y), Interval::new(a.z, b.z)], s);
                    // Only a box beyond `reach` may answer with one number for all its
                    // points: closer, the real distance matters (or dirt bakes in blocks).
                    let n = if iv.lo >= self.reach {
                        NearCell::Far(iv.lo)
                    } else {
                        match tape.specialize(&s.choices) {
                            Some(t) => NearCell::Some(std::sync::Arc::new(t), iv.lo),
                            None => NearCell::Some(tape.clone(), iv.lo),
                        }
                    };
                    if !single {
                        self.nodes.lock().unwrap().insert((lo, hi), n.clone());
                    }
                    n
                }
            };
            match found {
                NearCell::Some(t, _) if !single => tape = t,
                done => return done,
            }
            // Halve the longest side, into the half holding box `i`.
            let ax = (0..3).max_by_key(|&a| hi[a] - lo[a]).unwrap();
            let mid = (lo[ax] + hi[ax]) / 2;
            if i[ax] < mid {
                hi[ax] = mid;
            } else {
                lo[ax] = mid;
            }
        }
    }

    fn leaf_at(&self, i: [i32; 3]) -> Leaf {
        let cell = self.cell_at(i);
        let subs = match &cell {
            NearCell::Some(t, _) if t.len() > SUB_OPS => Some((0..SUB * SUB * SUB).map(|_| std::sync::OnceLock::new()).collect()),
            _ => None,
        };
        Leaf { cell, subs }
    }

    /// Small box `j` (x fastest) of box `i`, whose tape is `tape`.
    fn sub_at(&self, i: [i32; 3], j: usize, tape: &crate::tape::Tape, s: &mut crate::tape::IntervalScratch) -> f32 {
        use crate::interval::Interval;
        let k = [j % SUB, (j / SUB) % SUB, j / (SUB * SUB)];
        let step = self.cell / SUB as f32;
        let a = self.origin + Vec3::new(i[0] as f32, i[1] as f32, i[2] as f32) * self.cell + Vec3::new(k[0] as f32, k[1] as f32, k[2] as f32) * step;
        let b = a + Vec3::splat(step);
        tape.eval_interval([Interval::new(a.x, b.x), Interval::new(a.y, b.y), Interval::new(a.z, b.z)], s).lo
    }

    pub(crate) fn probe(&self) -> NearProbe<'_> {
        NearProbe { near: self, ev: crate::tape::Evaluator::new(&self.full), scratch: Default::default() }
    }
}

pub(crate) struct NearProbe<'a> {
    near: &'a Near,
    /// One evaluator, switched to each box's tape.
    ev: crate::tape::Evaluator<'a>,
    /// Kept for working out small boxes (made anew each time, the memory
    /// asked for by 32 threads at once kept them waiting on each other).
    scratch: crate::tape::IntervalScratch,
}

impl<'a> NearProbe<'a> {
    pub(crate) fn eval(&mut self, p: Vec3) -> f32 {
        self.min_with(p, f32::INFINITY)
    }

    /// `own.min(eval(p))`, the same to the last bit, without reading the
    /// neighbors where their box can give no less than `own` (then the
    /// minimum is `own`). Dirt and shading in cracks ask for that minimum
    /// (this object's distance or its neighbors'), mostly where the object's
    /// own is the nearer: reading every neighbor there was most of baking.
    pub(crate) fn min_with(&mut self, p: Vec3, own: f32) -> f32 {
        let n: &'a Near = self.near;
        let c = ((p - n.origin) / n.cell).floor();
        let i = [c.x as i32, c.y as i32, c.z as i32];
        if (0..3).any(|a| i[a] < 0 || i[a] >= n.dims[a]) {
            self.ev.set_tape(&n.full);
            return own.min(self.ev.eval(p));
        }
        let k = ((i[2] * n.dims[1] + i[1]) * n.dims[0] + i[0]) as usize;
        let leaf = n.cells[k].get_or_init(|| n.leaf_at(i));
        let tape = match &leaf.cell {
            NearCell::Far(d) => return own.min(*d),
            NearCell::Some(_, lo) if *lo >= own => return own,
            NearCell::Some(t, _) => t,
        };
        if let Some(subs) = &leaf.subs {
            {
                let f = (p - n.origin) / n.cell - c;
                let s = [f.x, f.y, f.z].map(|v| ((v * SUB as f32) as usize).min(SUB - 1));
                let j = s[0] + SUB * (s[1] + SUB * s[2]);
                // Made by whichever thread asks first; another asking meanwhile
                // makes its own rather than wait (dozens of threads met the
                // same new box at once and stood still).
                let lo = match subs[j].get() {
                    Some(&lo) => lo,
                    None => {
                        let lo = n.sub_at(i, j, tape, &mut self.scratch);
                        let _ = subs[j].set(lo);
                        lo
                    }
                };
                if lo >= own {
                    return own;
                }
            }
        }
        self.ev.set_tape(tape);
        own.min(self.ev.eval(p))
    }
}

pub(crate) struct Placed {
    pub(crate) path: String,
    pub(crate) world: Mat4,
    pub(crate) shape: std::sync::Arc<crate::sdf::Sdf>,
    pub(crate) bounds: crate::bounds::Aabb,
    /// Its distance field's fingerprint (see `Sdf::shape_digest`), made when
    /// first asked: what it stands for in a neighbor's baked-picture key.
    digest: std::sync::OnceLock<u128>,
    /// Its shape (paint left out) placed in the world, compiled when first asked.
    tape: std::sync::OnceLock<crate::tape::Tape>,
}

impl Placed {
    pub(crate) fn digest(&self) -> u128 {
        *self.digest.get_or_init(|| self.shape.shape_digest())
    }

    fn world_tape(&self) -> &crate::tape::Tape {
        self.tape.get_or_init(|| crate::tape::Tape::compile(&world_shape(self).shape_only()))
    }
}

/// A placed object's shape in world space.
fn world_shape(o: &Placed) -> crate::sdf::Sdf {
    let (s, rot, t) = o.world.to_scale_rotation_translation();
    crate::sdf::Sdf::Transform { t, rot, inv_rot: rot.inverse(), s, s_min: s.abs().min_element(), child: Box::new((*o.shape).clone()) }
}

pub(crate) fn place_all(objects: &[BuiltObject], parent: Mat4, out: &mut Vec<Placed>) {
    for o in objects {
        let world = parent * transform_matrix(&o.transform);
        let local = crate::bounds::bounds(&o.shape);
        let bounds = if local.is_empty() { local } else { crate::bounds::Aabb::from_points(local.corners().map(|c| world.transform_point3(c))) };
        out.push(Placed { path: o.path.clone(), world, shape: o.shape.clone(), bounds, digest: Default::default(), tape: Default::default() });
        place_all(&o.children, world, out);
    }
}

/// Which other objects an object's dirt and crevices can see: those that come
/// within `reach` of where it asks. It asks from its surface (`mesh`, in its own
/// space, placed by `world`), up to `reach` away, so a neighbor counts when its
/// box is within twice `reach` (and a little, for the mesh being off the true
/// surface by up to `slack`) of some triangle. A big object's box (a room's
/// lining) holds everything in the room; its triangles do not.
pub(crate) fn near_list(placed: &[Placed], path: &str, mesh: &crate::mesh::Mesh, world: Mat4, slack: f32, reach: f32) -> Vec<usize> {
    let Some(me) = placed.iter().find(|p| p.path == path) else { return Vec::new() };
    let near = me.bounds.expand(reach * 2.0 + slack);
    let mut list: Vec<usize> = placed
        .iter()
        .enumerate()
        .filter(|(_, o)| o.path != path && !o.bounds.is_empty() && !o.bounds.intersect(&near).is_empty())
        .map(|(i, _)| i)
        .collect();
    if list.is_empty() {
        return list;
    }
    let pts: Vec<Vec3> = mesh.positions.iter().map(|&p| world.transform_point3(p.into())).collect();
    let grow = reach * 2.0 + slack;
    let boxes: Vec<crate::bounds::Aabb> = list.iter().map(|&i| placed[i].bounds.expand(grow)).collect();
    let mut seen = vec![false; list.len()];
    for t in mesh.indices.chunks_exact(3) {
        let (a, b, c) = (pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]);
        let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
        for (k, bx) in boxes.iter().enumerate() {
            if !seen[k] && lo.cmple(bx.max).all() && hi.cmpge(bx.min).all() {
                seen[k] = true;
            }
        }
    }
    let mut k = 0;
    list.retain(|_| {
        k += 1;
        seen[k - 1]
    });
    if list.is_empty() {
        return list;
    }
    // Boxes are rough (a gondola's box held its deck cargo, 1.5 m under a
    // balloon's belly: moving a crate baked the balloon again). Only those whose
    // field comes under `reach` where questions are asked, up to `reach` off the
    // surface (and `slack`), by the field's bounds over pieces of the surface:
    // the others answer nothing a neighbor can (see `neighbors`).
    let mut pieces: std::collections::HashMap<[i32; 3], crate::bounds::Aabb> = std::collections::HashMap::new();
    let all = crate::bounds::Aabb::from_points(pts.iter().copied());
    // (Pieces about half the reach across, at most about 64 along the object.)
    let step = (reach * 0.5).max(all.size().max_element() / 64.0).max(1e-4);
    for t in mesh.indices.chunks_exact(3) {
        let (a, b, c) = (pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]);
        let tb = crate::bounds::Aabb::from_points([a, b, c]);
        let key = (tb.center() / step).floor().as_ivec3().to_array();
        let e = pieces.entry(key).or_insert(crate::bounds::Aabb::EMPTY);
        *e = e.union(&tb);
    }
    let mut pieces: Vec<crate::bounds::Aabb> = pieces.into_values().map(|b| b.expand(reach + slack)).collect();
    pieces.sort_by(|a, b| a.min.to_array().partial_cmp(&b.min.to_array()).unwrap_or(std::cmp::Ordering::Equal));
    let mut scratch = crate::tape::IntervalScratch::default();
    list.retain(|&i| {
        let o = &placed[i];
        let tape = o.world_tape();
        pieces.iter().any(|b| {
            if b.intersect(&o.bounds.expand(reach + slack)).is_empty() {
                return false;
            }
            let iv = tape.eval_interval([Interval::new(b.min.x, b.max.x), Interval::new(b.min.y, b.max.y), Interval::new(b.min.z, b.max.z)], &mut scratch);
            iv.lo < reach + slack
        })
    });
    list
}

/// The objects `list` (see `near_list`), within `reach` meters of the box
/// `b`, as one field in world space.
pub(crate) fn neighbors(placed: &[Placed], list: &[usize], b: crate::bounds::Aabb, reach: f32) -> Option<Near> {
    // (A little more: a spot exactly `reach` out, the ground's underside
    // shaded straight down, fell just outside by rounding, onto the slow
    // tape of all the neighbors.)
    let near = b.expand(reach * 1.02);
    let parts: Vec<crate::sdf::Sdf> = list
        .iter()
        .map(|&i| &placed[i])
        .map(world_shape)
        .collect();
    // Questions come from the object's surface, up to `reach` away from it.
    (!parts.is_empty()).then(|| {
        let tape = crate::tape::Tape::compile(&crate::sdf::Sdf::Union { children: parts, k: 0.0 });
        Near::new(tape, near, (reach * 0.5).max(1e-3), reach)
    })
}

/// Bakes the color and normal pictures for `u` from `field` (the exact shape in
/// the same space as the mesh). `to_world` places the mesh in the scene:
/// patterns are worked out where the surface sits in the world, as previews do.
/// `near`: the objects next to this one, in world space (wear and dirt see them).
/// `pictures`: pictures laid on surfaces, in world space.
/// `ao_scale`: the scene's size (half its box's diagonal, world meters) that
/// sets how far cracks darken, as in the field preview (`ambient_occlusion`);
/// 0 for none. Neighbors darken too when `near` reaches that far.
#[allow(clippy::too_many_arguments)]
pub fn bake(u: &Unwrapped, field: &Field, mats: &crate::material::Materials, size: u32, to_world: glam::Mat4, near: Option<&Near>, pictures: Option<&crate::picture::Pictures>, ao_scale: f32) -> Baked {
    let normal_to_world = Mat3::from_mat4(to_world).inverse().transpose();
    let normal_to_local = glam::Mat3::from_mat4(to_world).transpose();
    let s = size as usize;
    let m = &u.mesh;
    let tris: Vec<[usize; 3]> = m.indices.chunks_exact(3).map(|t| [t[0] as usize, t[1] as usize, t[2] as usize]).collect();
    let px = |i: usize| Vec2::from(u.uvs[i]) * size as f32;

    // Which triangle covers each pixel's center.
    let mut owner = vec![NO_TRI; s * s];
    for (ti, t) in tris.iter().enumerate() {
        let (a, b, c) = (px(t[0]), px(t[1]), px(t[2]));
        let area = (b - a).perp_dot(c - a);
        if area.abs() < 1e-12 {
            continue;
        }
        let lo = a.min(b).min(c).floor().max(Vec2::ZERO);
        let hi = a.max(b).max(c).ceil().min(Vec2::splat(size as f32));
        for y in lo.y as usize..hi.y as usize {
            for x in lo.x as usize..hi.x as usize {
                let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                let (w0, w1, w2) = ((b - p).perp_dot(c - p) / area, (c - p).perp_dot(a - p) / area, (a - p).perp_dot(b - p) / area);
                if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                    owner[y * s + x] = ti as u32;
                }
            }
        }
    }

    let h = field.cell_size();
    let eps = h * 0.02;
    let slide = slides(m, &tris, field);
    let world_scale = Mat3::from_mat4(to_world).determinant().abs().cbrt();
    let turn = Mat3::from_mat4(to_world) / world_scale;
    // Shading in cracks reads the shape up to a tenth of the scene out from
    // the surface, mostly beyond the grid, where the field has only its whole
    // tape: the air out there in regions with cut-down tapes (the same values).
    // Those reads were a quarter of a cathedral's baking.
    let air = (ao_scale > 0.0 && world_scale > 0.0).then(|| field.air_around(ao_scale * 0.1 * 1.02 / world_scale + 2.0 * h, 512.0));
    // Which patch each triangle is in: triangles joined by shared corners
    // (the unwrap copies the corners on its cuts).
    let chart = charts_of(&tris, m.positions.len());
    let painter = Painter { m, tris: &tris, slide: &slide, field, mats, to_world, normal_to_world, normal_to_local, world_scale, turn, h, eps, near, pictures, air: air.as_ref(), ao_scale };
    let st_init = || painter.state();
    let shade = |st: &mut PixelState, x: usize, y: usize, hint: Hint| -> Option<(Pixel, Smooth)> {
        let ti = owner[y * s + x];
        if ti == NO_TRI {
            return None;
        }
        let t = tris[ti as usize];
        let (a, b, c) = (px(t[0]), px(t[1]), px(t[2]));
        let p2 = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
        let area = (b - a).perp_dot(c - a);
        let w = [(b - p2).perp_dot(c - p2) / area, (c - p2).perp_dot(a - p2) / area, (a - p2).perp_dot(b - p2) / area];
        let tan = t.iter().zip(w).fold(Vec3::ZERO, |acc, (&i, wi)| {
            let q = u.tangents[i];
            acc + Vec3::new(q[0], q[1], q[2]) * wi
        });
        let sign = u.tangents[t[0]][3];
        // How wide one texel is on the surface, in world meters.
        let foot = {
            let q = |i: usize| Vec3::from(m.positions[t[i]]);
            ((q(1) - q(0)).cross(q(2) - q(0)).length() / area.abs()).sqrt() * world_scale
        };
        Some(painter.spot(st, ti as usize, w, foot, tan, sign, hint))
    };
    // Wear, dirt and the shading in cracks change slowly over most of a
    // surface and cost many distance reads each: they are worked out on a
    // coarse lattice of pixels first (every `LATTICE`th pixel each way). A
    // pixel whose four lattice corners lie on its own patch, on the same
    // material and facing the same way, takes none where none of them has
    // any, and the cracks' shading blended from theirs where theirs barely
    // differ. Elsewhere it works them out itself.
    let cols = s.div_ceil(LATTICE) + 1;
    let at = |l: usize| (l * LATTICE).min(s - 1);
    let lattice_rows: Vec<usize> = (0..cols).collect();
    let lattice: Vec<Vec<Option<(u32, Smooth)>>> = crate::par::par_map_init(&lattice_rows, st_init, |st, &ly| {
        (0..cols)
            .map(|lx| {
                let (x, y) = (at(lx), at(ly));
                shade(st, x, y, Hint::default()).map(|(_, sm)| (chart[owner[y * s + x] as usize], sm))
            })
            .collect()
    });
    let rows: Vec<usize> = (0..s).collect();
    let baked: Vec<Vec<Option<Pixel>>> = crate::par::par_map_init(&rows, st_init, |st, &y| {
        let (ly, fy) = (y / LATTICE, y % LATTICE);
        let (y0, y1) = (at(ly), at(ly + 1));
        let ty = if y1 > y0 { (y - y0) as f32 / (y1 - y0) as f32 } else { 0.0 };
        (0..s)
            .map(|x| {
                let ti = owner[y * s + x];
                if ti == NO_TRI {
                    return None;
                }
                let lx = x / LATTICE;
                let (x0, x1) = (at(lx), at(lx + 1));
                let hint = if fy == 0 && x % LATTICE == 0 {
                    // A lattice pixel itself: its own values.
                    lattice[ly][lx].as_ref().map_or(Hint::default(), |(_, sm)| Hint { worn: Some(sm.worn), dirty: Some(sm.dirty), ao: Some(sm.ao) })
                } else {
                    let tx = if x1 > x0 { (x - x0) as f32 / (x1 - x0) as f32 } else { 0.0 };
                    let corners = [&lattice[ly][lx], &lattice[ly][lx + 1], &lattice[ly + 1][lx], &lattice[ly + 1][lx + 1]];
                    hint_from(&corners, chart[ti as usize], [tx, ty])
                };
                shade(st, x, y, hint).map(|(px, _)| px)
            })
            .collect()
    });

    // Fill the gaps around each patch from its edge, so pixels just outside a
    // patch (read when a viewer blends or shrinks the picture) carry its colors.
    let mut base: Vec<Option<[f32; 4]>> = Vec::with_capacity(s * s);
    let mut norm: Vec<Option<[f32; 3]>> = Vec::with_capacity(s * s);
    let mut mr: Vec<Option<[f32; 3]>> = Vec::with_capacity(s * s);
    for row in &baked {
        for t in row {
            base.push(t.map(|(c, _, _)| c.map(|v| v as f32)));
            norm.push(t.map(|(_, n, _)| n.map(|v| v as f32)));
            mr.push(t.map(|(_, _, r)| r.map(|v| v as f32)));
        }
    }
    let passes = (crate::uv::PADDING as usize) * 2 + 2;
    for _ in 0..passes {
        let (nb, nn, nm) = (base.clone(), norm.clone(), mr.clone());
        let mut grew = false;
        for y in 0..s {
            for x in 0..s {
                let i = y * s + x;
                if nb[i].is_some() {
                    continue;
                }
                let mut sum = ([0.0f32; 4], [0.0f32; 3], 0.0f32, [0.0f32; 3]);
                for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (-1, 1), (1, -1)] {
                    let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                    if xx < 0 || yy < 0 || xx >= s as i32 || yy >= s as i32 {
                        continue;
                    }
                    let j = yy as usize * s + xx as usize;
                    if let (Some(c), Some(n), Some(r)) = (nb[j], nn[j], nm[j]) {
                        for k in 0..3 {
                            sum.0[k] += c[k];
                            sum.1[k] += n[k];
                            sum.3[k] += r[k];
                        }
                        sum.0[3] += c[3];
                        sum.2 += 1.0;
                    }
                }
                if sum.2 > 0.0 {
                    base[i] = Some(sum.0.map(|v| v / sum.2));
                    norm[i] = Some(sum.1.map(|v| v / sum.2));
                    mr[i] = Some(sum.3.map(|v| v / sum.2));
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    }
    // Far from every patch nothing is ever read: the average color and a flat normal.
    let (mut avg, mut count) = ([0.0f32; 4], 0.0f32);
    for c in base.iter().flatten() {
        for k in 0..4 {
            avg[k] += c[k];
        }
        count += 1.0;
    }
    let avg = if count > 0.0 { avg.map(|v| v / count) } else { [128.0, 128.0, 128.0, 255.0] };
    let q = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    // How solid each pixel is matters only where a layer changes it.
    let alpha_layers = mats.list.iter().any(|m| m.layers.iter().any(|l| l.alpha.is_some()));
    let alpha = base.iter().map(|c| q(c.unwrap_or(avg)[3])).collect::<Vec<u8>>();
    let alpha = (alpha_layers && alpha.iter().any(|&a| a < 255)).then_some(alpha);
    Baked {
        size,
        alpha,
        base: base.iter().flat_map(|c| { let c = c.unwrap_or(avg); [q(c[0]), q(c[1]), q(c[2])] }).collect(),
        normal: norm.iter().flat_map(|n| n.unwrap_or([128.0, 128.0, 255.0]).map(q)).collect(),
        metal_rough: mr.iter().flat_map(|r| r.unwrap_or([255.0, 153.0, 0.0]).map(q)).collect(),
    }
}

/// What painting a spot reads: the mesh and the exact shape it was made
/// from, where it sits, and what is around it.
struct Painter<'a> {
    m: &'a crate::mesh::Mesh,
    tris: &'a [[usize; 3]],
    /// How far each triangle's spots may slide to reach the exact surface (`slides`).
    slide: &'a [f32],
    field: &'a Field,
    mats: &'a crate::material::Materials,
    to_world: Mat4,
    normal_to_world: Mat3,
    normal_to_local: Mat3,
    world_scale: f32,
    turn: Mat3,
    h: f32,
    eps: f32,
    near: Option<&'a Near>,
    pictures: Option<&'a crate::picture::Pictures>,
    air: Option<&'a Field>,
    ao_scale: f32,
}

impl<'a> Painter<'a> {
    fn state(&self) -> PixelState<'a> {
        (self.field.probe(), self.near.map(Near::probe), self.pictures.map(crate::picture::Pictures::probe), self.air.map(Field::probe))
    }

    /// The pixel for the spot at corner weights `w` of triangle `ti`: `foot`
    /// is how wide a pixel is there (world meters), `tan` and `sign` the
    /// picture's frame (see `Unwrapped::tangents`). What `hint` gives is not
    /// worked out again.
    #[allow(clippy::too_many_arguments)]
    fn spot(&self, st: &mut PixelState<'_>, ti: usize, w: [f32; 3], foot: f32, tan: Vec3, sign: f32, hint: Hint) -> (Pixel, Smooth) {
        let Painter { m, tris, slide, mats, to_world, normal_to_world, normal_to_local, world_scale, turn, h, eps, ao_scale, .. } = *self;
        let (probe, near, pics, air) = (&mut st.0, &mut st.1, &mut st.2, &mut st.3);
        let t = tris[ti];
        let lerp3 = |v: &[[f32; 3]]| t.iter().zip(w).fold(Vec3::ZERO, |acc, (&i, wi)| acc + Vec3::from(v[i]) * wi);
        let start = lerp3(&m.positions);
        let nv = lerp3(&m.normals).normalize_or_zero();
        // Slide onto the exact surface straight along the mesh's direction
        // (sliding along the shape's own slope would carry spots near a
        // sharp edge over to the other side), but never far: a thin
        // part's other side must not pull the spot over. (No further
        // than the triangle lies from the surface, see `slides`.)
        let most = slide[ti];
        let mut p = start;
        for _ in 0..6 {
            let d = probe.sample(p).d;
            // On the surface already (a ten-thousandth of a cell): more
            // steps would not move the spot.
            if d.abs() <= 1e-4 * h {
                break;
            }
            let slope = grad(probe, p, eps).dot(nv);
            if slope < 0.3 {
                break;
            }
            p -= nv * (d / slope);
            if (p - start).length() > most {
                p = start + (p - start).normalize() * most;
                break;
            }
        }
        // Still well off (a triangle bent far from the shape, its corner
        // directions no guide): step to the nearest surface instead.
        for _ in 0..6 {
            let d = probe.sample(p).d;
            if d.abs() < 0.25 * h {
                break;
            }
            let g = grad(probe, p, eps);
            if g == Vec3::ZERO {
                break;
            }
            let q = p - g * d;
            if (q - start).length() > most {
                break;
            }
            p = q;
        }
        let n = grad(probe, p, eps);
        // A sharp edge inside this pixel that the mesh puts somewhere
        // else (steps finer than a cell, or moved by simplifying): the
        // pixel can show only one side, and which one depends on where
        // its spot lands, so the true edge would be painted over the
        // mesh's as dark or light blotches. There the mesh's own
        // direction is used, which matches what the triangles show.
        let n = if n != Vec3::ZERO && n.dot(nv) < 0.97 {
            let e = (foot / world_scale * 0.5).min(h);
            let (u, v) = n.any_orthonormal_pair();
            let spread = [u, -u, v, -v].iter().map(|&o| grad(probe, p + o * e, eps).dot(n)).fold(1.0f32, f32::min);
            let w = 1.0 - crate::pattern::smoothstep(0.8, 0.95, spread);
            n.lerp(nv, w).normalize_or(nv)
        } else {
            n
        };
        let n = if n == Vec3::ZERO || n.dot(nv) < 0.1 { nv } else { n };
        // Color and material from a hair inside the solid: paint that
        // stops exactly at the surface (paint minus the hollow inside)
        // would otherwise flicker from pixel to pixel.
        let sample = probe.sample(p - n * (0.1 * h));

        // The surface's direction in the texel's frame (tangent, bitangent, normal).
        let tt = (tan - nv * nv.dot(tan)).normalize_or_zero();
        let tt = if tt == Vec3::ZERO { nv.any_orthonormal_vector() } else { tt };
        let bt = nv.cross(tt) * sign;
        let enc = |v: f32| ((v * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
        let srgb = |v: f32| (crate::color::linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8;
        let geo_n = n;
        let n0 = n;
        let wp = to_world.transform_point3(p);
        let mut smooth = Smooth { worn: 0.0, dirty: 0.0, ao: 1.0, n: geo_n, m: sample.m };
        // Beside a feathered paint region two looks show, mixed: what is
        // under the paint, and the paint's own (material, pattern, a mesh
        // file's look), each worked out in full.
        let soft = sample.soft;
        let main = crate::sdf::Sample { c: sample.base_color(), ..sample };
        let mut mixed: Option<(Vec3, f32, f32, f32, Vec3)> = None;
        for (second, sample, share) in [(false, main, 1.0 - soft.w), (true, crate::sdf::Sample { c: soft.c, m: soft.m, l: soft.l, ..sample }, soft.w)] {
            if share <= 0.0 {
                continue;
            }
            let info = &mats.list[(sample.m as usize).min(mats.list.len() - 1)];
            let (mut color, mut roughness, mut n) = (sample.c, info.roughness, n0);
            if let Some(pat) = &info.pattern {
                if pat.world {
                    let l = pat.look(to_world.transform_point3(p), (normal_to_world * n).normalize_or(n), color, roughness, foot);
                    (color, roughness, n) = (l.color, l.roughness, (normal_to_local * l.normal).normalize_or(n));
                } else {
                    // The part's frame is the shape's own: no world turn.
                    let q = p - n * (0.1 * h);
                    let j = crate::pattern::part_frame(sample.l, &mut |o| { let s = probe.sample(q + o); if second { s.soft.l } else { s.l } }, h * 0.01);
                    let l = pat.look_in_part(sample.l, j, n, color, roughness, foot / world_scale);
                    (color, roughness, n) = (l.color, l.roughness, l.normal);
                }
            }
            let mut metallic = info.metallic;
            let mut alpha = info.opacity;
            if info.wear.is_some() || info.dirt.is_some() {
                // Offsets in meters, in the shape's own (maybe scaled) space.
                let mut dist = |o: Vec3, others: bool| {
                    let d = probe.sample(p + o / world_scale).d * world_scale;
                    match near.as_mut() {
                        Some(ev) if others => ev.min_with(wp + turn * o, d),
                        _ => d,
                    }
                };
                let worn = match (&info.wear, hint.worn) {
                    (Some(_), Some(v)) => v,
                    (Some(w), None) => crate::pattern::edge_value(w, wp, &mut |o| dist(o, false)),
                    (None, _) => 0.0,
                };
                let dirty = match (&info.dirt, hint.dirty) {
                    (Some(_), Some(v)) => v,
                    (Some(d), None) => crate::pattern::crevice_value(d, wp, &mut dist),
                    (None, _) => 0.0,
                };
                let f = crate::pattern::weather_by(info.wear.as_ref(), info.dirt.as_ref(), worn, dirty, crate::pattern::Finish { color, roughness, metallic });
                (color, roughness, metallic) = (f.color, f.roughness, f.metallic);
                if !second {
                    (smooth.worn, smooth.dirty) = (worn, dirty);
                }
            }
            if !info.layers.is_empty() {
                let to_w = |v: Vec3| (normal_to_world * v).normalize_or(v);
                // Offsets here are world directions (facing, bumps).
                let mut d = |o: Vec3, others: bool| {
                    let d = probe.sample(p + turn.transpose() * o / world_scale).d * world_scale;
                    match near.as_mut() {
                        Some(ev) if others => ev.min_with(wp + o, d),
                        _ => d,
                    }
                };
                let mut spot = crate::layers::Spot { p: wp, n: to_w(geo_n), foot, dist: &mut d };
                let (f, nw, a) = crate::layers::apply_alpha(&info.layers, &mut spot, crate::pattern::Finish { color, roughness, metallic }, to_w(n), alpha);
                (color, roughness, metallic, alpha) = (f.color, f.roughness, f.metallic, a);
                n = (normal_to_local * nw).normalize_or(n);
            }
            if let Some(pp) = pics.as_mut() {
                let wn = (normal_to_world * geo_n).normalize_or(geo_n);
                let mut shade = (normal_to_world * n).normalize_or(wn);
                let f = pp.apply_shaded(wp, wn, sample.m, Some(sample.c), foot, crate::pattern::Finish { color, roughness, metallic }, &mut shade);
                (color, roughness, metallic) = (f.color, f.roughness, f.metallic);
                n = (normal_to_local * shade).normalize_or(n);
            }
            mixed = Some(match mixed {
                None => (color, roughness, metallic, alpha, n),
                Some((c0, r0, m0, a0, n0)) => (c0.lerp(color, share), r0 + (roughness - r0) * share, m0 + (metallic - m0) * share, a0 + (alpha - a0) * share, n0.lerp(n, share).normalize_or(n0)),
            });
        }
        let (color, roughness, metallic, alpha, n) = mixed.unwrap_or((sample.c, 0.5, 0.0, 1.0, n0));
        let ts = Vec3::new(n.dot(tt), n.dot(bt), n.dot(nv).max(0.05)).normalize();
        let unit = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        smooth.ao = match hint.ao {
            Some(v) => v,
            None if ao_scale > 0.0 => {
                let wn = (normal_to_world * geo_n).normalize_or(geo_n);
                let ln = geo_n.normalize_or_zero();
                crate::light::ambient_occlusion(ao_scale, &mut |hd| {
                    let q = p + ln * (hd / world_scale);
                    let d = match air.as_mut() {
                        Some(a) if !probe.inside_grid(q) => a.sample(q).d,
                        _ => probe.sample(q).d,
                    } * world_scale;
                    match near.as_mut() {
                        Some(ev) => ev.min_with(wp + wn * hd, d),
                        None => d,
                    }
                })
            }
            None => 1.0,
        };
        (
            (
                [srgb(color.x), srgb(color.y), srgb(color.z), unit(alpha)],
                [enc(ts.x), enc(ts.y), enc(ts.z)],
                [unit(smooth.ao), unit(roughness), unit(metallic)],
            ),
            smooth,
        )
    }
}

/// How far each triangle may slide to reach the exact surface: 1.5 cells,
/// or further for a triangle that lies further off (a triangle budget,
/// `maxTriangles`, lets simplification go past its tolerance: book covers
/// 5 cells off read the pages inside, light wedges on the leather).
fn slides(m: &crate::mesh::Mesh, tris: &[[usize; 3]], field: &Field) -> Vec<f32> {
    let h = field.cell_size();
    let ids: Vec<usize> = (0..tris.len()).collect();
    crate::par::par_map_init(&ids, || field.probe(), |probe, &ti| slide_of(probe, m, tris[ti], h))
}

/// How far spots on one triangle may slide (see `slides`).
fn slide_of(probe: &mut crate::mesh::Probe, m: &crate::mesh::Mesh, t: [usize; 3], h: f32) -> f32 {
    let q = t.map(|i| Vec3::from(m.positions[i]));
    let mid = (q[0] + q[1] + q[2]) / 3.0;
    let e = |a: usize, b: usize| (q[a] + q[b]) * 0.5;
    let off = [q[0], q[1], q[2], mid, e(0, 1), e(1, 2), e(2, 0), (q[0] + mid) * 0.5, (q[1] + mid) * 0.5, (q[2] + mid) * 0.5]
        .iter()
        .map(|&p| probe.sample(p).d.abs())
        .fold(0.0f32, f32::max);
    (off * 1.5 + h).max(1.5 * h)
}

/// How an object looks where it sits, coarsely: the mean color, shading in
/// cracks, roughness and metalness of its surface in each of up to 4 x 4 x 4
/// boxes over its own bounds, from spots spread over its mesh (the same spots
/// for every copy of one mesh). Copies whose looks are `alike` look the same
/// baked once: lights and world-space layers (soot by height, dust, dirt
/// where neighbors come close) differ between them by less than a viewer
/// can see.
pub(crate) struct Look {
    boxes: Vec<([f32; 6], u32)>,
}

/// Spots a `Look` reads.
const LOOK_SPOTS: usize = 1024;
/// How far two looks may differ over the whole object (each channel, 0 to
/// 1): about 5 levels of 255.
const LOOK_TOLERANCE: f32 = 0.02;
/// And in any one box: about 13 levels. A box is a small part of the object
/// (one of up to 64), and a light falling a little differently on one end
/// of two copies set apart (two cellos under one spot, organ towers left
/// and right) is not worth a second set of pictures.
const LOOK_BOX_TOLERANCE: f32 = 0.05;
/// The same for the shading in cracks, in any box: it only dims the room's
/// soft light (a viewer's ambient light), so a box may differ by about 50
/// levels there (where one copy touches a wall or the floor and the other
/// does not), the whole object by 20.
const LOOK_SHADE_TOLERANCE: f32 = 0.2;
const LOOK_SHADE_MEAN_TOLERANCE: f32 = 0.08;

impl Look {
    /// The most two looks differ in any box with enough spots (0 to 1).
    pub(crate) fn difference(&self, other: &Look) -> f32 {
        if self.boxes.len() != other.boxes.len() {
            return 1.0;
        }
        let mut most = 0.0f32;
        for ((a, na), (b, nb)) in self.boxes.iter().zip(&other.boxes) {
            if *na < 4 || *nb < 4 {
                continue;
            }
            for k in 0..6 {
                most = most.max((a[k] / *na as f32 - b[k] / *nb as f32).abs());
            }
        }
        most
    }

    /// The most two looks differ in each channel (red, green, blue, shading
    /// in cracks, roughness, metalness), and the whole objects' mean shading.
    pub(crate) fn channels(&self, other: &Look) -> ([f32; 6], f32) {
        let mut most = [0.0f32; 6];
        for ((a, na), (b, nb)) in self.boxes.iter().zip(&other.boxes) {
            if *na < 4 || *nb < 4 {
                continue;
            }
            for k in 0..6 {
                most[k] = most[k].max((a[k] / *na as f32 - b[k] / *nb as f32).abs());
            }
        }
        (most, (self.mean_shade() - other.mean_shade()).abs())
    }

    fn mean_shade(&self) -> f32 {
        let (s, n) = self.boxes.iter().fold((0.0f32, 0u32), |(s, n), (b, k)| (s + b[3], n + k));
        s / n.max(1) as f32
    }

    pub(crate) fn alike(&self, other: &Look) -> bool {
        if self.boxes.len() != other.boxes.len() {
            return false;
        }
        // Over the whole object (a sack in the dark mill and one out in the
        // yard), then box by box loosely (one lying against a wall).
        let mean = |l: &Look| {
            let (mut s, mut n) = ([0.0f32; 6], 0u32);
            for (b, k) in &l.boxes {
                (0..6).for_each(|j| s[j] += b[j]);
                n += k;
            }
            s.map(|v| v / n.max(1) as f32)
        };
        let (ma, mb) = (mean(self), mean(other));
        if (0..6).any(|k| (ma[k] - mb[k]).abs() > if k == 3 { LOOK_SHADE_MEAN_TOLERANCE } else { LOOK_TOLERANCE }) {
            return false;
        }
        self.boxes.iter().zip(&other.boxes).all(|((a, na), (b, nb))| {
            // Boxes with too few spots say little either way.
            if *na < 4 || *nb < 4 {
                return true;
            }
            (0..6).all(|k| (a[k] / *na as f32 - b[k] / *nb as f32).abs() <= if k == 3 { LOOK_SHADE_TOLERANCE } else { LOOK_BOX_TOLERANCE })
        })
    }

}

/// The `Look` of `mesh` (made from `field`, in its own space) placed by
/// `to_world`, painted as `bake` would (`near`, `pictures`, `ao_scale` as
/// there).
#[allow(clippy::too_many_arguments)]
pub(crate) fn look(mesh: &crate::mesh::Mesh, field: &Field, mats: &crate::material::Materials, to_world: Mat4, near: Option<&Near>, pictures: Option<&crate::picture::Pictures>, ao_scale: f32) -> Look {
    let tris: Vec<[usize; 3]> = mesh.indices.chunks_exact(3).map(|t| [t[0] as usize, t[1] as usize, t[2] as usize]).collect();
    let local = crate::bounds::Aabb::from_points(mesh.positions.iter().map(|&p| Vec3::from(p)));
    let mut cum = Vec::with_capacity(tris.len());
    let mut total = 0.0f32;
    for t in &tris {
        let q = t.map(|i| Vec3::from(mesh.positions[i]));
        total += (q[1] - q[0]).cross(q[2] - q[0]).length() * 0.5;
        cum.push(total);
    }
    if tris.is_empty() || !(total > 0.0) || local.is_empty() {
        return Look { boxes: Vec::new() };
    }
    let size = local.size();
    let side = (size.max_element() / 4.0).max(1e-9);
    let dims = [0, 1, 2].map(|a| ((size[a] / side).ceil() as usize).clamp(1, 4));
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 40) as f32 / (1u64 << 24) as f32
    };
    let spots: Vec<(usize, [f32; 3])> = (0..LOOK_SPOTS)
        .map(|k| {
            let target = (k as f32 + rnd()) / LOOK_SPOTS as f32 * total;
            let ti = cum.partition_point(|&c| c < target).min(tris.len() - 1);
            let (a, b) = (rnd(), rnd());
            let (a, b) = if a + b > 1.0 { (1.0 - a, 1.0 - b) } else { (a, b) };
            (ti, [1.0 - a - b, a, b])
        })
        .collect();
    // Only the triangles the spots are on need how far they may slide.
    let h = field.cell_size();
    let mut slide = vec![1.5 * h; tris.len()];
    {
        let mut probe = field.probe();
        let mut done = vec![false; tris.len()];
        for &(ti, _) in &spots {
            if !std::mem::replace(&mut done[ti], true) {
                slide[ti] = slide_of(&mut probe, mesh, tris[ti], h);
            }
        }
    }
    let world_scale = Mat3::from_mat4(to_world).determinant().abs().cbrt();
    let painter = Painter {
        m: mesh,
        tris: &tris,
        slide: &slide,
        field,
        mats,
        to_world,
        normal_to_world: Mat3::from_mat4(to_world).inverse().transpose(),
        normal_to_local: Mat3::from_mat4(to_world).transpose(),
        world_scale,
        turn: Mat3::from_mat4(to_world) / world_scale,
        h,
        eps: h * 0.02,
        near,
        pictures,
        air: None,
        ao_scale,
    };
    let mut st = painter.state();
    let mut boxes = vec![([0.0f32; 6], 0u32); dims[0] * dims[1] * dims[2]];
    // Random blotches, chips and streaks laid in world space differ between
    // copies but look alike: they are left out, so only what differs for a
    // reason (lights, height, neighbors) counts.
    crate::noise::quietly(|| for &(ti, w) in &spots {
        let t = tris[ti];
        let p = t.iter().zip(w).fold(Vec3::ZERO, |acc, (&i, wi)| acc + Vec3::from(mesh.positions[i]) * wi);
        let nv = t.iter().zip(w).fold(Vec3::ZERO, |acc, (&i, wi)| acc + Vec3::from(mesh.normals[i]) * wi).normalize_or(Vec3::Z);
        let ((c, _, r), _) = painter.spot(&mut st, ti, w, h * world_scale, nv.any_orthonormal_vector(), 1.0, Hint::default());
        let at = ((p - local.min) / side).floor();
        let k = [0, 1, 2].map(|a| (at[a].max(0.0) as usize).min(dims[a] - 1));
        let b = &mut boxes[k[0] + dims[0] * (k[1] + dims[1] * k[2])];
        for (j, v) in [c[0], c[1], c[2], r[0], r[1], r[2]].into_iter().enumerate() {
            b.0[j] += v as f32 / 255.0;
        }
        b.1 += 1;
    });
    Look { boxes }
}

/// What `bake` reads for one pixel: the object's distances, its neighbors',
/// the pictures laid on it and the air around it.
type PixelState<'a> = (crate::mesh::Probe<'a>, Option<NearProbe<'a>>, Option<crate::picture::PictureProbe<'a>>, Option<crate::mesh::Probe<'a>>);
/// A pixel's color and how solid, normal, and (shading in cracks, roughness, metalness).
type Pixel = ([u8; 4], [u8; 3], [u8; 3]);

/// Lattice step for the slowly changing parts of a pixel (see `bake`).
const LATTICE: usize = 4;

/// The slowly changing parts of a baked spot: how worn and how dirty, the
/// shading in its cracks, which way it faces and its material.
#[derive(Clone, Copy, Debug)]
struct Smooth {
    worn: f32,
    dirty: f32,
    ao: f32,
    n: Vec3,
    m: u32,
}

/// Those parts already known for a pixel (from its lattice corners).
#[derive(Clone, Copy, Debug, Default)]
struct Hint {
    worn: Option<f32>,
    dirty: Option<f32>,
    ao: Option<f32>,
}

/// The parts a pixel can take from its four lattice corners (`corners`:
/// top left, top right, bottom left, bottom right; `t`: where it lies between
/// them): only when all four are on its patch (`chart`), on one material, and
/// face within about 8 degrees of each other. No wear or dirt where none of
/// the corners has any; the shading in cracks blended from theirs when they
/// differ by under 2%.
fn hint_from(corners: &[&Option<(u32, Smooth)>; 4], chart: u32, t: [f32; 2]) -> Hint {
    let mut c = [Smooth { worn: 0.0, dirty: 0.0, ao: 1.0, n: Vec3::Z, m: 0 }; 4];
    for (k, corner) in corners.iter().enumerate() {
        match corner {
            Some((ch, sm)) if *ch == chart => c[k] = *sm,
            _ => return Hint::default(),
        }
    }
    if c.iter().any(|k| k.m != c[0].m || k.n.dot(c[0].n) < 0.99) {
        return Hint::default();
    }
    let none = |v: [f32; 4]| v.iter().all(|&x| x <= 0.0).then_some(0.0);
    let ao = [c[0].ao, c[1].ao, c[2].ao, c[3].ao];
    let (lo, hi) = ao.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let top = ao[0] + (ao[1] - ao[0]) * t[0];
    let bottom = ao[2] + (ao[3] - ao[2]) * t[0];
    Hint {
        worn: none([c[0].worn, c[1].worn, c[2].worn, c[3].worn]),
        dirty: none([c[0].dirty, c[1].dirty, c[2].dirty, c[3].dirty]),
        ao: (hi - lo <= 0.02).then_some(top + (bottom - top) * t[1]),
    }
}

/// The shape's direction at `p`: its slope from four reads `eps` around it.
fn grad(probe: &mut crate::mesh::Probe, p: Vec3, eps: f32) -> Vec3 {
    const K: [Vec3; 4] = [Vec3::new(1.0, -1.0, -1.0), Vec3::new(-1.0, -1.0, 1.0), Vec3::new(-1.0, 1.0, -1.0), Vec3::new(1.0, 1.0, 1.0)];
    let mut d4 = [0.0f32; 4];
    probe.eval_many(&K.map(|k| p + k * eps), &mut d4);
    (K[0] * d4[0] + K[1] * d4[1] + K[2] * d4[2] + K[3] * d4[3]).normalize_or_zero()
}

/// Which patch each triangle is in: triangles that share a corner are in one.
fn charts_of(tris: &[[usize; 3]], vertices: usize) -> Vec<u32> {
    let mut up: Vec<u32> = (0..vertices as u32).collect();
    fn root(up: &mut [u32], mut i: u32) -> u32 {
        while up[i as usize] != i {
            up[i as usize] = up[up[i as usize] as usize];
            i = up[i as usize];
        }
        i
    }
    for t in tris {
        let a = root(&mut up, t[0] as u32);
        for &v in &t[1..] {
            let b = root(&mut up, v as u32);
            if a != b {
                up[b as usize] = a;
            }
        }
    }
    tris.iter().map(|t| root(&mut up, t[0] as u32)).collect()
}

/// An RGB picture as PNG bytes.
pub fn png_rgb(rgb: &[u8], size: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, size, size);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        // Smaller files: the pictures ride inside the .glb.
        enc.set_compression(png::Compression::Best);
        enc.set_adaptive_filter(png::AdaptiveFilterType::Adaptive);
        let mut w = enc.write_header().expect("png header");
        w.write_image_data(rgb).expect("png data");
    }
    out
}

/// The color picture as a JPEG: several times smaller than a PNG for painted
/// and patterned surfaces, and every viewer reads it. Colors at full detail
/// (no halved color resolution), so thin painted lines stay sharp.
/// Color and how solid, as a PNG with an alpha channel.
pub fn png_rgba(rgb: &[u8], alpha: &[u8], size: u32) -> Vec<u8> {
    let rgba: Vec<u8> = rgb.chunks_exact(3).zip(alpha).flat_map(|(c, &a)| [c[0], c[1], c[2], a]).collect();
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, size, size);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Best);
        enc.set_adaptive_filter(png::AdaptiveFilterType::Adaptive);
        let mut w = enc.write_header().expect("png header");
        w.write_image_data(&rgba).expect("png data");
    }
    out
}

pub fn jpeg_rgb(rgb: &[u8], size: u32) -> Vec<u8> {
    jpeg_rgb_at(rgb, size, 90)
}

fn jpeg_rgb_at(rgb: &[u8], size: u32, quality: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = jpeg_encoder::Encoder::new(&mut out, quality);
    enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
    enc.encode(rgb, size as u16, size as u16, jpeg_encoder::ColorType::Rgb).expect("jpeg");
    out
}

/// The normal picture: as a JPEG when that is much smaller than a PNG.
/// Bumps from patterns (cloth, brick, wood) are fine noise that a PNG
/// barely shrinks: half of a scene's file was its normal pictures. As a
/// JPEG at quality 92 each pixel's direction moves by about a degree on
/// average, which no one sees in the bumps; flat ones stay PNGs (smaller).
pub fn normal_picture(rgb: &[u8], size: u32) -> Vec<u8> {
    let png = png_rgb(rgb, size);
    let jpeg = jpeg_rgb_at(rgb, size, 92);
    if jpeg.len() * 5 < png.len() * 4 { jpeg } else { png }
}

/// A picture's type, by its first bytes (PNG or JPEG).
pub fn mime_of(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0xff, 0xd8]) { "image/jpeg" } else { "image/png" }
}

/// How an object's pixels are shared out (see `texel_plan`).
#[derive(Clone, Debug)]
pub struct TexelPlan {
    /// The picture's size.
    pub size: u32,
    /// Per triangle: how much larger its patch is laid in the picture than
    /// a plain one (1 for plain).
    pub boost: Vec<f32>,
    /// About how wide a pixel is on plain patches, and on those with a
    /// sticker or paint border (object space), as planned.
    pub plain_pixel: f32,
    pub fine_pixel: f32,
    /// How much larger the patches are laid than planned, when the picture
    /// is bigger than they need (1 when not).
    pub spare: f32,
    /// Whether every triangle is plain (one look, no pattern, paint border or
    /// sticker): only light and shade on it, which change slowly.
    pub plain: bool,
    /// Whether the size was worked out here (not asked for).
    pub auto: bool,
}

/// What a triangle shows, for its share of pixels (see `texel_plan`).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Detail {
    /// One material without fine detail (or only lights on it).
    Plain,
    /// A material with a pattern, wear, dirt or layers.
    Material,
    /// A border between materials or paints: a sticker's letters.
    Border,
}

/// Picture size and pixels for an object's mesh `m` (made from `field`):
/// about two pixels per `cell` everywhere (see `auto_size`), and where paint
/// borders are on an object with a sticker, two per `sticker_cell`. When the
/// picture is capped (`asked` or `max`), plain patches give up their pixels
/// first. A 15 m steel frame with a 10 cm worn yellow band kept 6 pixels
/// across the band, smeared; a sticker on a 7 cm cup made the whole cup as
/// fine as its letters (1.2 MB of pictures).
pub fn texel_plan(m: &crate::mesh::Mesh, field: &Field, mats: &crate::material::Materials, cell: f32, sticker_cell: Option<f32>, asked: Option<u32>, max: u32) -> TexelPlan {
    let tris: Vec<[usize; 3]> = m.indices.chunks_exact(3).map(|t| [t[0] as usize, t[1] as usize, t[2] as usize]).collect();
    let area: Vec<f32> = tris
        .iter()
        .map(|t| {
            let q = t.map(|i| Vec3::from(m.positions[i]));
            (q[1] - q[0]).cross(q[2] - q[0]).length() * 0.5
        })
        .collect();
    let detailed = |i: u32| mats.list.get(i as usize).is_some_and(|x| x.detailed());
    let used: std::collections::BTreeSet<u32> = m.triangle_materials().into_iter().collect();
    let sticker = sticker_cell.filter(|&c| c < cell);
    // Only one kind of surface (and no sticker): one density everywhere.
    let one = sticker.is_none() && used.len() <= 1;
    // The finest a material's own detail is (object space): a pattern's
    // size over three, wear's width (none: 0).
    let finest = |i: u32| -> f32 {
        mats.list.get(i as usize).map_or(f32::INFINITY, |x| {
            let p = x.pattern.as_ref().map_or(f32::INFINITY, |p| p.scale / 3.0);
            let w = x.wear.as_ref().map_or(f32::INFINITY, |w| w.width);
            p.min(w)
        })
    };
    let detail: Vec<(Detail, f32)> = if one {
        let d = if used.iter().any(|&i| detailed(i)) { Detail::Material } else { Detail::Plain };
        vec![(d, used.iter().map(|&i| finest(i)).fold(f32::INFINITY, f32::min)); tris.len()]
    } else {
        // Spots over each triangle (and near its corners): another
        // material among them is a border, of paint or of parts.
        const SPOTS: [[f32; 3]; 10] = [
            [1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0],
            [2.0 / 3.0, 1.0 / 6.0, 1.0 / 6.0],
            [1.0 / 6.0, 2.0 / 3.0, 1.0 / 6.0],
            [1.0 / 6.0, 1.0 / 6.0, 2.0 / 3.0],
            [0.9, 0.05, 0.05],
            [0.05, 0.9, 0.05],
            [0.05, 0.05, 0.9],
            [0.45, 0.45, 0.1],
            [0.1, 0.45, 0.45],
            [0.45, 0.1, 0.45],
        ];
        let h = field.cell_size();
        let ids: Vec<usize> = (0..tris.len()).collect();
        crate::par::par_map_init(&ids, || field.probe(), |probe, &ti| {
            let q = tris[ti].map(|i| Vec3::from(m.positions[i]));
            let n = (q[1] - q[0]).cross(q[2] - q[0]).normalize_or_zero();
            let mut first = None;
            let mut kind = Detail::Plain;
            let mut fine = f32::INFINITY;
            // A sticker is at least 24 of its cells across: spots no more
            // than 8 apart find it on a big triangle (a 2 cm label on a
            // 60 cm box side made of two).
            let grid: Vec<[f32; 3]> = match sticker {
                Some(c) => {
                    let k = ((2.0 * area[ti]).sqrt() / (8.0 * c)).ceil().clamp(1.0, 64.0) as usize;
                    (0..k).flat_map(|i| (0..k - i).map(move |j| (i, j))).map(|(i, j)| {
                        let (a, b) = ((i as f32 + 1.0 / 3.0) / k as f32, (j as f32 + 1.0 / 3.0) / k as f32);
                        [1.0 - a - b, a, b]
                    }).collect()
                }
                None => Vec::new(),
            };
            for w in SPOTS.into_iter().chain(grid) {
                // (A hair inside, as the pixels read it.)
                let mi = probe.sample(q[0] * w[0] + q[1] * w[1] + q[2] * w[2] - n * (0.1 * h)).m;
                if first.is_some_and(|f| f != mi) {
                    kind = Detail::Border;
                }
                if detailed(mi) && kind == Detail::Plain {
                    kind = Detail::Material;
                }
                fine = fine.min(finest(mi));
                first = Some(mi);
            }
            (kind, fine)
        })
    };
    // Pixels per unit length each kind wants for the picture's size: two
    // per cell (a sticker's where it has one).
    let want = |d: Detail| match d {
        Detail::Border => 2.0 / sticker.unwrap_or(cell).max(1e-9),
        _ => 2.0 / cell.max(1e-9),
    };
    // And for its share of the picture: what the detail itself is fine
    // enough for (a pixel per wear width, three per pattern) and borders
    // twice as sharp, taken from plain parts first.
    let eager = |(d, fine): (Detail, f32)| match d {
        Detail::Plain => want(d),
        Detail::Material => want(d).max(1.0 / fine.max(1e-9)),
        Detail::Border => want(d).max(2.0 * want(Detail::Plain)).max(1.0 / fine.max(1e-9)),
    };
    let sum = |f: &dyn Fn(Detail) -> bool, w: &dyn Fn((Detail, f32)) -> f32| -> f32 { area.iter().zip(&detail).filter(|(_, d)| f(d.0)).map(|(a, &d)| a * w(d) * w(d)).sum() };
    let plain_need = sum(&|d| d == Detail::Plain, &|d| want(d.0));
    // Patches fill about half the picture (see `auto_size`).
    // (A pattern finer than the cell asks for its pixels on its own parts
    // only: 3 cm grain on a few flower pots no longer made the leaves around
    // them, the whole object, as fine.)
    let size = asked.unwrap_or_else(|| ((sum(&|d| d != Detail::Plain, &|(d, fine)| want(d).max(1.0 / fine.max(1e-9))) + plain_need) / 0.5).sqrt().max(1.0).log2().ceil().exp2().clamp(256.0, max as f32) as u32);
    let budget = (size as f32).powi(2) * 0.5;
    let fine_need = sum(&|d| d != Detail::Plain, &eager);
    // Detail first (up to three quarters of the picture when there are
    // plain parts too), plain parts in what is left.
    let fine_k = if fine_need > 0.0 { (budget * if plain_need > 0.0 { 0.75 } else { 1.0 } / fine_need).sqrt().min(1.0) } else { 1.0 };
    let plain_k = if plain_need > 0.0 { ((budget - fine_need * fine_k * fine_k).max(budget * 0.25) / plain_need).sqrt().min(1.0) } else { fine_k };
    let base = want(Detail::Plain) * plain_k;
    let boost: Vec<f32> = detail.iter().map(|&d| if d.0 == Detail::Plain { 1.0 } else { (eager(d) * fine_k / base).clamp(1.0, 16.0) }).collect();
    if std::env::var_os("CODETO3D_TEXEL_DEBUG").is_some() {
        let count = |k: Detail| detail.iter().filter(|d| d.0 == k).count();
        eprintln!(
            "texel plan: cell {cell} sticker {sticker:?} size {size}: {} plain, {} material, {} border triangles; need fine {fine_need:.0} plain {plain_need:.0}; k {fine_k:.2} {plain_k:.2}; boost max {:.2}",
            count(Detail::Plain),
            count(Detail::Material),
            count(Detail::Border),
            boost.iter().copied().fold(0.0f32, f32::max)
        );
    }
    // The patches are laid as large as the picture lets them (see
    // `uv::unwrap_boosted`): a picture bigger than they need (a textureSize
    // asked for) makes every pixel smaller than planned. Said as laid, not
    // as planned: 3 mm labels on a 2048-pixel picture were said to get
    // 2.6 mm pixels while they got 0.1 mm.
    let laid: f32 = area.iter().zip(&boost).map(|(a, b)| a * (b * base).powi(2)).sum();
    let spare = if laid > 0.0 { (budget / laid).sqrt().max(1.0) } else { 1.0 };
    let fine = detail.iter().zip(&boost).filter(|(d, _)| d.0 != Detail::Plain).map(|(_, b)| b * base).fold(base, f32::max);
    TexelPlan {
        size,
        boost,
        plain_pixel: 1.0 / (base * spare).max(1e-9),
        fine_pixel: 1.0 / (fine * spare).max(1e-9),
        spare,
        plain: detail.iter().all(|d| d.0 == Detail::Plain),
        auto: asked.is_none(),
    }
}

/// How many pixels per unit length the triangles `boost` lifts above 1 got
/// in the layout `u` (of the same mesh), with how many they were planned
/// (`plan.boost` over `plan.plain_pixel`); None when none is lifted.
pub fn boosted_density(u: &Unwrapped, size: u32, plan: &TexelPlan) -> Option<(f32, f32)> {
    let (mut uv, mut area, mut planned) = (0.0f32, 0.0f32, 0.0f32);
    for (ti, t) in u.mesh.indices.chunks_exact(3).enumerate() {
        let b = plan.boost.get(ti).copied().unwrap_or(1.0);
        if b <= 1.0 {
            continue;
        }
        let q = |i: u32| Vec3::from(u.mesh.positions[i as usize]);
        let w = |i: u32| Vec2::from(u.uvs[i as usize]) * size as f32;
        let a = (q(t[1]) - q(t[0])).cross(q(t[2]) - q(t[0])).length() * 0.5;
        uv += ((w(t[1]) - w(t[0])).perp_dot(w(t[2]) - w(t[0])) * 0.5).abs();
        area += a;
        planned += a * (b / (plan.plain_pixel * plan.spare)).powi(2);
    }
    (area > 0.0).then(|| ((uv / area).sqrt(), (planned / area).sqrt()))
}

/// A picture size for an object: about two pixels per meshing cell across its
/// surface, as a power of two from 256 to `max`.
pub fn auto_size(m: &crate::mesh::Mesh, cell: f32, max: u32) -> u32 {
    let area: f32 = m
        .indices
        .chunks_exact(3)
        .map(|t| {
            let p = |i: u32| Vec3::from(m.positions[i as usize]);
            (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length() * 0.5
        })
        .sum();
    // Patches fill about half the picture.
    let texels = area / (cell * 0.5).powi(2) / 0.5;
    let side = texels.sqrt().max(1.0);
    side.log2().ceil().exp2().clamp(256.0, max as f32) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A neighbor counts by its surface, not its box: two posts far apart on
    /// either side have a box around the object, but nothing within reach.
    #[test]
    fn near_list_goes_by_surface_not_box() {
        let shape = |v: serde_json::Value| {
            let node: crate::ir::Node = serde_json::from_value(v).unwrap();
            std::sync::Arc::new(crate::sdf::compile_standalone(&node, Vec3::ONE).unwrap())
        };
        let post = |x: f32| serde_json::json!({ "op": "transform", "translate": [x, 0.0, 0.0], "child": { "op": "box", "size": [0.2, 0.2, 0.2] } });
        let placed_of = |path: &str, s: std::sync::Arc<crate::sdf::Sdf>| {
            let bounds = crate::bounds::bounds(&s);
            Placed { path: path.into(), world: Mat4::IDENTITY, shape: s, bounds, digest: Default::default(), tape: Default::default() }
        };
        let me = shape(serde_json::json!({ "op": "box", "size": [0.1, 0.1, 0.1] }));
        let placed = vec![
            placed_of("me", me.clone()),
            placed_of("posts", shape(serde_json::json!({ "op": "union", "children": [post(-3.0), post(3.0)] }))),
            placed_of("close", shape(post(0.3))),
        ];
        let mesh = crate::mesh::Mesh {
            positions: vec![[-0.05, -0.05, 0.05], [0.05, -0.05, 0.05], [0.0, 0.05, 0.05]],
            indices: vec![0, 1, 2],
            ..Default::default()
        };
        let list = near_list(&placed, "me", &mesh, Mat4::IDENTITY, 0.0, 0.1);
        assert_eq!(list, vec![2]);
    }

    /// The boxed-up neighbor field gives the true distance wherever it is
    /// within `reach` (a box that answered with one rough number for all its
    /// points baked dirt as blocks), and at least `reach` elsewhere.
    #[test]
    fn near_objects_give_true_distances_within_reach() {
        let node: crate::ir::Node = serde_json::from_value(serde_json::json!({
            "op": "union", "children": [
                { "op": "transform", "translate": [0.0, 0.1, 0.0], "child": { "op": "box", "size": [0.2, 0.2, 0.2] } },
                { "op": "transform", "translate": [0.3, 0.05, 0.1], "child": { "op": "sphere", "radius": 0.05 } }
            ]
        }))
        .unwrap();
        let sdf = crate::sdf::compile_standalone(&node, Vec3::ONE).unwrap();
        let full = crate::tape::Tape::compile(&sdf);
        let reach = 0.03;
        let region = crate::bounds::Aabb::new(Vec3::new(-0.3, -0.1, -0.3), Vec3::new(0.5, 0.4, 0.3));
        let near = Near::new(crate::tape::Tape::compile(&sdf), region, reach * 0.5, reach);
        let (mut probe, mut ev) = (near.probe(), crate::tape::Evaluator::new(&full));
        let mut s = 12345u32;
        let mut r = || {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            (s >> 8) as f32 / (1u32 << 24) as f32
        };
        for _ in 0..20000 {
            let p = region.min + Vec3::new(r(), r(), r()) * region.size();
            let (want, got) = (ev.eval(p), probe.eval(p));
            if want < reach {
                assert!((want - got).abs() < 1e-5, "at {p}: {got}, should be {want}");
            } else {
                assert!(got >= reach - 1e-5, "at {p}: {got}, should be at least {reach}");
            }
        }
    }

    /// Many small parts close together (a long tape in each box, so boxes are
    /// cut again), with a seeded random point list.
    fn crowd() -> (crate::sdf::Sdf, impl FnMut() -> f32) {
        let children: Vec<serde_json::Value> = (0..40)
            .map(|k| {
                let (x, z) = ((k % 8) as f32 * 0.07, (k / 8) as f32 * 0.07);
                serde_json::json!({ "op": "transform", "translate": [x, 0.03 * (k % 3) as f32, z], "child": { "op": "sphere", "radius": 0.02 + 0.002 * (k % 5) as f32 } })
            })
            .collect();
        let node: crate::ir::Node = serde_json::from_value(serde_json::json!({ "op": "union", "children": children })).unwrap();
        let sdf = crate::sdf::compile_standalone(&node, Vec3::ONE).unwrap();
        let mut s = 777u32;
        (sdf, move || {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            (s >> 8) as f32 / (1u32 << 24) as f32
        })
    }

    #[test]
    fn the_least_with_neighbors_is_the_same_to_the_bit() {
        // min_with(p, own) skips boxes that cannot give less than `own`: the
        // answer must be own.min(the neighbors' value), bit for bit.
        let (sdf, mut r) = crowd();
        let full = crate::tape::Tape::compile(&sdf);
        let reach = 0.2;
        let region = crate::bounds::Aabb::new(Vec3::splat(-0.25), Vec3::new(0.75, 0.35, 0.6));
        // Big boxes, so their tapes are long and they are cut again.
        let near = Near::new(crate::tape::Tape::compile(&sdf), region, 0.5, reach);
        let (mut probe, mut ev) = (near.probe(), crate::tape::Evaluator::new(&full));
        let mut skipped = 0;
        for k in 0..20000 {
            let p = region.min + Vec3::new(r(), r(), r()) * region.size();
            let own = r() * 0.15;
            let all = ev.eval(p);
            let got = probe.min_with(p, own);
            if all < reach {
                assert_eq!(got.to_bits(), own.min(all).to_bits(), "#{k} at {p}, own {own}: {got}, should be {}", own.min(all));
            } else {
                assert!(got >= own.min(reach) - 1e-6, "#{k} at {p}");
            }
            skipped += (own < all) as usize;
        }
        assert!(skipped > 1000);
        assert!(near.cells.iter().filter_map(|c| c.get()).any(|l| l.subs.is_some()), "no box was cut again");
        // Spots on the far side of the region (a ground's underside shaded straight down) stay in it.
        let p = Vec3::new(0.3, region.min.y, 0.2);
        assert_eq!(probe.min_with(p, 1.0).to_bits(), 1.0f32.min(ev.eval(p)).to_bits());
    }

    #[test]
    fn the_air_around_a_field_reads_as_the_whole_shape() {
        let (sdf, mut r) = crowd();
        let field = crate::mesh::field_over(&sdf, &crate::bounds::bounds(&sdf), 0.01);
        let air = field.air_around(0.4, 64.0);
        let full = crate::tape::Tape::compile(&sdf);
        let (mut a, mut ev) = (air.probe(), crate::tape::Evaluator::new(&full));
        let b = crate::bounds::bounds(&sdf).expand(0.4);
        for _ in 0..20000 {
            let p = b.min + Vec3::new(r(), r(), r()) * b.size();
            let (want, got) = (ev.sample(p).d, a.sample(p).d);
            assert_eq!(want.to_bits(), got.to_bits(), "at {p}: {got}, should be {want}");
        }
    }

    #[test]
    fn the_air_among_many_small_parts_reads_as_the_whole_shape() {
        // 512 needles in a small cloud: the air regions beside it keep many of
        // them, so they are cut into smaller boxes; each box's tape must give
        // the whole shape's values to the bit.
        let children: Vec<serde_json::Value> = (0..512)
            .map(|k| {
                let p = [(k % 8) as f32 * 0.002, ((k / 8) % 8) as f32 * 0.0021, (k / 64) as f32 * 0.0019];
                serde_json::json!({ "op": "transform", "translate": p, "child": { "op": "sphere", "radius": 0.0004 + 0.0001 * (k % 4) as f32 } })
            })
            .collect();
        let node: crate::ir::Node = serde_json::from_value(serde_json::json!({ "op": "union", "children": children })).unwrap();
        let sdf = crate::sdf::compile_standalone(&node, Vec3::ONE).unwrap();
        // The cloud with air all round it, in cells of half a millimeter.
        let b = crate::bounds::bounds(&sdf).expand(0.03);
        let field = crate::mesh::field_with_air(&sdf, &b, 0.0005);
        let full = crate::tape::Tape::compile(&sdf);
        let (mut a, mut ev) = (field.probe(), crate::tape::Evaluator::new(&full));
        let mut s = 99u32;
        let mut r = move || {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            (s >> 8) as f32 / (1u32 << 24) as f32
        };
        for _ in 0..20000 {
            let p = b.min + Vec3::new(r(), r(), r()) * b.size();
            let (want, got) = (ev.sample(p).d, a.sample(p).d);
            assert_eq!(want.to_bits(), got.to_bits(), "at {p}: {got}, should be {want}");
        }
        assert!(field.air_boxes_made() > 0, "the air regions were not cut into smaller boxes");
    }
}
