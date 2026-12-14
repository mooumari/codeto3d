//! Parallel map when the `parallel` feature is on (native), sequential otherwise (WASM).

#[cfg(feature = "parallel")]
pub fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    use rayon::prelude::*;
    if inline() {
        return items.iter().map(f).collect();
    }
    match current() {
        Some(w) => items.par_iter().map(|x| w.charge(|| f(x))).collect(),
        None => items.par_iter().map(f).collect(),
    }
}

#[cfg(not(feature = "parallel"))]
pub fn par_map<T, R>(items: &[T], f: impl Fn(&T) -> R) -> Vec<R> {
    items.iter().map(f).collect()
}

/// Like `par_map`, but the items are started in their order (each thread
/// takes the next one not yet started): put the slowest first and none is
/// left to run alone at the end. (`par_map` splits the list in halves, and
/// a thread with nothing to do takes the back half of another's.)
///
/// The threads taking items are threads of their own, not jobs in the
/// shared pool: an item that runs `par_map` inside waits for its helpers
/// there, and a pool thread waiting takes up any job waiting, a whole
/// taker of items among them, and cannot go back until it has run out of
/// items. In `check` of 972 objects, three pairs each "took" 54 s, the
/// whole run, that way: their threads had taken up the rest of the list.
#[cfg(feature = "parallel")]
pub fn par_map_in_order<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let threads = rayon::current_num_threads().min(items.len()).max(1);
    let work = current();
    let take = || {
        TAKER.set(true);
        let mut mine = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= items.len() {
                break;
            }
            let r = match &work {
                Some(w) => w.charge(|| f(&items[i])),
                None => f(&items[i]),
            };
            mine.push((i, r));
        }
        mine
    };
    if threads <= 1 {
        let was = TAKER.get();
        let mine = take();
        TAKER.set(was);
        return mine.into_iter().map(|x| x.1).collect();
    }
    let mut out: Vec<(usize, R)> = Vec::with_capacity(items.len());
    std::thread::scope(|sc| {
        let handles: Vec<_> = (0..threads).map(|_| std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(sc, &take)).collect();
        // (A thread that could not be made: its share is done by the others,
        // or here.)
        if handles.iter().all(|h| h.is_err()) {
            let was = TAKER.get();
            out.extend(take());
            TAKER.set(was);
        }
        for h in handles.into_iter().flatten() {
            match h.join() {
                Ok(mine) => out.extend(mine),
                Err(e) => std::panic::resume_unwind(e),
            }
        }
    });
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}

