//! Runs model files (.ts and .js) in an embedded JavaScript engine (QuickJS), so
//! the command needs nothing else installed: no Node, no npm.
//!
//! - TypeScript is turned into JavaScript with oxc (types dropped, nothing else
//!   changed but `a ** b`, see `to_js`). A source map per file turns the lines in
//!   error messages back into the lines of the user's own file.
//! - `import ... from "codeto3d"` gets the library compiled into this binary
//!   (packages/codeto3d/src), along with the docs that `codeto3d docs` prints.
//! - The few Node APIs the library uses (reading files, paths) come from shim.js,
//!   over the host functions below.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::{CatchResultExt, CaughtError, Context, Ctx, Function, Module, Object, Runtime, TypedArray};

/// Where the library's own files live, as the engine sees them.
const LIB: &str = "/__codeto3d__/";

/// The library and its docs, compiled in.
const FILES: &[(&str, &str)] = &[
    ("/__codeto3d__/src/index.ts", include_str!("../../../../packages/codeto3d/src/index.ts")),
    ("/__codeto3d__/src/font.ts", include_str!("../../../../packages/codeto3d/src/font.ts")),
    ("/__codeto3d__/src/guide.ts", include_str!("../../../../packages/codeto3d/src/guide.ts")),
    ("/__codeto3d__/src/view-page.ts", include_str!("../../../../packages/codeto3d/src/view-page.ts")),
    ("/__codeto3d__/guide/cheatsheet.md", include_str!("../../../../packages/codeto3d/guide/cheatsheet.md")),
    ("/__codeto3d__/guide/quickstart.md", include_str!("../../../../packages/codeto3d/guide/quickstart.md")),
    ("/__codeto3d__/guide/reference.md", include_str!("../../../../packages/codeto3d/guide/reference.md")),
];

const SHIM: &str = include_str!("shim.js");

/// The Node modules there are (the parts the shim has), as modules to import.
const NODE: &[(&str, &[&str])] = &[
    ("fs", &["existsSync", "statSync", "readFileSync", "readdirSync"]),
    ("path", &["sep", "isAbsolute", "resolve", "dirname", "basename", "join", "extname", "relative"]),
    ("url", &["fileURLToPath", "pathToFileURL"]),
];

/// The source of "/__node__/fs.js" and the like.
fn node_module(name: &str) -> Option<String> {
    let base = name.strip_prefix("/__node__/")?.strip_suffix(".js")?;
    let (m, keys) = NODE.iter().find(|(m, _)| *m == base)?;
    let mut s = format!("const m = process.getBuiltinModule(\"node:{m}\");\nexport default m;\n");
    for k in keys.iter() {
        s.push_str(&format!("export const {k} = m.{k};\n"));
    }
    Some(s)
}

fn embedded(path: &str) -> Option<&'static str> {
    FILES.iter().find(|(p, _)| *p == path).map(|(_, s)| *s)
}

/// Whether this file is a model the engine runs (rather than scene JSON or a .glb).
pub fn is_code(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    [".ts", ".mts", ".js", ".mjs"].iter().any(|e| p.ends_with(e))
}

/// The scene IR of a model file, as JSON (`indent` spaces, 0 for one line).
pub fn scene_ir(model: &str, indent: usize) -> Result<String, String> {
    let abs = canonical(Path::new(model)).map_err(|e| format!("{model}: {e}"))?;
    let boot = format!(
        "import * as m from {abs};\n\
         import {{ toIR }} from \"codeto3d\";\n\
         const e = m.default ?? m.scene;\n\
         if (e === undefined) throw new Error({none});\n\
         globalThis.__out = JSON.stringify(toIR(e), null, {indent});\n",
        abs = js_str(&abs),
        none = js_str(&format!("{model}: no default export (export default scene(...))")),
    );
    run(boot)
}

