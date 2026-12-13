//! Objects kept from the last build.
//!
//! Making an object's surface (the grid, cleaning it up, simplifying) takes
//! most of a build, and `render`, `inspect` and `build` each build the model
//! again. The surface depends only on the object's own shape and settings,
//! the scene's materials, shared shapes and pictures, and this program. So it
//! is kept on disk under a key made from all of those, and the next command
//! that asks for the same object loads it instead: moving an object, or
//! changing another one, makes nothing again. CODETO3D_NO_CACHE turns it off.

use glam::Vec3;

use crate::mesh::Mesh;

/// What a kept object holds: its surface and what was found making it.
pub(crate) struct Kept {
    pub mesh: Mesh,
    pub crumbs: Vec<Vec3>,
    /// The field's grid (see `mesh::Field::grid`).
    pub grid: (Vec3, f32, [usize; 3]),
    /// The cell size the object was made with.
    pub cell: f32,
    pub packed: bool,
    pub auto_detail: Option<f32>,
    pub too_thin: Option<(f32, f32, bool)>,
    /// A small thin spot automatic detail left at the object's cells.
    pub coarse: Option<Coarse>,
    pub surface_materials: Vec<u32>,
    pub joined: Vec<[u32; 2]>,
    pub finest_cell: f32,
    pub made_exact: bool,
    /// The material table's names when it was made: material numbers are
    /// places in the table, which moves when the scene's materials change.
    pub names: Vec<String>,
    /// For a skinned mesh: its edges too coarse for the weights it was made
    /// for (see `skin_coarse` in lib.rs), to judge a change of weights by.
    pub skin_coarse: Vec<u32>,
}

/// A thin spot on a small share of a big object's surface, left at the
/// object's cells (finer cells all over would cost minutes): how thick it is,
/// the cells it asked for, its share of the surface and its box (object space).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Coarse {
    pub wall: f32,
    pub want: f32,
    pub share: f32,
    pub at: [f32; 6],
}

impl Kept {
    /// Material numbers made for the table `names` turned into this scene's
    /// (`now`); none when one of its materials is no longer there.
    pub fn renumber(mut self, now: &[String]) -> Option<Kept> {
        if self.names == now {
            return Some(self);
        }
        let to: Vec<Option<u32>> = self.names.iter().map(|n| now.iter().position(|m| m == n).map(|i| i as u32)).collect();
        let one = |m: u32| to.get(m as usize).copied().flatten();
        let pack = crate::borders::PACK;
        for m in self.mesh.materials.iter_mut().chain(self.surface_materials.iter_mut()) {
            *m = one(*m)?;
        }
        for m in &mut self.mesh.face_materials {
            *m = (*m / pack) * pack + one(*m % pack)?;
        }
        self.names = now.to_vec();
        Some(self)
    }
}

/// Where the object made from `inputs` is kept: none on the web (no disk) or
/// when CODETO3D_NO_CACHE is set.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn key(inputs: &[&[u8]]) -> Option<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    if std::env::var_os("CODETO3D_NO_CACHE").is_some() {
        return None;
    }
    let built = program_hash()?;
    let hash = |salt: u8| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        salt.hash(&mut h);
        built.hash(&mut h);
        env!("CARGO_PKG_VERSION").hash(&mut h);
        for i in inputs {
            i.hash(&mut h);
        }
        h.finish()
    };
    Some(dir().join(format!("{:016x}{:016x}.bin", hash(1), hash(2))))
}

/// The program itself, by its bytes: a new build may make objects differently,
/// but a file only touched (a newer date) or copied elsewhere keeps what it made.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn program_hash() -> Option<u64> {
    use std::hash::{Hash, Hasher};
    static HASH: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *HASH.get_or_init(|| {
        let bytes = std::fs::read(std::env::current_exe().ok()?).ok()?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut h);
        Some(h.finish())
    })
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn key(_: &[&[u8]]) -> Option<std::path::PathBuf> {
    None
}

fn dir() -> std::path::PathBuf {
    std::env::temp_dir().join("codeto3d-objects")
}

/// At most this much on disk; the longest unused go first. Big enough for
/// several people (or helpers) working on big scenes at once, unless the disk
/// is nearly full (see `KEEP_FREE`).
const MOST_BYTES: u64 = 8 << 30;
/// Left free on the disk (the kept files shrink to keep it so)...
const KEEP_FREE: u64 = 3 << 30;
/// ...but down to no less than this.
const LEAST_BYTES: u64 = 256 << 20;

