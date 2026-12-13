//! `codeto3d view model.ts`: a small local web server that shows the model in the
//! browser (three.js, turn it with the mouse) and builds it again on every save.
//! After each build it also runs inspect and check, and the page shows those facts:
//! an object list, problems you can click to fly to, and what you clicked on.
//!
//! Every step runs this program again in a child process, so a newer save can
//! stop a build that is still running.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde_json::json;

use crate::js;

/// three.js and the add-ons the page uses, bundled into one file by
/// `scripts/vendor-three.mjs` and served by the viewer itself, so it works offline.
const THREE_JS: &[u8] = include_bytes!("../assets/three.min.js");

/// What the page imports; all of it is in the bundle.
const THREE_IMPORTS: &[&str] = &[
    "three",
    "three/addons/controls/OrbitControls.js",
    "three/addons/loaders/GLTFLoader.js",
    "three/addons/environments/RoomEnvironment.js",
];

/// File types whose change means the model may have changed.
const CODE: &[&str] = &["ts", "mts", "cts", "js", "mjs", "cjs"];

#[derive(Default)]
struct State {
    /// The last finished build.
    version: u64,
    /// Each save starts a new run; older runs stop and are ignored.
    run: u64,
    /// What the page shows in its bar, as the "build" event's data.
    state: String,
    glb: Option<Arc<Vec<u8>>>,
    /// inspect and check answers for the last build, as the facts.json body.
    facts: Option<(u64, String)>,
    /// The model frozen in a named pose, made when the page asks, per build.
    poses: HashMap<String, Option<Result<Arc<Vec<u8>>, String>>>,
    clients: Vec<TcpStream>,
}

struct Shared {
    file: PathBuf,
    exe: PathBuf,
    tmp: PathBuf,
    page: String,
    s: Mutex<State>,
    /// Woken when a pose build finishes.
    posed: Condvar,
    /// The child processes of the current run, stopped when a newer run starts.
    children: Mutex<Vec<(u64, Child)>>,
}

impl Shared {
    fn broadcast(&self, s: &mut State, event: &str, data: &str) {
        let msg = format!("event: {event}\ndata: {data}\n\n");
        s.clients.retain_mut(|c| c.write_all(msg.as_bytes()).and_then(|_| c.flush()).is_ok());
    }

    fn send_state(&self, state: serde_json::Value) {
        let mut s = self.s.lock().unwrap();
        s.state = state.to_string();
        let data = s.state.clone();
        self.broadcast(&mut s, "build", &data);
    }

    fn current(&self, id: u64) -> bool {
        self.s.lock().unwrap().run == id
    }

    /// Runs this program with `args`; None when a newer run stopped it.
    fn cli(&self, id: u64, args: &[&str]) -> Option<(bool, String, String)> {
        let mut child = match Command::new(&self.exe).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
            Ok(c) => c,
            Err(e) => return Some((false, String::new(), e.to_string())),
        };
        let read = |r: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut s = String::new();
                if let Some(mut r) = r {
                    let _ = r.read_to_string(&mut s);
                }
                s
            })
        };
        let out = read(child.stdout.take().map(|r| Box::new(r) as Box<dyn Read + Send>));
        let err = read(child.stderr.take().map(|r| Box::new(r) as Box<dyn Read + Send>));
        self.children.lock().unwrap().push((id, child));
        let ok = loop {
            std::thread::sleep(Duration::from_millis(20));
            let mut kids = self.children.lock().unwrap();
            let Some(i) = kids.iter().position(|(k, _)| *k == id) else { break None };
            match kids[i].1.try_wait() {
                Ok(Some(status)) => {
                    kids.remove(i);
                    break Some(status.success());
                }
                Ok(None) => {}
                Err(_) => {
                    kids.remove(i);
                    break Some(false);
                }
            }
        };
        let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
        ok.map(|ok| (ok, out, err))
    }

    fn stop_older(&self, id: u64) {
        let mut kids = self.children.lock().unwrap();
        for (_, c) in kids.iter_mut().filter(|(k, _)| *k < id) {
            let _ = c.kill();
            let _ = c.wait();
        }
        kids.retain(|(k, _)| *k >= id);
    }
}