#[cfg(feature = "parallel")]
thread_local! {
    /// A thread of `par_map_in_order`'s, taking items.
    static TAKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether `par_map` and the like run here, one item after the other: on a
/// thread taking items of `par_map_in_order` while every core has an item
/// of its own. Handed to the pool then, each little list only wakes its
/// idle threads to wait for them (`check` of 972 objects: 54 s, 650 s of
/// processor time; run here, 46 s and 550 s).
#[cfg(feature = "parallel")]
fn inline() -> bool {
    TAKER.get() && !spare_cores()
}

#[cfg(not(feature = "parallel"))]
pub fn par_map_in_order<T, R>(items: &[T], f: impl Fn(&T) -> R) -> Vec<R> {
    items.iter().map(f).collect()
}

/// Like `par_map`, with a scratch value made by `init` and reused for many items
/// (one per worker, not one per item).
#[cfg(feature = "parallel")]
pub fn par_map_init<T: Sync, S, R: Send>(items: &[T], init: impl Fn() -> S + Sync + Send, f: impl Fn(&mut S, &T) -> R + Sync + Send) -> Vec<R> {
    use rayon::prelude::*;
    if inline() {
        let mut s = init();
        return items.iter().map(|t| f(&mut s, t)).collect();
    }
    match current() {
        Some(w) => items.par_iter().map_init(|| w.charge(&init), |s, x| w.charge(|| f(s, x))).collect(),
        None => items.par_iter().map_init(init, f).collect(),
    }
}

#[cfg(not(feature = "parallel"))]
pub fn par_map_init<T, S, R>(items: &[T], init: impl Fn() -> S, f: impl Fn(&mut S, &T) -> R) -> Vec<R> {
    let mut s = init();
    items.iter().map(|t| f(&mut s, t)).collect()
}

/// Runs both at once when the `parallel` feature is on (native), one after the other otherwise.
#[cfg(feature = "parallel")]
pub fn join<A: Send, B: Send>(a: impl FnOnce() -> A + Send, b: impl FnOnce() -> B + Send) -> (A, B) {
    if inline() {
        return (a(), b());
    }
    match current() {
        Some(w) => rayon::join(|| w.charge(a), || w.charge(b)),
        None => rayon::join(a, b),
    }
}

#[cfg(not(feature = "parallel"))]
pub fn join<A, B>(a: impl FnOnce() -> A, b: impl FnOnce() -> B) -> (A, B) {
    (a(), b())
}

/// How many threads work at once (1 without the `parallel` feature).
pub fn threads() -> usize {
    #[cfg(feature = "parallel")]
    return rayon::current_num_threads().max(1);
    #[cfg(not(feature = "parallel"))]
    1
}

/// How many big jobs (see [`Busy`]) are running now.
static BUSY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Marks one big job (a pair of shapes being measured) as running while it lives.
pub struct Busy;

impl Busy {
    pub fn start() -> Busy {
        BUSY.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Busy
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Whether some cores are idle, so work done ahead (in case it is needed) is
/// free. Never on one core (WebAssembly): there it only costs time.
pub fn spare_cores() -> bool {
    #[cfg(feature = "parallel")]
    return BUSY.load(std::sync::atomic::Ordering::Relaxed) < rayon::current_num_threads();
    #[cfg(not(feature = "parallel"))]
    false
}

/// Like `par_map`, for big independent jobs (whole objects): each runs in a
/// pool of threads of its own (see `Pool`), so jobs neither wait for nor
/// take up each other's work. In one shared pool, a thread waiting for its
/// helpers takes up any job waiting, and cannot go back until that job is
/// done: with whole objects as jobs, a rope's 0.3 s step waited 22 s for a
/// wall it had taken up, and steps of unrelated objects all ended at the
/// same moment. With whole objects on threads of their own but helpers in
/// the shared pool, a small object's helpers waited behind a big one's (a
/// ledge with 0.3 s of work took 16 s).
#[cfg(feature = "parallel")]
pub fn par_map_apart<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    /// Pools taken now (groups in groups take more).
    static TAKEN: AtomicUsize = AtomicUsize::new(0);
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let most = (cores / 2).max(4);
    let work = current();
    let run = |x: &T| match &work {
        Some(w) => w.charge(|| f(x)),
        None => f(x),
    };
    // Room for this many more pools (at most `most` in all).
    let threads = {
        let want = items.len().min(most);
        let mut got = 0;
        let _ = TAKEN.try_update(Ordering::Relaxed, Ordering::Relaxed, |t| {
            got = want.min(most.saturating_sub(t));
            Some(t + got)
        });
        got
    };
    struct Give(&'static AtomicUsize, usize);
    impl Drop for Give {
        fn drop(&mut self) {
            self.0.fetch_sub(self.1, Ordering::Relaxed);
        }
    }
    let _give = Give(&TAKEN, threads);
    // One item, or pools enough already: here, one after the other (in the
    // pool this runs in).
    if threads <= 1 || items.len() <= 1 {
        return items.iter().map(run).collect();
    }
    let next = AtomicUsize::new(0);
    let out: Vec<std::sync::Mutex<Option<R>>> = items.iter().map(|_| std::sync::Mutex::new(None)).collect();
    let worker = || {
        let pool = Pool::take(cores);
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= items.len() {
                break;
            }
            let r = match &pool.0 {
                Some(p) => p.install(|| run(&items[i])),
                None => run(&items[i]),
            };
            *out[i].lock().unwrap() = Some(r);
        }
    };
    std::thread::scope(|sc| {
        let handles: Vec<_> = (0..threads).map(|_| std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(sc, &worker)).collect();
        // (A thread that could not be made: its share is done by the others,
        // or here.)
        if handles.iter().all(|h| h.is_err()) {
            worker();
        }
        for h in handles.into_iter().flatten() {
            if let Err(e) = h.join() {
                std::panic::resume_unwind(e);
            }
        }
    });
    out.into_iter().map(|m| m.into_inner().unwrap().expect("every item is done")).collect()
}

/// A pool of threads for one big job at a time, taken from those made
/// before (made once, kept for the next job) and given back when done.
#[cfg(feature = "parallel")]
struct Pool(Option<rayon::ThreadPool>);

#[cfg(feature = "parallel")]
static POOLS: std::sync::Mutex<Vec<rayon::ThreadPool>> = std::sync::Mutex::new(Vec::new());

#[cfg(feature = "parallel")]
impl Pool {
    fn take(threads: usize) -> Pool {
        if let Some(p) = POOLS.lock().unwrap().pop() {
            return Pool(Some(p));
        }
        Pool(rayon::ThreadPoolBuilder::new().num_threads(threads).stack_size(16 << 20).build().ok())
    }
}

#[cfg(feature = "parallel")]
impl Drop for Pool {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            POOLS.lock().unwrap().push(p);
        }
    }
}