/// `codeto3d docs [topic]`: the text, or (Err inside) what was wrong with the topic.
pub fn docs(topic: Option<&str>) -> Result<Result<String, String>, String> {
    let boot = format!(
        "import {{ guide }} from \"/__codeto3d__/src/guide.ts\";\n\
         globalThis.__out = JSON.stringify(guide({}));\n",
        topic.map(js_str).unwrap_or_else(|| "undefined".into())
    );
    let v: serde_json::Value = serde_json::from_str(&run(boot)?).map_err(|e| e.to_string())?;
    Ok(match (v["text"].as_str(), v["error"].as_str()) {
        (Some(t), _) => Ok(t.to_string()),
        (_, Some(e)) => Err(e.to_string()),
        _ => Err("no such topic".into()),
    })
}

/// The page `codeto3d view` serves.
pub fn view_page(name: &str, import_map: &str) -> Result<String, String> {
    let boot = format!(
        "import {{ page }} from \"/__codeto3d__/src/view-page.ts\";\n\
         globalThis.__out = page({}, {});\n",
        js_str(name),
        js_str(import_map)
    );
    run(boot)
}

/// The library's type declarations source (index.ts), for editors: see `init`.
pub fn library_source(name: &str) -> Option<&'static str> {
    embedded(&format!("{LIB}src/{name}"))
}

fn js_str(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}

/// An absolute path as a plain string ("/a/b.ts", or "C:\a\b.ts" without the
/// "\\?\" that Windows adds to canonical paths).
fn canonical(p: &Path) -> std::io::Result<String> {
    let c = p.canonicalize()?.to_string_lossy().into_owned();
    Ok(c.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(c))
}

/// Runs a boot module (which sets globalThis.__out to a string) on a thread with
/// a big stack: QuickJS recurses on the native stack, and models can nest deeply.
fn run(boot: String) -> Result<String, String> {
    std::thread::Builder::new()
        .name("js".into())
        .stack_size(256 << 20)
        .spawn(move || run_here(boot))
        .map_err(|e| e.to_string())?
        .join()
        .unwrap_or_else(|_| Err("the JavaScript engine crashed".into()))
}

thread_local! {
    /// Per loaded user file: (generated line, column) -> (source line, column), sorted.
    static MAPS: RefCell<HashMap<String, Vec<[u32; 4]>>> = RefCell::new(HashMap::new());
}

fn run_here(boot: String) -> Result<String, String> {
    MAPS.with(|m| m.borrow_mut().clear());
    let rt = Runtime::new().map_err(|e| e.to_string())?;
    rt.set_max_stack_size(200 << 20);
    rt.set_loader(Res, Load);
    let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
    ctx.with(|ctx| -> Result<String, String> {
        install(&ctx).catch(&ctx).map_err(|e| format!("the JavaScript engine did not start: {e}"))?;
        let done = Module::evaluate(ctx.clone(), "/__boot__.js", boot).and_then(|p| p.finish::<()>());
        if let Err(e) = done.catch(&ctx) {
            return Err(describe(e));
        }
        ctx.globals().get::<_, String>("__out").map_err(|e| e.to_string())
    })
}