/// Notes (not the "wrote ..." line) still go to the terminal.
fn notes(err: &str) {
    for l in err.lines().filter(|l| !l.trim().is_empty() && !l.starts_with("wrote ")) {
        eprintln!("{l}");
    }
}

fn pipeline(sh: &Shared) {
    let (id, version) = {
        let mut s = sh.s.lock().unwrap();
        s.run += 1;
        s.poses.clear();
        (s.run, s.version)
    };
    sh.stop_older(id);
    sh.send_state(json!({ "state": "building", "version": version }));

    let t0 = Instant::now();
    let glb_path = sh.tmp.join(format!("model-{id}.glb"));
    let file = sh.file.to_string_lossy().into_owned();
    let Some((ok, _, err)) = sh.cli(id, &["build", &file, "-o", &glb_path.to_string_lossy()]) else {
        let _ = std::fs::remove_file(&glb_path);
        return;
    };
    let glb = std::fs::read(&glb_path).ok();
    let _ = std::fs::remove_file(&glb_path);
    if !sh.current(id) {
        return;
    }
    let ms = t0.elapsed().as_millis() as u64;
    let Some(glb) = glb.filter(|_| ok) else {
        let message = if err.trim().is_empty() { "the build stopped".to_string() } else { err.trim().to_string() };
        eprintln!("build failed:\n{message}");
        sh.send_state(json!({ "state": "error", "version": version, "message": message }));
        return;
    };
    let kb = glb.len() / 1024;
    let version = {
        let mut s = sh.s.lock().unwrap();
        s.version += 1;
        s.glb = Some(Arc::new(glb));
        s.version
    };
    notes(&err);
    eprintln!("built in {:.1}s ({kb} KB)", ms as f64 / 1000.0);
    sh.send_state(json!({ "state": "ok", "version": version, "ms": ms, "kb": kb }));

    // The facts come after the picture: on a big model they take a while.
    let t1 = Instant::now();
    let mut errors: Vec<String> = Vec::new();
    let mut parse = |what: &str, r: (bool, String, String)| -> serde_json::Value {
        if r.0 {
            if let Ok(v) = serde_json::from_str(&r.1) {
                return v;
            }
        }
        errors.push(format!("{what} failed: {}", if r.2.trim().is_empty() { "it stopped" } else { r.2.trim() }));
        serde_json::Value::Null
    };
    let Some(i) = sh.cli(id, &["inspect", &file]) else { return };
    let inspect = parse("inspect", i);
    let Some(c) = sh.cli(id, &["check", &file, "--json"]) else { return };
    let check = parse("check", c);
    if !sh.current(id) {
        return;
    }
    for e in &errors {
        eprintln!("{e}");
    }
    let facts = json!({ "version": version, "inspect": inspect, "check": check, "errors": errors, "ms": t1.elapsed().as_millis() as u64 });
    let mut s = sh.s.lock().unwrap();
    s.facts = Some((version, facts.to_string()));
    sh.broadcast(&mut s, "facts", &json!({ "version": version }).to_string());
}

/// The model frozen in a pose (build --pose), made once per build and pose.
fn posed(sh: &Arc<Shared>, pose: &str) -> Result<Arc<Vec<u8>>, String> {
    let mut s = sh.s.lock().unwrap();
    let id = s.run;
    if !s.poses.contains_key(pose) {
        s.poses.insert(pose.to_string(), None);
        drop(s);
        let out = sh.tmp.join(format!("pose-{id}-{}.glb", pose.len()));
        let file = sh.file.to_string_lossy().into_owned();
        let r = match sh.cli(id, &["build", &file, "-o", &out.to_string_lossy(), "--pose", pose]) {
            Some((true, _, _)) => std::fs::read(&out).map(Arc::new).map_err(|e| e.to_string()),
            Some((false, _, err)) => Err(if err.trim().is_empty() { "the pose build stopped".into() } else { err.trim().to_string() }),
            None => Err("a newer build started".into()),
        };
        let _ = std::fs::remove_file(&out);
        s = sh.s.lock().unwrap();
        if s.run == id {
            s.poses.insert(pose.to_string(), Some(r.clone()));
        }
        sh.posed.notify_all();
        return r;
    }
    loop {
        match s.poses.get(pose) {
            Some(Some(r)) => return r.clone(),
            Some(None) => s = sh.posed.wait(s).unwrap(),
            None => return Err("a newer build started".into()),
        }
    }
}

