use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use codeto3d_core::{self as core, RenderOptions, Source, View};

mod init;
mod js;
mod summary;
mod view;

const HELP: &str = include_str!("help.txt");

/// codeto3d: build 3D models from code. Model files (.ts or .js) run in the
/// JavaScript engine built into this program; scene JSON works too, and `-`
/// reads scene JSON from stdin.
#[derive(Parser)]
#[command(name = "codeto3d", version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Mesh the scene and write a .glb file.
    Build {
        input: String,
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Freeze every skeleton in this named pose (deformed meshes, no skins).
        #[arg(long)]
        pose: Option<String>,
        /// For a .obj: remesh into quads in rows that follow the shape (a
        /// direction field), instead of joining triangles in pairs.
        #[arg(long)]
        quads: bool,
    },
    /// Render a PNG preview grid, of the exact shape or of the exported meshes.
    Render {
        input: String,
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Tile size in pixels.
        #[arg(long, default_value_t = 384)]
        size: u32,
        /// Comma-separated: front, back, left, right, top, bottom, iso, or yaw:pitch[:fov] like -30:15.
        #[arg(long, default_value = "front,right,top,iso", allow_hyphen_values = true)]
        views: String,
        /// field (exact shape), mesh (exported triangles), wireframe, weights (skin weights per bone),
        /// or glb (the exported file read back, baked pictures included).
        #[arg(long, default_value = "field")]
        source: String,
        /// A named skeleton pose to show (renders the deformed mesh).
        #[arg(long)]
        pose: Option<String>,
        /// Draw bones on top of the mesh (weights always shows them).
        #[arg(long)]
        bones: bool,
        /// Show only this object (name or path like car/wheel) and its children, framed to fit.
        #[arg(long)]
        object: Option<String>,
        /// Frame one spot, still drawing everything around it: a part name, an object,
        /// "object#part", "x,y,z,r" or "x0,y0,z0,x1,y1,z1".
        #[arg(long, visible_alias = "zoom")]
        part: Option<String>,
        /// Show only one material layer's mask: white where it shows ("wear", "dirt" or a layer's name).
        #[arg(long)]
        layer: Option<String>,
        /// With --zoom: leave out what is in front of the spot (it casts no shadow either),
        /// so the close-up shows the spot even with something parked in front of it.
        #[arg(long)]
        clip: bool,
    },
    /// Write guide pictures for painting the model with an image tool: per view a
    /// preview, the surface colors, normals, depth, material and object masks, and
    /// cameras.json with each camera.
    Guides {
        input: String,
        /// The folder to write into (default: <model>-guides).
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Comma-separated: front, back, left, right, top, bottom, iso, or yaw:pitch[:fov].
        #[arg(long, default_value = "front,right,back,left,top,iso", allow_hyphen_values = true)]
        views: String,
        /// Picture size in pixels (square).
        #[arg(long, default_value_t = 1024)]
        size: u32,
    },
    /// Print a JSON report: sizes, triangle counts, disconnected pieces, warnings.
    Inspect {
        input: String,
        /// Only this object (a name or a path like car/wheel) and its children.
        #[arg(long)]
        object: Option<String>,
        /// A short text report instead of the full JSON.
        #[arg(long)]
        summary: bool,
    },
    /// Check the whole scene: what overlaps, what almost touches, what floats.
    Check {
        input: String,
        /// Print the full JSON report instead of sentences.
        #[arg(long)]
        json: bool,
        /// Touching distance in meters (default: half the finer voxel of each pair).
        #[arg(long)]
        tolerance: Option<f32>,
        /// Largest gap reported as a near miss, in meters.
        #[arg(long)]
        near: Option<f32>,
        /// Check in this skeleton pose (default: the scene's own pose; "rest": none).
        #[arg(long)]
        pose: Option<String>,
        /// Show only these parts of the report (comma-separated): problems
        /// (overlaps, near, floating, below), overlaps, near, floating, below,
        /// nested, setinto, inside, hair, touching.
        #[arg(long)]
        only: Option<String>,
    },
    /// Ask spatial questions: a JSON query (one or a list) of
    /// {"between":[a,b]}, {"ray":{"from":[..],"dir":[..]}}, {"closest":{"to":a,"point":[..]}},
    /// {"slide":{"move":a,"onto":b,"dir":[..]}}.
    Query {
        input: String,
        /// The question(s) as JSON.
        #[arg(long, short)]
        q: Option<String>,
        /// Print the full JSON answers instead of sentences.
        #[arg(long)]
        json: bool,
        /// How far apart two things are (or how deep they overlap): a,b.
        #[arg(long)]
        between: Option<String>,
        /// What a ray hits first: x,y,z:dx,dy,dz.
        #[arg(long, allow_hyphen_values = true)]
        ray: Option<String>,
        /// With --ray: only these objects (a,b).
        #[arg(long)]
        only: Option<String>,
        /// The nearest surface point of this object to --point.
        #[arg(long)]
        closest: Option<String>,
        #[arg(long, allow_hyphen_values = true)]
        point: Option<String>,
        /// How far this object can move before it touches --onto (along --dir, default down).
        #[arg(long)]
        slide: Option<String>,
        #[arg(long)]
        onto: Option<String>,
        #[arg(long, allow_hyphen_values = true)]
        dir: Option<String>,
        /// Closer than this (meters) counts as touching.
        #[arg(long)]
        tolerance: Option<f64>,
    },
    /// Print the scene IR (JSON) a model file makes.
    Ir { input: String },
    /// Show the model in the browser, building it again each time a file in its folder is saved.
    View {
        input: String,
        /// The first port to try (the next free one is used when it is taken).
        #[arg(long, default_value_t = 5180)]
        port: u16,
        /// Only print the address; do not open a browser.
        #[arg(long)]
        no_open: bool,
    },
    /// The cheatsheet (start here), "quickstart", or one topic of the reference in full.
    #[command(visible_alias = "cheatsheet")]
    Docs { topic: Option<String> },
    /// Set up a folder for writing models: types for the editor (tsconfig.json) and a first model.
    Init { dir: Option<PathBuf> },
    /// Compare the model with a picture of the real thing (PNG or JPEG, plain or
    /// transparent background): writes PICTURE | MODEL | DIFFERENCE and prints notes.
    Compare {
        input: String,
        picture: PathBuf,
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// The picture's angle: front, right, iso, ... or yaw:pitch[:fov] in degrees (-30:15, back:20).
        /// Several (a,b,c): each is scored and the best is drawn. auto: search for the angle.
        #[arg(long, default_value = "front", allow_hyphen_values = true)]
        view: String,
        /// Width of each panel in pixels.
        #[arg(long, default_value_t = 512)]
        size: u32,
        #[arg(long, default_value = "field")]
        source: String,
        #[arg(long)]
        pose: Option<String>,
        #[arg(long)]
        object: Option<String>,
    },
}