/// An error thrown in the model (or the library) as "message" plus, from its
/// stack, where in the user's own files it happened: "  at model.ts:12:5".
fn describe(e: CaughtError<'_>) -> String {
    let (message, stack) = match &e {
        CaughtError::Exception(x) => (x.message().unwrap_or_default(), x.stack().unwrap_or_default()),
        CaughtError::Value(v) => {
            let s = v.as_string().and_then(|s| s.to_string().ok());
            (s.unwrap_or_else(|| format!("{v:?}")), String::new())
        }
        CaughtError::Error(e) => (e.to_string(), String::new()),
    };
    let cwd = std::env::current_dir().ok();
    let rel = |f: &str| {
        cwd.as_deref()
            .and_then(|d| Path::new(f).strip_prefix(d).ok())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| f.to_string())
    };
    let message = message.strip_prefix("Error: ").unwrap_or(&message).to_string();
    // Errors the loader makes say it all, once said plainly: a syntax error
    // ("model.ts:2:11: Unexpected token"), an import that is not there.
    if let Some(rest) = message.strip_prefix("Error loading module '") {
        if let Some((_, why)) = rest.split_once("': ") {
            return why.to_string();
        }
    }
    if let Some(rest) = message.strip_prefix("Error resolving module '") {
        if let Some((name, rest)) = rest.split_once("' from '") {
            if let Some((base, why)) = rest.split_once("': ") {
                return format!("{}: cannot import \"{name}\": {why}", rel(base));
            }
        }
    }
    let mut at: Vec<String> = Vec::new();
    for line in stack.lines() {
        let Some(loc) = frame(line) else { continue };
        let Some((file, l, c)) = split_loc(loc) else { continue };
        if file.starts_with(LIB) || file.starts_with("/__boot__") || file.starts_with("/__node__/") {
            continue;
        }
        let (l, c) = MAPS.with(|m| m.borrow().get(file).and_then(|t| original(t, l, c))).unwrap_or((l, c));
        let s = format!("{}:{l}:{c}", rel(file));
        if !at.contains(&s) {
            at.push(s);
        }
    }
    let mut out = message;
    for a in at.iter().take(3) {
        out.push_str(&format!("\n  at {a}"));
    }
    out
}

/// "file:line:col" from a stack line: "    at name (file:1:2)" or "    at file:1:2".
fn frame(line: &str) -> Option<&str> {
    let t = line.trim().strip_prefix("at ")?;
    Some(match (t.rfind('('), t.ends_with(')')) {
        (Some(i), true) => &t[i + 1..t.len() - 1],
        _ => t,
    })
}

fn split_loc(loc: &str) -> Option<(&str, u32, u32)> {
    let mut it = loc.rsplitn(3, ':');
    let c = it.next()?.parse().ok()?;
    let l = it.next()?.parse().ok()?;
    Some((it.next()?, l, c))
}

/// The user's line and column (1-based) for a line and column of the generated code.
fn original(map: &[[u32; 4]], line: u32, col: u32) -> Option<(u32, u32)> {
    let (l, c) = (line.checked_sub(1)?, col.saturating_sub(1));
    let i = map.partition_point(|t| (t[0], t[1]) <= (l, c));
    let t = if i > 0 && map[i - 1][0] == l {
        map[i - 1]
    } else {
        // Nothing before it on that line: its first mapping.
        *map.get(i).filter(|t| t[0] == l)?
    };
    Some((t[2] + 1, t[3] + 1))
}

/// TypeScript (or JavaScript) to the JavaScript QuickJS runs, and its source map.
fn to_js(name: &str, src: &str) -> Result<(String, Vec<[u32; 4]>), String> {
    use oxc::allocator::Allocator;
    use oxc::codegen::{Codegen, CodegenOptions};
    use oxc::parser::Parser;
    use oxc::semantic::SemanticBuilder;
    use oxc::span::SourceType;
    use oxc::transformer::{TransformOptions, Transformer};

    let path = Path::new(name);
    let lower = name.to_ascii_lowercase();
    let st = if lower.ends_with(".ts") || lower.ends_with(".mts") { SourceType::ts() } else { SourceType::mjs() };
    let alloc = Allocator::default();
    let parsed = Parser::new(&alloc, src, st).parse();
    if let Some(d) = parsed.diagnostics.iter().next() {
        return Err(at_offset(name, src, d.labels.first().map(|l| l.offset()), &d.message));
    }
    let mut program = parsed.program;
    let scoping = SemanticBuilder::new().build(&program).semantic.into_scoping();
    // `a ** b` becomes Math.pow(a, b): QuickJS computes `**` with the system's
    // pow, which differs in the last bit between operating systems (see shim.js).
    let mut opts = TransformOptions::default();
    opts.env.es2016.exponentiation_operator = true;
    let ret = Transformer::new(&alloc, path, &opts).build_with_scoping(scoping, &mut program);
    if let Some(d) = ret.diagnostics.iter().next() {
        return Err(at_offset(name, src, d.labels.first().map(|l| l.offset()), &d.message));
    }
    let out = Codegen::new()
        .with_options(CodegenOptions { source_map_path: Some(PathBuf::from(name)), ..CodegenOptions::default() })
        .build(&program);
    let mut map: Vec<[u32; 4]> = out
        .map
        .map(|m| m.get_tokens().map(|t| [t.get_dst_line(), t.get_dst_col(), t.get_src_line(), t.get_src_col()]).collect())
        .unwrap_or_default();
    map.sort_unstable();
    Ok((out.code, map))
}