fn respond(stream: &mut TcpStream, status: &str, kind: &str, body: &[u8]) {
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len());
    let _ = stream.write_all(head.as_bytes()).and_then(|_| stream.write_all(body));
}

fn not_found(stream: &mut TcpStream) {
    respond(stream, "404 Not Found", "text/plain", b"not found");
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 3;
                        continue;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn serve(sh: Arc<Shared>, mut stream: TcpStream) {
    let mut line = String::new();
    {
        let mut r = BufReader::new(&mut stream);
        if r.read_line(&mut line).is_err() {
            return;
        }
        // The rest of the request head: nothing in it is needed.
        let mut h = String::new();
        while r.read_line(&mut h).is_ok_and(|n| n > 2) {
            h.clear();
        }
    }
    let target = line.split_whitespace().nth(1).unwrap_or("/").to_string();
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let param = |k: &str| query.split('&').find_map(|kv| kv.split_once('=').filter(|(n, _)| *n == k).map(|(_, v)| decode(v)));
    match decode(path).as_str() {
        "/" => respond(&mut stream, "200 OK", "text/html; charset=utf-8", sh.page.as_bytes()),
        "/three.js" => respond(&mut stream, "200 OK", "text/javascript; charset=utf-8", THREE_JS),
        "/model.glb" => match sh.s.lock().unwrap().glb.clone() {
            Some(g) => respond(&mut stream, "200 OK", "model/gltf-binary", &g),
            None => not_found(&mut stream),
        },
        "/pose.glb" => {
            let pose = param("pose").unwrap_or_default();
            if pose.is_empty() || sh.s.lock().unwrap().glb.is_none() {
                return not_found(&mut stream);
            }
            match posed(&sh, &pose) {
                Ok(g) => respond(&mut stream, "200 OK", "model/gltf-binary", &g),
                Err(e) => respond(&mut stream, "500 Internal Server Error", "text/plain; charset=utf-8", e.as_bytes()),
            }
        }
        "/facts.json" => match sh.s.lock().unwrap().facts.clone() {
            Some((_, f)) => respond(&mut stream, "200 OK", "application/json", f.as_bytes()),
            None => not_found(&mut stream),
        },
        "/events" => {
            let mut s = sh.s.lock().unwrap();
            let mut first = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: keep-alive\r\n\r\nevent: build\ndata: {}\n\n",
                s.state
            );
            if let Some((v, _)) = &s.facts {
                first.push_str(&format!("event: facts\ndata: {}\n\n", json!({ "version": v })));
            }
            if stream.write_all(first.as_bytes()).is_ok() {
                s.clients.push(stream);
            }
        }
        _ => not_found(&mut stream),
    }
}

/// A fingerprint of the code files in the model's folder (and the model itself).
fn snapshot(dir: &Path, file: &Path) -> Vec<(PathBuf, SystemTime, u64)> {
    let mut out = Vec::new();
    let stamp = |p: &Path, out: &mut Vec<(PathBuf, SystemTime, u64)>| {
        if let Ok(m) = std::fs::metadata(p) {
            out.push((p.to_path_buf(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));
        }
    };
    stamp(file, &mut out);
    fn walk(d: &Path, depth: u32, out: &mut Vec<(PathBuf, SystemTime, u64)>, stamp: &dyn Fn(&Path, &mut Vec<(PathBuf, SystemTime, u64)>)) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name == "node_modules" || name == "target" {
                continue;
            }
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() && depth < 6 => walk(&p, depth + 1, out, stamp),
                Ok(t) if t.is_file() && p.extension().is_some_and(|x| CODE.iter().any(|c| x.eq_ignore_ascii_case(c))) => stamp(&p, out),
                _ => {}
            }
        }
    }
    walk(dir, 0, &mut out, &stamp);
    out.sort();
    out
}