fn read_input(input: &str) -> Result<String, String> {
    if input == "-" && std::env::var_os("CODETO3D_WATCH_PARENT").is_some() {
        // From the node CLI: the scene ends at a 0 byte, and stdin stays open
        // while the CLI runs. When it closes (the CLI was stopped), stop too,
        // rather than run on alone for hours.
        use std::io::BufRead;
        let mut stdin = std::io::stdin().lock();
        let mut b = Vec::new();
        stdin.read_until(0, &mut b).map_err(|e| e.to_string())?;
        if b.pop() != Some(0) {
            std::process::exit(1);
        }
        drop(stdin);
        std::thread::spawn(|| {
            let mut rest = [0u8; 64];
            loop {
                match std::io::stdin().read(&mut rest) {
                    Ok(0) | Err(_) => std::process::exit(1),
                    Ok(_) => {}
                }
            }
        });
        String::from_utf8(b).map_err(|e| e.to_string())
    } else if input == "-" {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).map_err(|e| e.to_string())?;
        Ok(s)
    } else if input.to_ascii_lowercase().ends_with(".glb") {
        Err(format!("{input}: a .glb file can only be drawn (codeto3d render); the other commands need the model (.ts or .json)"))
    } else if !Path::new(input).exists() {
        Err(format!("file not found: {input}"))
    } else if js::is_code(input) {
        js::scene_ir(input, 0)
    } else {
        std::fs::read_to_string(input).map_err(|e| format!("{input}: {e}"))
    }
}