/// "file:line:col: message" for an offset into the source.
fn at_offset(name: &str, src: &str, offset: Option<u32>, message: &str) -> String {
    let shown = std::env::current_dir()
        .ok()
        .and_then(|d| Path::new(name).strip_prefix(d).ok().map(|p| p.to_string_lossy().into_owned()))
        .unwrap_or_else(|| name.to_string());
    match offset {
        Some(o) => {
            let before = &src[..(o as usize).min(src.len())];
            let line = before.matches('\n').count() + 1;
            let col = before.len() - before.rfind('\n').map_or(0, |i| i + 1) + 1;
            format!("{shown}:{line}:{col}: {message}")
        }
        None => format!("{shown}: {message}"),
    }
}

struct Res;
impl Resolver for Res {
    fn resolve<'js>(&mut self, _: &Ctx<'js>, base: &str, name: &str, _: Option<ImportAttributes<'js>>) -> rquickjs::Result<String> {
        let fail = |why: &str| rquickjs::Error::new_resolving_message(base, name, why);
        if name == "codeto3d" {
            return Ok(format!("{LIB}src/index.ts"));
        }
        let node = name.strip_prefix("node:").unwrap_or(name);
        if NODE.iter().any(|(m, _)| *m == node) {
            return Ok(format!("/__node__/{node}.js"));
        }
        if name.starts_with(LIB) {
            return Ok(name.to_string());
        }
        let relative = name.starts_with("./") || name.starts_with("../");
        if base.starts_with(LIB) {
            // The library's own imports: "./font.js" is font.ts.
            let dir = &base[..base.rfind('/').unwrap_or(0) + 1];
            let p = format!("{dir}{}", name.trim_start_matches("./"));
            let ts = p.strip_suffix(".js").map(|s| format!("{s}.ts")).unwrap_or(p.clone());
            return [ts, p].into_iter().find(|p| embedded(p).is_some()).ok_or_else(|| fail("not part of codeto3d"));
        }
        let p = if relative {
            Path::new(base).parent().unwrap_or(Path::new("/")).join(name)
        } else if Path::new(name).is_absolute() {
            PathBuf::from(name)
        } else {
            return Err(fail("only \"codeto3d\" and your own files (\"./parts.ts\") can be imported, not packages from npm"));
        };
        // "./parts.js" written for a parts.ts file (the TypeScript habit) works too.
        let alt = p.extension().is_some_and(|e| e == "js").then(|| p.with_extension("ts"));
        let found = if p.is_file() { p } else { alt.filter(|a| a.is_file()).unwrap_or(p) };
        canonical(&found).map_err(|_| fail("there is no such file"))
    }
}

struct Load;
impl Loader for Load {
    fn load<'js>(&mut self, ctx: &Ctx<'js>, name: &str, _: Option<ImportAttributes<'js>>) -> rquickjs::Result<Module<'js, rquickjs::module::Declared>> {
        let fail = |why: String| rquickjs::Error::new_loading_message(name, why);
        let (src, own) = match embedded(name) {
            Some(s) => (s.to_string(), false),
            None if name.starts_with("/__node__/") => (node_module(name).ok_or_else(|| fail("no such module".into()))?, false),
            None => (std::fs::read_to_string(name).map_err(|e| fail(e.to_string()))?, true),
        };
        let (js, map) = if is_code(name) { to_js(name, &src).map_err(fail)? } else { (src, Vec::new()) };
        if own {
            MAPS.with(|m| m.borrow_mut().insert(name.to_string(), map));
        }
        let m = Module::declare(ctx.clone(), name, js)?;
        let url = if name.starts_with('/') { format!("file://{name}") } else { format!("file:///{}", name.replace('\\', "/")) };
        m.meta()?.set("url", url)?;
        Ok(m)
    }
}