fn open_browser(url: &str) {
    let r = if cfg!(windows) {
        Command::new("cmd").args(["/c", "start", "", url]).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg(url).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    } else {
        Command::new("xdg-open").arg(url).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    };
    // The address is printed anyway.
    drop(r);
}

pub fn view(input: &str, port: u16, open: bool) -> Result<(), String> {
    let file = Path::new(input).canonicalize().map_err(|e| format!("{input}: {e}"))?;
    let dir = file.parent().unwrap_or(Path::new(".")).to_path_buf();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let tmp = std::env::temp_dir().join(format!("codeto3d-view-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| format!("could not make {}: {e}", tmp.display()))?;
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // Every import the page makes resolves to the one bundled file.
    let imports: serde_json::Map<_, _> = THREE_IMPORTS.iter().map(|&i| (i.to_string(), json!("/three.js"))).collect();
    let import_map = json!({ "imports": imports });
    let page = js::view_page(&name, &import_map.to_string())?;

    // The first free port from `port` on.
    let listener = (port..port.saturating_add(50))
        .find_map(|p| TcpListener::bind(("127.0.0.1", p)).ok())
        .ok_or_else(|| format!("no free port from {port} to {}", port.saturating_add(49)))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let address = format!("http://localhost:{port}/");
    let shown = std::env::current_dir().ok().and_then(|d| file.strip_prefix(d).ok().map(|p| p.display().to_string())).unwrap_or_else(|| file.display().to_string());
    eprintln!("viewing {shown} at {address}");
    eprintln!("saving the file (or a file next to it) builds it again; press Ctrl+C to stop");

    let sh = Arc::new(Shared {
        file: file.clone(),
        exe,
        tmp,
        page,
        s: Mutex::new(State { state: json!({ "state": "building", "version": 0 }).to_string(), ..State::default() }),
        posed: Condvar::new(),
        children: Mutex::new(Vec::new()),
    });

    // Builds: one at a time, the newest save first; a save during a build stops it.
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    {
        let sh = sh.clone();
        std::thread::spawn(move || {
            while rx.recv().is_ok() {
                // Editors often write a file in several steps: wait until they are done.
                std::thread::sleep(Duration::from_millis(150));
                while rx.try_recv().is_ok() {}
                pipeline(&sh);
            }
        });
    }
    // A save while a build runs: stop it now, rather than when its step ends.
    {
        let sh = sh.clone();
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut last = snapshot(&dir, &file);
            loop {
                std::thread::sleep(Duration::from_millis(250));
                let now = snapshot(&dir, &file);
                if now != last {
                    last = now;
                    let next = sh.s.lock().unwrap().run + 1;
                    sh.stop_older(next);
                    let _ = tx.send(());
                }
            }
        });
    }
    let _ = tx.send(());
    if open {
        open_browser(&address);
    }
    for stream in listener.incoming().flatten() {
        let sh = sh.clone();
        std::thread::spawn(move || serve(sh, stream));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new three.js import in the page must also be added to the bundle
    /// (scripts/vendor-three.mjs) and to THREE_IMPORTS, or the viewer breaks.
    #[test]
    fn the_page_imports_only_what_is_bundled() {
        let page = include_str!("../../../packages/codeto3d/src/view-page.ts");
        for line in page.lines().filter(|l| l.starts_with("import ")) {
            let from = line.split('"').nth(1).unwrap();
            assert!(THREE_IMPORTS.contains(&from), "view-page.ts imports {from}, which is not bundled");
        }
        let bundle = std::str::from_utf8(THREE_JS).unwrap();
        for name in ["OrbitControls", "GLTFLoader", "RoomEnvironment", "WebGLRenderer"] {
            assert!(bundle.contains(&format!(" as {name}")), "the bundle does not export {name}");
        }
    }
}