/// Whether the scene bakes its surfaces into pictures (as the engine decides it).
fn textures_on(ir: &str) -> bool {
    let v: serde_json::Value = serde_json::from_str(ir).unwrap_or_default();
    match &v["settings"]["textures"] {
        serde_json::Value::Bool(false) => false,
        serde_json::Value::Null => ["\"pattern\":", "\"wear\":", "\"dirt\":", "\"layers\":", "\"images\":"].iter().any(|k| ir.contains(k)),
        _ => true,
    }
}

/// "x,y,z" as three numbers.
fn vec3(text: &str, flag: &str) -> Result<[f64; 3], String> {
    let v: Vec<f64> = text.split(',').map(|x| x.trim().parse::<f64>().unwrap_or(f64::NAN)).collect();
    if v.len() != 3 || v.iter().any(|x| !x.is_finite()) {
        return Err(format!("--{flag} must be three numbers like 0,1.5,0, got {text}"));
    }
    Ok([v[0], v[1], v[2]])
}

/// The questions the query flags ask (between, ray, closest, slide, then --q), as JSON.
#[allow(clippy::too_many_arguments)]
fn queries_from(
    q: Option<&str>,
    tolerance: Option<f64>,
    between: Option<&str>,
    ray: Option<&str>,
    only: Option<&str>,
    closest: Option<&str>,
    point: Option<&str>,
    slide: Option<&str>,
    onto: Option<&str>,
    dir: Option<&str>,
) -> Result<String, String> {
    use serde_json::{json, Value};
    if tolerance.is_some_and(|t| !t.is_finite() || t < 0.0) {
        return Err("--tolerance must be a length in meters (0 or more)".into());
    }
    let with_tol = |mut q: Value| {
        if let (Some(t), Some(o)) = (tolerance, q.as_object_mut()) {
            o.entry("tolerance").or_insert(json!(t));
        }
        q
    };
    let names = |t: &str| t.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect::<Vec<_>>();
    let mut qs: Vec<Value> = Vec::new();
    if let Some(b) = between {
        let pair = names(b);
        if pair.len() != 2 {
            return Err("--between needs two names, like --between table,chair".into());
        }
        qs.push(with_tol(json!({ "between": pair })));
    }
    if let Some(r) = ray {
        let parts: Vec<&str> = r.split(':').collect();
        if parts.len() != 2 {
            return Err("--ray needs a start and a direction, like --ray 0,2,0:0,-1,0".into());
        }
        let mut ray = json!({ "from": vec3(parts[0], "ray")?, "dir": vec3(parts[1], "ray")? });
        if let Some(o) = only {
            ray["only"] = json!(names(o));
        }
        qs.push(with_tol(json!({ "ray": ray })));
    } else if only.is_some() {
        return Err("--only goes with --ray".into());
    }
    match (closest, point) {
        (Some(c), Some(p)) => qs.push(with_tol(json!({ "closest": { "to": c, "point": vec3(p, "point")? } }))),
        (Some(_), None) => return Err("--closest needs --point x,y,z".into()),
        (None, Some(_)) => return Err("--point goes with --closest".into()),
        (None, None) => {}
    }
    match (slide, onto) {
        (Some(s), Some(o)) => {
            let mut sl = json!({ "move": s, "onto": o });
            if let Some(d) = dir {
                sl["dir"] = json!(vec3(d, "dir")?);
            }
            qs.push(with_tol(json!({ "slide": sl })));
        }
        (Some(_), None) => return Err("--slide needs --onto: what it slides onto".into()),
        (None, _) if onto.is_some() || dir.is_some() => return Err("--onto and --dir go with --slide".into()),
        _ => {}
    }
    if let Some(q) = q {
        let v: Value = serde_json::from_str(q).map_err(|e| format!("--q is not valid JSON: {e}"))?;
        let given = match v {
            Value::Array(a) => a,
            one => vec![one],
        };
        qs.extend(given.into_iter().map(with_tol));
    }
    if qs.is_empty() {
        return Err("query needs a question: --between, --ray, --closest, --slide or --q".into());
    }
    Ok(Value::Array(qs).to_string())
}