fn read_bytes<'js>(ctx: Ctx<'js>, p: String) -> rquickjs::Result<TypedArray<'js, u8>> {
    let b = match embedded(&p) {
        Some(s) => s.as_bytes().to_vec(),
        None => std::fs::read(&p).map_err(|e| rquickjs::Error::new_loading_message(&p, e.to_string()))?,
    };
    TypedArray::<u8>::new(ctx, b)
}

fn install(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let h = Object::new(ctx.clone())?;
    h.set("cwd", Function::new(ctx.clone(), || {
        std::env::current_dir().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default()
    })?)?;
    h.set("kind", Function::new(ctx.clone(), |p: String| -> Option<String> {
        if embedded(&p).is_some() {
            return Some("file".into());
        }
        let m = std::fs::metadata(&p).ok()?;
        Some(if m.is_dir() { "dir" } else { "file" }.to_string())
    })?)?;
    h.set("readText", Function::new(ctx.clone(), |p: String| -> rquickjs::Result<String> {
        match embedded(&p) {
            Some(s) => Ok(s.to_string()),
            None => std::fs::read_to_string(&p).map_err(|e| rquickjs::Error::new_loading_message(&p, e.to_string())),
        }
    })?)?;
    h.set("readBytes", Function::new(ctx.clone(), read_bytes)?)?;
    h.set("readDir", Function::new(ctx.clone(), |p: String| -> rquickjs::Result<Vec<Vec<String>>> {
        let rd = std::fs::read_dir(&p).map_err(|e| rquickjs::Error::new_loading_message(&p, e.to_string()))?;
        let mut v: Vec<Vec<String>> = rd
            .flatten()
            .map(|e| {
                let dir = std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir());
                vec![e.file_name().to_string_lossy().into_owned(), if dir { "dir" } else { "file" }.to_string()]
            })
            .collect();
        v.sort();
        Ok(v)
    })?)?;
    h.set("env", Function::new(ctx.clone(), || std::env::vars().collect::<HashMap<String, String>>())?)?;
    h.set("platform", Function::new(ctx.clone(), || match std::env::consts::OS {
        "macos" => "darwin".to_string(),
        "windows" => "win32".to_string(),
        o => o.to_string(),
    })?)?;
    h.set("print", Function::new(ctx.clone(), |s: String| eprintln!("{s}"))?)?;
    h.set("math", math(ctx)?)?;
    h.set("curveSpan", Function::new(ctx.clone(), curve_span)?)?;
    ctx.globals().set("__host", h)?;
    ctx.eval::<(), _>(SHIM)?;
    Ok(())
}