/// Free bytes on the disk holding `dir` (none where it cannot be told).
#[cfg(windows)]
fn free_bytes(dir: &std::path::Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(dir: *const u16, free_to_caller: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    // SAFETY: a zero-ended wide string and valid out pointers (null for the
    // ones not wanted, which the call allows).
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
fn free_bytes(_dir: &std::path::Path) -> Option<u64> {
    None
}

const MAGIC: &[u8; 8] = b"c3dkept3";

pub(crate) fn load(path: &std::path::Path) -> Option<Kept> {
    let bytes = std::fs::read(path).ok()?;
    let mut r = Reader { b: &bytes, at: 0 };
    if r.take(8)? != MAGIC {
        return None;
    }
    let mesh = Mesh {
        positions: r.v3s()?,
        normals: r.v3s()?,
        colors: r.v3s()?,
        materials: r.u32s()?,
        indices: r.u32s()?,
        face_materials: r.u32s()?,
        face_regions: r.u32s()?,
    };
    let crumbs = r.v3s()?.into_iter().map(Vec3::from).collect();
    let origin = Vec3::from(r.v3()?);
    let h = r.f32()?;
    let n = [r.u32()? as usize, r.u32()? as usize, r.u32()? as usize];
    let cell = r.f32()?;
    let packed = r.u32()? != 0;
    let auto_detail = r.some()?.then(|| r.f32()).flatten();
    let too_thin = if r.some()? { Some((r.f32()?, r.f32()?, r.u32()? != 0)) } else { None };
    let coarse = if r.some()? {
        Some(Coarse { wall: r.f32()?, want: r.f32()?, share: r.f32()?, at: [r.f32()?, r.f32()?, r.f32()?, r.f32()?, r.f32()?, r.f32()?] })
    } else {
        None
    };
    let surface_materials = r.u32s()?;
    let joined = r.u32s()?.chunks_exact(2).map(|p| [p[0], p[1]]).collect();
    let finest_cell = r.f32()?;
    let made_exact = r.u32()? != 0;
    let count = r.u32()? as usize;
    let mut names = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        let n = r.u32()? as usize;
        names.push(String::from_utf8(r.take(n)?.to_vec()).ok()?);
    }
    let skin_coarse = r.u32s()?;
    (r.at == bytes.len()).then_some(())?;
    // Used: the newest kept go last when room is made.
    if let Ok(f) = std::fs::File::options().append(true).open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
    Some(Kept { mesh, crumbs, grid: (origin, h, n), cell, packed, auto_detail, too_thin, coarse, surface_materials, joined, finest_cell, made_exact, names, skin_coarse })
}

/// Bytes kept under `path` (see `save_bytes`).
pub(crate) fn load_bytes(path: &std::path::Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    let rest = bytes.strip_prefix(BYTES_MAGIC)?.to_vec();
    if let Ok(f) = std::fs::File::options().append(true).open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
    Some(rest)
}

const BYTES_MAGIC: &[u8; 8] = b"c3dbyte1";

/// Keeps any bytes under `path` (made by `key`), for the next command.
pub(crate) fn save_bytes(path: &std::path::Path, bytes: &[u8]) {
    let mut w = BYTES_MAGIC.to_vec();
    w.extend_from_slice(bytes);
    put(path, &w);
}

pub(crate) fn save(path: &std::path::Path, k: &Kept) {
    let mut w = Vec::new();
    w.extend_from_slice(MAGIC);
    let m = &k.mesh;
    v3s(&mut w, &m.positions);
    v3s(&mut w, &m.normals);
    v3s(&mut w, &m.colors);
    u32s(&mut w, &m.materials);
    u32s(&mut w, &m.indices);
    u32s(&mut w, &m.face_materials);
    u32s(&mut w, &m.face_regions);
    v3s(&mut w, &k.crumbs.iter().map(|c| c.to_array()).collect::<Vec<_>>());
    let (origin, h, n) = k.grid;
    for x in origin.to_array() {
        w.extend_from_slice(&x.to_le_bytes());
    }
    w.extend_from_slice(&h.to_le_bytes());
    for x in n {
        w.extend_from_slice(&(x as u32).to_le_bytes());
    }
    w.extend_from_slice(&k.cell.to_le_bytes());
    w.extend_from_slice(&(k.packed as u32).to_le_bytes());
    w.extend_from_slice(&(k.auto_detail.is_some() as u32).to_le_bytes());
    if let Some(a) = k.auto_detail {
        w.extend_from_slice(&a.to_le_bytes());
    }
    w.extend_from_slice(&(k.too_thin.is_some() as u32).to_le_bytes());
    if let Some((a, b, c)) = k.too_thin {
        w.extend_from_slice(&a.to_le_bytes());
        w.extend_from_slice(&b.to_le_bytes());
        w.extend_from_slice(&(c as u32).to_le_bytes());
    }
    w.extend_from_slice(&(k.coarse.is_some() as u32).to_le_bytes());
    if let Some(c) = k.coarse {
        for x in [c.wall, c.want, c.share].into_iter().chain(c.at) {
            w.extend_from_slice(&x.to_le_bytes());
        }
    }
    u32s(&mut w, &k.surface_materials);
    u32s(&mut w, &k.joined.iter().flatten().copied().collect::<Vec<_>>());
    w.extend_from_slice(&k.finest_cell.to_le_bytes());
    w.extend_from_slice(&(k.made_exact as u32).to_le_bytes());
    w.extend_from_slice(&(k.names.len() as u32).to_le_bytes());
    for n in &k.names {
        w.extend_from_slice(&(n.len() as u32).to_le_bytes());
        w.extend_from_slice(n.as_bytes());
    }
    u32s(&mut w, &k.skin_coarse);
    put(path, &w);
}

fn put(path: &std::path::Path, w: &[u8]) {
    // Written whole, then put in place: a reader never sees half a file.
    let Some(dir) = path.parent() else { return };
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::create_dir_all(dir).is_ok() && std::fs::write(&tmp, w).is_ok() && std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    // Room made (see `to_remove`).
    if let Ok(list) = std::fs::read_dir(dir) {
        let files: Vec<(std::time::SystemTime, u64, std::path::PathBuf)> = list
            .flatten()
            .filter_map(|e| {
                let md = e.metadata().ok()?;
                Some((md.modified().ok()?, md.len(), e.path()))
            })
            .collect();
        let total: u64 = files.iter().map(|f| f.1).sum();
        // Never the disk's last few GB: the rest of the computer needs them.
        let most = match free_bytes(dir) {
            Some(free) => {
                let most = MOST_BYTES.min((total + free).saturating_sub(KEEP_FREE)).max(LEAST_BYTES);
                if most < MOST_BYTES && total > most {
                    low_disk_note(free, most);
                }
                most
            }
            None => MOST_BYTES,
        };
        for old in to_remove(files, total, most, std::time::SystemTime::now()) {
            let _ = std::fs::remove_file(old);
        }
    }
}

/// Which kept files go so that at most `most` bytes stay: the largest
/// `age x size` first. A placed scene, a rope or a cloth is a few KB that took
/// seconds to work out; an object's mesh is megabytes made again quickly. By
/// age alone, on a nearly full disk (the kept files cut to a few hundred MB,
/// shared by everyone working on the computer) a few big meshes pushed out
/// everyone's placing every few minutes, and each command placed the scene
/// all over again (a night market's wires: 20 s each time).
fn to_remove(mut files: Vec<(std::time::SystemTime, u64, std::path::PathBuf)>, mut total: u64, most: u64, now: std::time::SystemTime) -> Vec<std::path::PathBuf> {
    let weight = |(at, len, _): &(std::time::SystemTime, u64, std::path::PathBuf)| {
        let age = now.duration_since(*at).map_or(0.0, |d| d.as_secs_f64());
        (age + 1.0) * *len as f64
    };
    files.sort_by(|a, b| weight(b).total_cmp(&weight(a)));
    let mut out = Vec::new();
    for f in files {
        if total <= most {
            break;
        }
        total -= f.1;
        out.push(f.2);
    }
    out
}

/// Said once per command: the disk is nearly full, so less is kept and
/// commands redo work (they get slower and slower as the disk fills).
fn low_disk_note(free: u64, most: u64) {
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        eprintln!(
            "note: only {} MB free on the disk: work kept between commands (placing, ropes, cloth, meshes) is cut down to {} MB, so commands redo work and take longer; free some disk space",
            free >> 20,
            most >> 20
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    #[test]
    fn big_old_files_go_before_small_ones() {
        let now = SystemTime::now();
        let f = |secs: u64, len: u64, name: &str| (now - Duration::from_secs(secs), len, std::path::PathBuf::from(name));
        // A small rope worked out an hour ago stays; a 10 MB mesh from a minute ago goes.
        let files = vec![f(3600, 4_000, "rope"), f(60, 10_000_000, "mesh"), f(10, 2_000_000, "new mesh"), f(5, 8_000, "step")];
        let total = files.iter().map(|f| f.1).sum();
        let gone = to_remove(files, total, 3_000_000, now);
        assert_eq!(gone, vec![std::path::PathBuf::from("mesh")]);
        // Nothing goes when it all fits.
        let files = vec![f(3600, 4_000, "rope")];
        assert!(to_remove(files, 4_000, 3_000_000, now).is_empty());
    }
}

fn u32s(w: &mut Vec<u8>, v: &[u32]) {
    w.extend_from_slice(&(v.len() as u32).to_le_bytes());
    for x in v {
        w.extend_from_slice(&x.to_le_bytes());
    }
}

fn v3s(w: &mut Vec<u8>, v: &[[f32; 3]]) {
    w.extend_from_slice(&(v.len() as u32).to_le_bytes());
    for p in v {
        for x in p {
            w.extend_from_slice(&x.to_le_bytes());
        }
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_bits(self.u32()?))
    }
    fn some(&mut self) -> Option<bool> {
        Some(self.u32()? != 0)
    }
    fn v3(&mut self) -> Option<[f32; 3]> {
        Some([self.f32()?, self.f32()?, self.f32()?])
    }
    fn u32s(&mut self) -> Option<Vec<u32>> {
        let n = self.u32()? as usize;
        let s = self.take(n.checked_mul(4)?)?;
        Some(s.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect())
    }
    fn v3s(&mut self) -> Option<Vec<[f32; 3]>> {
        let n = self.u32()? as usize;
        let s = self.take(n.checked_mul(12)?)?;
        Some(s.chunks_exact(12).map(|c| [0, 4, 8].map(|o| f32::from_le_bytes(c[o..o + 4].try_into().unwrap()))).collect())
    }
}