#[cfg(not(feature = "parallel"))]
pub fn par_map_apart<T, R>(items: &[T], f: impl Fn(&T) -> R) -> Vec<R> {
    items.iter().map(f).collect()
}

/// Processor time this thread has used, in nanoseconds (None where it
/// cannot be read: then wall time stands in).
#[cfg(all(windows, target_arch = "x86_64"))]
fn thread_cpu_ns() -> Option<u64> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> isize;
        fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
    }
    // Cycles count at the time-stamp counter's rate: measured once.
    static PER_NS: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    let per_ns = *PER_NS.get_or_init(|| {
        // SAFETY: reading the time-stamp counter has no side effects.
        let (t, c) = (std::time::Instant::now(), unsafe { core::arch::x86_64::_rdtsc() });
        std::thread::sleep(std::time::Duration::from_millis(20));
        let c1 = unsafe { core::arch::x86_64::_rdtsc() };
        (c1.wrapping_sub(c) as f64 / t.elapsed().as_nanos().max(1) as f64).max(1e-3)
    });
    let mut cycles = 0u64;
    // SAFETY: the pseudo handle of this thread, and a valid place to write.
    let ok = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
    (ok != 0).then(|| (cycles as f64 / per_ns) as u64)
}

#[cfg(all(unix, target_pointer_width = "64"))]
fn thread_cpu_ns() -> Option<u64> {
    #[repr(C)]
    struct Timespec {
        sec: i64,
        nsec: i64,
    }
    extern "C" {
        fn clock_gettime(clock: i32, t: *mut Timespec) -> i32;
    }
    #[cfg(target_os = "macos")]
    const THREAD_CPU: i32 = 16;
    #[cfg(not(target_os = "macos"))]
    const THREAD_CPU: i32 = 3;
    let mut t = Timespec { sec: 0, nsec: 0 };
    // SAFETY: a valid place to write.
    let ok = unsafe { clock_gettime(THREAD_CPU, &mut t) } == 0;
    ok.then(|| t.sec as u64 * 1_000_000_000 + t.nsec as u64)
}

#[cfg(not(any(all(windows, target_arch = "x86_64"), all(unix, target_pointer_width = "64"))))]
fn thread_cpu_ns() -> Option<u64> {
    None
}

/// Now, for a frame: wall nanoseconds since the first call, and processor
/// time (or wall time where that cannot be read).
#[cfg(not(target_arch = "wasm32"))]
fn stamp() -> (u64, u64) {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let wall = START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64;
    (wall, thread_cpu_ns().unwrap_or(wall))
}

/// Time worked for one thing (an object being made), summed over the threads
/// that did it: the processor time each of its jobs used, less the time a
/// thread spent on another thing's jobs inside it (waiting for its helpers,
/// a thread takes up other jobs). Waiting is not work: with wall time, a
/// thread waiting for a helper counted the wait, and the helper its work
/// too (reeds showed 80 s of work in 29 s, all of it waiting). Counted
/// only with CODETO3D_TIMES.
#[derive(Clone, Default)]
pub struct Work(std::sync::Arc<Counts>);

#[derive(Default)]
struct Counts {
    /// Processor nanoseconds of its own.
    cpu: std::sync::atomic::AtomicU64,
    /// Wall nanoseconds its threads spent on other things' jobs, taken up
    /// while waiting for its helpers.
    others: std::sync::atomic::AtomicU64,
}

#[cfg(not(target_arch = "wasm32"))]
struct Frame {
    work: Work,
    /// Wall and processor time when it started.
    start: (u64, u64),
    /// Wall and processor time spent in jobs run inside this one.
    inner: (u64, u64),
}
#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static FRAMES: std::cell::RefCell<Vec<Frame>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether work is counted (CODETO3D_TIMES).
pub fn counting() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CODETO3D_TIMES").is_some())
}

/// The work the running job counts for, when counting.
#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
fn current() -> Option<Work> {
    if !counting() {
        return None;
    }
    FRAMES.with(|f| f.borrow().last().map(|f| f.work.clone()))
}