/// Math from Rust (libm, ports of fdlibm), so every computer gives the same bits.
///
/// Made as plain QuickJS functions, not through rquickjs's `Function::new`: that
/// path costs several times the math itself per call, and outlines made with
/// `curve()` (or a model's own loops) call these hundreds of thousands of times.
fn math<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
    use rquickjs::qjs::{self, JSContext, JSValue};
    use std::ffi::{c_int, CStr};

    type Raw = unsafe extern "C" fn(*mut JSContext, JSValue, c_int, *mut JSValue) -> JSValue;
    // A number from an argument, as `+x` would give it (QuickJS fills missing
    // arguments, up to the function's length, with undefined).
    unsafe fn arg(ctx: *mut JSContext, argv: *mut JSValue, i: usize) -> Option<f64> {
        let mut x = 0.0;
        (unsafe { qjs::JS_ToFloat64(ctx, &mut x, *argv.add(i)) } >= 0).then_some(x)
    }
    let m = Object::new(ctx.clone())?;
    let set = |name: &CStr, f: Raw, len: c_int| -> rquickjs::Result<()> {
        // SAFETY: a new function value owned by the returned Value.
        let v = unsafe {
            let raw = qjs::JS_NewCFunction2(ctx.as_raw().as_ptr(), Some(f), name.as_ptr(), len, qjs::JSCFunctionEnum_JS_CFUNC_generic, 0);
            rquickjs::Value::from_raw(ctx.clone(), raw)
        };
        m.set(name.to_str().unwrap(), v)
    };
    macro_rules! one {
        ($($n:ident),*) => { $( {
            unsafe extern "C" fn f(ctx: *mut JSContext, _: JSValue, _: c_int, argv: *mut JSValue) -> JSValue {
                match unsafe { arg(ctx, argv, 0) } {
                    Some(x) => qjs::JS_NewFloat64(libm::$n(x)),
                    None => qjs::JS_EXCEPTION,
                }
            }
            set(&CStr::from_bytes_with_nul(concat!(stringify!($n), "\0").as_bytes()).unwrap(), f, 1)?;
        } )* };
    }
    macro_rules! two {
        ($($n:ident),*) => { $( {
            unsafe extern "C" fn f(ctx: *mut JSContext, _: JSValue, _: c_int, argv: *mut JSValue) -> JSValue {
                match unsafe { (arg(ctx, argv, 0), arg(ctx, argv, 1)) } {
                    (Some(a), Some(b)) => qjs::JS_NewFloat64(libm::$n(a, b)),
                    _ => qjs::JS_EXCEPTION,
                }
            }
            set(&CStr::from_bytes_with_nul(concat!(stringify!($n), "\0").as_bytes()).unwrap(), f, 2)?;
        } )* };
    }
    one!(sin, cos, tan, asin, acos, atan, exp, log, log10, log2, expm1, log1p, sinh, cosh, tanh, asinh, acosh, atanh, cbrt);
    two!(atan2, pow);
    unsafe extern "C" fn hypot(ctx: *mut JSContext, _: JSValue, argc: c_int, argv: *mut JSValue) -> JSValue {
        let mut xs = Vec::with_capacity(argc.max(0) as usize);
        for i in 0..argc.max(0) as usize {
            match unsafe { arg(ctx, argv, i) } {
                Some(x) => xs.push(x),
                None => return qjs::JS_EXCEPTION,
            }
        }
        qjs::JS_NewFloat64(hypot_of(&xs))
    }
    set(c"hypot", hypot, 2)?;
    Ok(m)
}