fn default_out(input: &str, ext: &str) -> PathBuf {
    if input == "-" {
        PathBuf::from(format!("scene.{ext}"))
    } else {
        Path::new(input).with_extension(ext)
    }
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.cmd {
        Cmd::Build { input, out, pose, quads } => {
            // From reading the scene: placing, settling, ropes and straps count too.
            let t = Instant::now();
            let scene = core::parse_scene(&read_input(&input)?).map_err(|e| e.to_string())?;
            let out = out.unwrap_or_else(|| default_out(&input, "glb"));
            // A .obj: four-sided faces where triangles pair well, for editing in Blender.
            if out.extension().is_some_and(|e| e.eq_ignore_ascii_case("obj")) {
                if pose.is_some() {
                    return Err("--pose is not supported for .obj files (build a .glb)".into());
                }
                let mtl_path = out.with_extension("mtl");
                let mtl_name = mtl_path.file_name().and_then(|n| n.to_str()).unwrap_or("model.mtl").to_string();
                let (obj, mtl, st) = core::obj::build_obj(&scene, &mtl_name, core::obj::ObjOptions { quads }).map_err(|e| e.to_string())?;
                std::fs::write(&out, &obj).map_err(|e| format!("could not write {}: {e}", out.display()))?;
                std::fs::write(&mtl_path, &mtl).map_err(|e| format!("could not write {}: {e}", mtl_path.display()))?;
                eprintln!(
                    "wrote {} ({} KB, {} quads + {} triangles, {:.0}% of the surface in quads, {:.0}% of points with 4 edges, corners {:.0} deg off square (half), {:.0} deg (worst)) in {:.2?}",
                    out.display(),
                    obj.len() / 1024,
                    st.quads,
                    st.triangles,
                    st.quad_area * 100.0,
                    st.valence4 * 100.0,
                    st.corner_median,
                    st.corner_worst,
                    t.elapsed()
                );
                if st.fallbacks > 0 {
                    eprintln!("note: {} object(s) could not be remeshed cleanly and were paired instead", st.fallbacks);
                }

                return Ok(());
            }
            if quads {
                return Err("--quads is for .obj files (glTF holds only triangles): use -o model.obj".into());
            }
            let glb = core::build_glb_posed(&scene, pose.as_deref()).map_err(|e| e.to_string())?;
            // The file there already holds exactly this: left as it is.
            let same = std::fs::metadata(&out).is_ok_and(|m| m.len() == glb.len() as u64) && std::fs::read(&out).is_ok_and(|b| b == glb);
            if same {
                eprintln!("{} is up to date ({} KB, nothing changed) in {:.2?}", out.display(), glb.len() / 1024, t.elapsed());
                return Ok(());
            }
            std::fs::write(&out, &glb).map_err(|e| format!("could not write {}: {e}", out.display()))?;
            eprintln!("wrote {} ({} KB) in {:.2?}", out.display(), glb.len() / 1024, t.elapsed());
        }
        Cmd::Render { input, out, size, views, source, pose, bones, object, part, layer, clip } => {
            // From reading the scene: placing, settling, ropes and straps count too.
            let t = Instant::now();
            let views = View::parse_list(&views).map_err(|e| e.to_string())?;
            let source = Source::parse(&source).map_err(|e| e.to_string())?;
            let opts = RenderOptions { size, views, source, pose, bones, focus: object, part, labels: true, bloom: true, layer, clip };
            // A .glb file (made here or anywhere else) is drawn as it is.
            let png = if Path::new(&input).extension().is_some_and(|e| e.eq_ignore_ascii_case("glb")) {
                let bytes = std::fs::read(&input).map_err(|e| format!("{input}: {e}"))?;
                core::render_glb_file_png(&bytes, &opts).map_err(|e| e.to_string())?
            } else {
                // One object alone: only what places it (see parse_scene_for).
                // The exact shape at rest sizes no pictures.
                let only = opts.focus.as_deref().filter(|_| opts.part.is_none());
                let pictures = !(opts.source == Source::Field && opts.pose.is_none() && !opts.bones);
                let ir = read_input(&input)?;
                // (The mesh source draws the file itself when textures are on, except
                // with --bones or a posed zoom to a part.)
                let mesh_as_is = opts.source == Source::Mesh
                    && (opts.bones || (opts.pose.is_some() && opts.part.as_deref().is_some_and(|p| !p.contains(','))));
                if (mesh_as_is || opts.source == Source::Wireframe) && textures_on(&ir) {
                    let s = if opts.source == Source::Mesh { "mesh" } else { "wireframe" };
                    eprintln!("note: textures are on, so paint, patterns and layers live in the baked pictures, which --source {s} does not draw; --source glb does");
                }
                let scene = core::parse_scene_for(&ir, only, pictures).map_err(|e| e.to_string())?;
                core::render_png(&scene, &opts).map_err(|e| e.to_string())?
            };
            let out = out.unwrap_or_else(|| default_out(&input, "png"));
            std::fs::write(&out, &png).map_err(|e| format!("could not write {}: {e}", out.display()))?;
            eprintln!("wrote {} in {:.2?}", out.display(), t.elapsed());
        }
        Cmd::Compare { input, picture, out, view, size, source, pose, object } => {
            // From reading the scene: placing, settling, ropes and straps count too.
            let t = Instant::now();
            let scene = core::parse_scene(&read_input(&input)?).map_err(|e| e.to_string())?;
            let source = Source::parse(&source).map_err(|e| e.to_string())?;
            let bytes = std::fs::read(&picture).map_err(|e| format!("{}: {e}", picture.display()))?;
            let opts = RenderOptions { source, pose, focus: object, ..RenderOptions::default() };
            let (png, report) = core::compare_views_png(&scene, &bytes, &view, size, &opts).map_err(|e| e.to_string())?;
            // One file per picture, so comparing with several pictures keeps them all.
            let stem = picture.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let out = out.unwrap_or_else(|| default_out(&input, &format!("{stem}.compare.png")));
            std::fs::write(&out, &png).map_err(|e| format!("could not write {}: {e}", out.display()))?;
            if !report.tried.is_empty() {
                let list: Vec<String> = report.tried.iter().map(|(v, s)| format!("{v} {:.0}%", s * 100.0)).collect();
                println!("views tried, best first: {}", list.join(", "));
            }
            println!("view: {}", report.view);
            println!("outline match: {:.0}%", report.outline_match * 100.0);
            for n in &report.notes {
                println!("- {n}");
            }
            if let Some(l) = report.look_match {
                println!("look match: {:.0}%", l * 100.0);
                for n in &report.look_notes {
                    println!("- {n}");
                }
            }
            eprintln!("wrote {} in {:.2?}", out.display(), t.elapsed());
        }
        Cmd::Guides { input, out, views, size } => {
            let t = Instant::now();
            let scene = core::parse_scene(&read_input(&input)?).map_err(|e| e.to_string())?;
            let views = View::parse_list(&views).map_err(|e| e.to_string())?;
            let files = core::guides(&scene, &views, size).map_err(|e| e.to_string())?;
            let dir = out.unwrap_or_else(|| {
                let stem = if input == "-" { "scene".to_string() } else { Path::new(&input).with_extension("").to_string_lossy().to_string() };
                PathBuf::from(format!("{stem}-guides"))
            });
            std::fs::create_dir_all(&dir).map_err(|e| format!("could not make {}: {e}", dir.display()))?;
            for (name, bytes) in &files {
                let p = dir.join(name);
                std::fs::write(&p, bytes).map_err(|e| format!("could not write {}: {e}", p.display()))?;
            }
            eprintln!("wrote {} files to {} in {:.2?}", files.len(), dir.display(), t.elapsed());
        }
        Cmd::Check { input, json, tolerance, near, pose, only } => {
            // A wrong part name is said before the (slow) check.
            if let Some(o) = &only {
                core::check::summary_only(&serde_json::json!({}), o)?;
            }
            let scene = core::parse_scene(&read_input(&input)?).map_err(|e| e.to_string())?;
            let r = core::check_json_posed(&scene, tolerance, near, pose.as_deref()).map_err(|e| e.to_string())?;
            if json {
                println!("{r}");
            } else {
                let v: serde_json::Value = serde_json::from_str(&r).map_err(|e| e.to_string())?;
                let lines: Vec<String> = match &only {
                    Some(o) => core::check::summary_only(&v, o)?,
                    None => v["summary"].as_array().into_iter().flatten().map(|l| l.as_str().unwrap_or("").to_string()).collect(),
                };
                for l in lines {
                    println!("{l}");
                }
            }
        }
        Cmd::Query { input, q, json, between, ray, only, closest, point, slide, onto, dir, tolerance } => {
            let q = queries_from(
                q.as_deref(),
                tolerance,
                between.as_deref(),
                ray.as_deref(),
                only.as_deref(),
                closest.as_deref(),
                point.as_deref(),
                slide.as_deref(),
                onto.as_deref(),
                dir.as_deref(),
            )?;
            core::check_query(&q).map_err(|e| e.to_string())?;
            let scene = core::parse_scene(&read_input(&input)?).map_err(|e| e.to_string())?;
            let r = core::query_json(&scene, &q).map_err(|e| e.to_string())?;
            if json {
                println!("{r}");
            } else {
                let v: serde_json::Value = serde_json::from_str(&r).map_err(|e| e.to_string())?;
                for a in v.as_array().into_iter().flatten() {
                    println!("{}", a["says"].as_str().unwrap_or(""));
                }
            }
        }
        Cmd::Inspect { input, object, summary } => {
            let scene = core::parse_scene_for(&read_input(&input)?, object.as_deref(), true).map_err(|e| e.to_string())?;
            let r = core::inspect_json_of(&scene, object.as_deref()).map_err(|e| e.to_string())?;
            if summary {
                let v: serde_json::Value = serde_json::from_str(&r).map_err(|e| e.to_string())?;
                println!("{}", summary::inspect(&v));
            } else {
                println!("{r}");
            }
        }
        Cmd::Ir { input } => {
            if js::is_code(&input) {
                println!("{}", js::scene_ir(&input, 2)?);
            } else {
                print!("{}", read_input(&input)?);
            }
        }
        Cmd::View { input, port, no_open } => {
            if !Path::new(&input).is_file() {
                return Err(format!("file not found: {input}"));
            }
            view::view(&input, port, !no_open)?;
        }
        Cmd::Docs { topic } => match js::docs(topic.as_deref())? {
            Ok(text) => print!("{text}"),
            Err(e) => return Err(e),
        },
        Cmd::Init { dir } => init::init(dir.as_deref().unwrap_or(Path::new(".")))?,
    }
    Ok(())
}

// Many threads make and drop small tapes at once (field previews, baking): the
// Windows heap made them wait on each other, and gave 45,000 tapes back in 12 s
// at the end of a bonsai preview (3 s to draw). mimalloc keeps each thread's
// memory apart.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 || matches!(args[1].as_str(), "help" | "-h" | "--help") && args.len() == 2 {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