#[cfg(target_arch = "wasm32")]
#[allow(dead_code)]
fn current() -> Option<Work> {
    None
}

impl Work {
    pub fn new() -> Work {
        Work::default()
    }

    /// Runs `f`, counting its time (less the jobs of other work inside it) here.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn charge<R>(&self, f: impl FnOnce() -> R) -> R {
        if !counting() {
            return f();
        }
        /// Takes the frame off when `f` ends, even by a panic.
        struct Pop;
        impl Drop for Pop {
            fn drop(&mut self) {
                FRAMES.with(|f| {
                    let mut f = f.borrow_mut();
                    if let Some(done) = f.pop() {
                        let now = stamp();
                        let all = (now.0.saturating_sub(done.start.0), now.1.saturating_sub(done.start.1));
                        done.work.0.cpu.fetch_add(all.1.saturating_sub(done.inner.1), std::sync::atomic::Ordering::Relaxed);
                        if let Some(outer) = f.last_mut() {
                            outer.inner.0 += all.0;
                            outer.inner.1 += all.1;
                            if !std::sync::Arc::ptr_eq(&outer.work.0, &done.work.0) {
                                outer.work.0.others.fetch_add(all.0, std::sync::atomic::Ordering::Relaxed);
                            }
                        }
                    }
                });
            }
        }
        FRAMES.with(|f| f.borrow_mut().push(Frame { work: self.clone(), start: stamp(), inner: (0, 0) }));
        let _pop = Pop;
        f()
    }

    #[cfg(target_arch = "wasm32")]
    pub fn charge<R>(&self, f: impl FnOnce() -> R) -> R {
        f()
    }

    /// Seconds worked so far (processor time), the job running on this
    /// thread included.
    pub fn secs(&self) -> f64 {
        let done = self.0.cpu.load(std::sync::atomic::Ordering::Relaxed);
        // Frames of this work still running on this thread: each one's own
        // time so far (less the frames inside it).
        #[cfg(not(target_arch = "wasm32"))]
        let running: u64 = FRAMES.with(|f| {
            let f = f.borrow();
            if f.is_empty() {
                return 0;
            }
            let now = stamp().1;
            let all: Vec<u64> = f.iter().map(|fr| now.saturating_sub(fr.start.1)).collect();
            (0..f.len())
                .filter(|&i| std::sync::Arc::ptr_eq(&f[i].work.0, &self.0))
                .map(|i| all[i].saturating_sub(f[i].inner.1 + all.get(i + 1).copied().unwrap_or(0)))
                .sum()
        });
        #[cfg(target_arch = "wasm32")]
        let running = 0u64;
        (done + running) as f64 * 1e-9
    }

    /// Seconds its threads spent on other things' jobs, taken up while
    /// waiting for its own helpers (not counted in `secs`).
    pub fn others_secs(&self) -> f64 {
        self.0.others.load(std::sync::atomic::Ordering::Relaxed) as f64 * 1e-9
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    /// Processor time grows while a thread works, not while it waits (a
    /// thread waiting for helpers counted its wait as work).
    #[test]
    fn waiting_is_not_work() {
        let Some(a) = super::thread_cpu_ns() else { return };
        std::thread::sleep(std::time::Duration::from_millis(300));
        let b = super::thread_cpu_ns().unwrap();
        assert!(b - a < 100_000_000, "slept 0.3 s, counted {} ms", (b - a) / 1_000_000);
        let t = std::time::Instant::now();
        let mut x = 0u64;
        while t.elapsed().as_millis() < 300 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        }
        std::hint::black_box(x);
        let c = super::thread_cpu_ns().unwrap();
        assert!(c - b > 20_000_000 && c - b < 400_000_000, "worked 0.3 s (on a busy machine maybe less), counted {} ms", (c - b) / 1_000_000);
    }

    /// Big jobs each in a pool of their own, in groups in groups: every
    /// result in its place.
    #[test]
    fn apart_keeps_the_order() {
        let items: Vec<u32> = (0..40).collect();
        let out = super::par_map_apart(&items, |&i| {
            let inner: Vec<u32> = (0..5).collect();
            super::par_map_apart(&inner, |&k| super::par_map(&[i * 10 + k], |&v| v)[0]).into_iter().sum::<u32>()
        });
        assert_eq!(out, items.iter().map(|&i| (0..5).map(|k| i * 10 + k).sum::<u32>()).collect::<Vec<_>>());
    }
}