/// The library's `curveSpan` (packages/codeto3d/src/index.ts), the same steps in
/// the same order so it gives the same bits: the points one piece of a curve()
/// keeps, as x, y, x, y... In the interpreter it was most of the time of a model
/// with many curved leaves (256 samples per piece, each with trig).
fn curve_span(q: Vec<f64>, t1: f64, t2: f64, t3: f64, walls: Vec<f64>, lathe: bool, max_turn: f64) -> rquickjs::Result<Vec<f64>> {
    if q.len() != 8 || walls.len() % 3 != 0 {
        return Err(rquickjs::Error::new_from_js("curveSpan", "points"));
    }
    let [x0, y0, x1, y1, x2, y2, x3, y3] = <[f64; 8]>::try_from(q).unwrap();
    const STEPS: usize = 256;
    let mut fx = [0.0f64; STEPS + 1];
    let mut fy = [0.0f64; STEPS + 1];
    (fx[0], fy[0]) = (x1, y1);
    for k in 1..STEPS {
        let t = t1 + ((t2 - t1) * k as f64) / STEPS as f64;
        let (wa1, wa2, wa3) = ((t - 0.0) / (t1 - 0.0), (t - t1) / (t2 - t1), (t - t2) / (t3 - t2));
        let (a1x, a1y) = (x0 + (x1 - x0) * wa1, y0 + (y1 - y0) * wa1);
        let (a2x, a2y) = (x1 + (x2 - x1) * wa2, y1 + (y2 - y1) * wa2);
        let (a3x, a3y) = (x2 + (x3 - x2) * wa3, y2 + (y3 - y2) * wa3);
        let (wb1, wb2) = ((t - 0.0) / (t2 - 0.0), (t - t1) / (t3 - t1));
        let (b1x, b1y) = (a1x + (a2x - a1x) * wb1, a1y + (a2y - a1y) * wb1);
        let (b2x, b2y) = (a2x + (a3x - a2x) * wb2, a2y + (a3y - a2y) * wb2);
        let wc = (t - t1) / (t2 - t1);
        let mut c = [b1x + (b2x - b1x) * wc, b1y + (b2y - b1y) * wc];
        for w in walls.chunks_exact(3) {
            // (An axis other than 0 or 1 reads undefined in JS: NaN, never < 0.)
            let Some(slot) = (if w[0] == 0.0 { Some(0) } else if w[0] == 1.0 { Some(1) } else { None }) else { continue };
            if (c[slot] - w[1]) * w[2] < 0.0 {
                c[slot] = w[1];
            }
        }
        // Math.max(0, x): NaN stays NaN, and 0 or -0 gives +0.
        fx[k] = if lathe { if c[0].is_nan() { c[0] } else if c[0] > 0.0 { c[0] } else { 0.0 } } else { c[0] };
        fy[k] = c[1];
    }
    (fx[STEPS], fy[STEPS]) = (x2, y2);
    let dir = |a: usize, b: usize| libm::atan2(fy[b] - fy[a], fx[b] - fx[a]);
    let turn = |x: f64, y: f64| libm::atan2(libm::sin(y - x), libm::cos(y - x)).abs();
    let mut kept = Vec::new();
    let mut last = 0;
    let mut first = dir(0, 1);
    for k in 2..=STEPS {
        let here = dir(k - 1, k);
        if turn(dir(last, k - 1), here) > max_turn || turn(first, here) > max_turn {
            kept.extend([fx[k - 1], fy[k - 1]]);
            last = k - 1;
            first = here;
        }
    }
    Ok(kept)
}

/// Math.hypot as V8 computes it (scaled, with compensated sums), so the result
/// does not depend on the order of rounding in a plain sum of squares.
fn hypot_of(xs: &[f64]) -> f64 {
    let mut max = 0.0f64;
    let mut nan = false;
    for &x in xs {
        let v = x.abs();
        if v.is_nan() {
            nan = true;
        } else if v > max {
            max = v;
        }
    }
    if max == f64::INFINITY {
        return f64::INFINITY;
    }
    if nan {
        return f64::NAN;
    }
    if max == 0.0 {
        return 0.0;
    }
    let (mut sum, mut comp) = (0.0f64, 0.0f64);
    for &x in xs {
        let n = x.abs() / max;
        let s = n * n - comp;
        let p = sum + s;
        comp = p - sum - s;
        sum = p;
    }
    sum.sqrt() * max
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_back_to_the_written_line() {
        let src = "type P = { x: number };\n\ninterface Q {\n  y: string;\n}\nconst a: P = { x: 1 };\nexport const b = a.x ** 2;\n";
        let (js, map) = to_js("/m.ts", src).unwrap();
        assert!(js.contains("Math.pow"), "{js}");
        let gl = js.lines().position(|l| l.contains("Math.pow")).unwrap() as u32 + 1;
        assert_eq!(original(&map, gl, 1).map(|p| p.0), Some(7));
    }

    #[test]
    fn syntax_errors_say_where() {
        let e = to_js("/m.ts", "const a = 1;\nconst b = ;\n").unwrap_err();
        assert!(e.starts_with("/m.ts:2:"), "{e}");
    }

    #[test]
    fn stack_lines() {
        assert_eq!(frame("    at foo (/a/b.ts:3:4)"), Some("/a/b.ts:3:4"));
        assert_eq!(frame("    at /a/b.ts:3:4"), Some("/a/b.ts:3:4"));
        assert_eq!(split_loc("C:\\a\\b.ts:3:4"), Some(("C:\\a\\b.ts", 3, 4)));
    }
}
