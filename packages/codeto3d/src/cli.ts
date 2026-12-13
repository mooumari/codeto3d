#!/usr/bin/env node
import { spawn, spawnSync } from "node:child_process";
import { existsSync, writeFileSync, readFileSync, statSync, mkdirSync } from "node:fs";
import * as nodeModule from "node:module";
import { resolve, extname, relative, basename } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { toIR, type SceneInput, type SceneIR } from "./index.js";
import { buildGlb, buildObj, renderPng, renderGlbFilePng, comparePng, inspect, check, checkSummary, query, guides, type Answer, type CheckReport, type Query, type Report, type View } from "./node.js";

const HELP = `codeto3d: build 3D models from code

usage:
  codeto3d build   <model.ts|scene.json> [-o out.glb|out.obj [--quads]] [--pose name]
  codeto3d render  <model.ts|scene.json|file.glb> [-o out.png] [--size 384] [--views front,right,top,iso]
                   [--source field|mesh|wireframe|weights|glb] [--pose name] [--bones] [--object name] [--zoom where [--clip]] [--layer name]
  codeto3d inspect <model.ts|scene.json> [--summary] [--object name]
  codeto3d compare <model.ts|scene.json> <picture.png|jpg> [-o out.png] [--view auto|front|yaw:pitch[:fov]]
                   [--size 512] [--source field|mesh] [--pose name] [--object name]
  codeto3d guides  <model.ts|scene.json> [-o folder] [--views front,right,back,left,top,iso] [--size 1024]
  codeto3d check   <model.ts|scene.json> [--json] [--tolerance 0.002] [--near 0.05] [--pose name]
                   [--only problems|overlaps,near,floating,below,...]
  codeto3d query   <model.ts|scene.json> [--between a,b] [--ray x,y,z:dx,dy,dz [--only a,b]]
                   [--closest name --point x,y,z] [--slide name --onto name [--dir x,y,z]]
                   [--q '<json>'] [--tolerance 0.002] [--json]
  codeto3d ir      <model.ts|scene.json> print the scene IR as JSON
  codeto3d view    <model.ts|scene.json> [--port 5180] [--no-open]
  codeto3d docs    [topic]   the cheatsheet (start here), "quickstart", or one topic in full

A model file default-exports a scene, an object, a shape, or an array of them.
Views: front, back, left, right, top, bottom, iso, or any angle as yaw:pitch[:fov] in
degrees (30:15 is a bit to the right and above; yaw 90 is the right side, pitch 90 looks
straight down; fov is the lens angle, default 35, 0 for none). A side with a pitch works
too: back:30. Negative angles are fine: --view -30:15.
Compare: draws the model from the picture's angle (--view), lines its outline up with the
object in the picture (plain or transparent background), and writes PICTURE | MODEL |
DIFFERENCE with notes on where they differ, to model.picture.compare.png.
--view auto searches for the picture's angle and lens; --view a,b,c tries each and
draws the best.
Source: field renders the exact shape; mesh and wireframe render the exported triangles;
weights colors the mesh by skin weights, one color per bone; glb draws the exported
file itself, baked pictures included (--object and --zoom work with it too).
A .glb file: render draws any .glb as it is (--source glb or wireframe); --object and
--zoom take its node names.
Bones: draw each bone as a stick with a dot at its joint (weights always does).
Object: show only this object (name, or path like car/wheel) and its children, zoomed to fit.
Zoom: frame the picture on one spot of the scene, still drawing everything around it
(like cropping a picture of the whole scene): a part name (set with .name()), an object
(name or path), "object#part", a point and radius "x,y,z,r", or a box "x0,y0,z0,x1,y1,z1".
Points and boxes are world coordinates in meters (where things are in the whole scene, after
groups, positions and placing; inspect lists each object's "at"), framed on what is drawn
inside them. --part is the same. Clip (with --zoom): leave out what is in front of the spot
(it casts no shadow either), so a close-up of a wall is not hidden by the truck parked in
front of it; it works with every source and with --pose.
Layer: show one material layer's mask (wear, dirt or a layer's name): white where it shows.
Guides: writes pictures for painting the model with an image tool (an AI one, say),
into a folder (default <model>-guides): per view <view>.shaded.png (the preview),
.color.png (the surface's own colors, no light), .normal.png, .depth.png,
.material.png and .object.png (flat colors per material and object), and
cameras.json with each camera exactly. Pictures painted from those views, saved as
<view>.png in the folder, go back on the model with paint(fromViews(folder)).
Summary: inspect prints a short text report (sizes, triangles, pieces, warnings)
instead of the full JSON.
Check: finds objects that overlap (how deep, and which way to move them apart),
objects that almost touch, and objects that float with nothing under them. Gaps and
depths are measured on the exact shapes, not the triangles. Names in the answers are
object paths (car/wheel). --tolerance: closer than this counts as touching (default
half a voxel). --near: the largest gap called a near miss.
Query: asks one or more spatial questions. --between a,b: how far apart (or how deep
they overlap). --ray from:dir: what a ray hits first, and where (--only limits it to
some objects). --closest name --point x,y,z: the nearest surface point. --slide name
--onto name: how far name can move (along --dir, default straight down) before it
touches. Names can be object names, paths (car/wheel), or named parts (table#top).
--q takes the questions as JSON, like '[{"between":["a","b"]}]'.
View: shows the model in the browser (turn it with the mouse) and builds it again
each time you save the file, or a code file in its folder. After each build it runs
inspect and check: the page lists the objects and the problems (click one to fly to
it), and clicking the model tells what you clicked. Buttons switch the look
(clay, wireframe, x-ray, texture channels, bone weights), the view, the pose,
the detail level and collision shapes, and measure or cut the model. Ctrl+C stops it.
--no-open: only print the address, do not open a browser.
Pose: a named skeleton pose. render shows the exported mesh deformed by it;
build freezes skeletons in it (deformed meshes, no skins); check checks it.
A scene with its own pose (scene(...).pose("kneel")) is rendered, built and
checked in it by default; --pose rest shows it at rest.`;

/** Flags that take no value. */
const SWITCHES = new Set(["bones", "summary", "json", "quads", "no-open", "clip"]);

/** Flags each command accepts. */
const FLAGS: Record<string, string[]> = {
  build: ["out", "pose", "quads"],
  render: ["out", "size", "views", "source", "pose", "bones", "object", "part", "zoom", "layer", "clip"],
  inspect: ["summary", "object"],
  compare: ["out", "view", "size", "source", "pose", "object"],
  guides: ["out", "views", "size"],
  check: ["json", "tolerance", "near", "pose", "only"],
  query: ["json", "tolerance", "between", "ray", "only", "closest", "point", "slide", "onto", "dir", "q"],
  ir: [],
  view: ["port", "no-open"],
};

function usage(msg: string): never {
  console.error(`error: ${msg}\n(run "codeto3d help" for usage)`);
  process.exit(1);
}

function parseArgs(argv: string[]) {
  const pos: string[] = [];
  const flags: Record<string, string> = {};
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i]!;
    if (a === "-h" || a === "--help") flags.help = "";
    else if (a.startsWith("--") && SWITCHES.has(a.slice(2).split("=")[0]!)) {
      const [k, v] = a.slice(2).split("=", 2) as [string, string | undefined];
      if (v !== undefined && v !== "true" && v !== "false") usage(`--${k} takes no value (or =true / =false)`);
      if (v !== "false") flags[k] = "true";
    }
    else if (a === "-o" || a.startsWith("--")) {
      let [k, v] = a === "-o" ? ["out", undefined] : (a.slice(2).split("=", 2) as [string, string | undefined]);
      if (!Object.values(FLAGS).some((f) => f.includes(k))) usage(`unknown option --${k}`);
      if (flags[k] !== undefined) usage(`--${k} is given twice; to ask several questions of one kind, use --q '[{...}, {...}]'`);
      if (v === undefined) {
        v = argv[++i];
        // A value may start with "-" when it is a number (--view -30:15).
        if (v === undefined || /^-(?![\d.])/.test(v)) usage(`${a} needs a value`);
      }
      flags[k] = v;
    } else if (a.startsWith("-") && a !== "-") usage(`unknown flag ${a}`);
    else pos.push(a);
  }
  // --zoom is the friendlier name for --part (which also takes objects, points and boxes).
  if (flags.zoom !== undefined) {
    if (flags.part !== undefined) usage("give --zoom or --part, not both (they are the same)");
    flags.part = flags.zoom;
    delete flags.zoom;
  }
  return { pos, flags };
}

/**
 * Model files import from "codeto3d". Point that at this very package, so a model
 * works from any folder (no node_modules needed next to it) and shares this copy.
 */
function resolveSelf() {
  const self: Record<string, string> = {
    codeto3d: new URL("./index.js", import.meta.url).href,
    "codeto3d/node": new URL("./node.js", import.meta.url).href,
  };
  type Next = (spec: string, ctx: unknown) => unknown;
  const register = (nodeModule as unknown as { registerHooks?: (h: { resolve: (s: string, c: unknown, n: Next) => unknown }) => void })
    .registerHooks;
  register?.({
    resolve: (spec, ctx, next) => (self[spec] ? { url: self[spec], shortCircuit: true } : next(spec, ctx)),
  });
}

async function load(file: string): Promise<SceneIR> {
  resolveSelf();
  const abs = resolve(file);
  if (extname(abs) === ".json") return JSON.parse(readFileSync(abs, "utf8")) as SceneIR;
  const mod = (await import(pathToFileURL(abs).href)) as { default?: SceneInput; scene?: SceneInput };
  const exported = mod.default ?? mod.scene;
  if (exported === undefined) throw new Error(`${file}: no default export (export default scene(...))`);
  return toIR(exported);
}

/** One compare picture per photo: model.photo.compare.png. */
function compareExt(picture: string): string {
  return "." + basename(picture).replace(/\.[^.]*$/, "") + ".compare.png";
}

function guidesDir(input: string, flag: string | undefined): string {
  return flag || input.replace(/\.(m?[jt]s|json)$/, "") + "-guides";
}

function outPath(input: string, flag: string | undefined, ext: string): string {
  return flag || input.replace(/\.(m?[jt]s|json)$/, "") + ext;
}

/** A short text version of an inspect report. */
function summary(r: Report): string {
  const f = (v: number[]) => v.map((x) => +x.toFixed(3)).join(" x ");
  const lines = [`${r.objectCount} objects, ${r.triangles} triangles, scene size ${r.sceneBounds ? f(r.sceneBounds.size) : "empty"}`];
  if (r.placed?.length) lines.push("placed:", ...r.placed.map((p) => `- ${p}`));
  let groups = 0;
  // Layers not on any sampled spot of a material, said once at the end by
  // layer (a lamp in one room is on nothing in the others: hundreds of lines).
  const missing = new Map<string, string[]>();
  // Warnings said once for several objects, below: not again on each.
  const shared = new Set((r.repeated ?? []).flatMap((g) => g.items.map(([o, w]) => `${o}:${w}`)));
  for (const [oi, o] of r.objects.entries()) {
    // Pure groups (no surface of their own, nothing to say) only add noise.
    if (o.triangles === 0 && o.warnings.length === 0 && !o.skeleton) {
      groups++;
      continue;
    }
    const mats = [...Object.entries(o.materials).map(([k, v]) => `${k} ${v}`), ...(o.paints ?? []).map((p) => `${p} (paint)`)].join(", ");
    const extra = [
      o.pieces > 1 ? `${o.pieces} pieces` : "",
      o.hollowSpaces ? `${o.hollowSpaces} hollow` : "",
      o.openEdges ? `${o.openEdges} open edges` : "",
      o.lods?.length ? `lods ${o.lods.join("/")} tris` : "",
      o.lodsDropped ? `${o.lodsDropped} lod level${o.lodsDropped > 1 ? "s" : ""} left out (already simple)` : "",
      o.collision ? `collision ${o.collision.shape} (fills ${Math.round(o.collision.fill * 100)}%)` : "",
      o.sameMeshAs ? `same mesh as ${o.sameMeshAs} in the file` : "",
      o.ownPicturesInFile ? `own pictures in the file: ${o.ownPicturesInFile}` : "",
    ]
      .filter(Boolean)
      .join(", ");
    lines.push(
      `- ${o.path}: ${o.triangles} tris, size ${o.worldBounds ? f(o.worldBounds.size) : "empty"} at ${o.worldBounds ? f(o.worldBounds.center) : "-"}, voxel ${o.voxelSize}` +
        (mats ? `; materials: ${mats}` : "") +
        (extra ? `; ${extra}` : ""),
    );
    if (o.layers?.length) {
      const pct = (c: number) => (c < 0.01 ? "<1%" : `${Math.round(c * 100)}%`);
      // One line per material: what covers how much, then what is not on it.
      const byMat = new Map<string, typeof o.layers>();
      for (const l of o.layers) byMat.set(l.material, [...(byMat.get(l.material) ?? []), l]);
      for (const [mat, ls] of byMat) {
        const on = ls.filter((l) => l.covers > 0).map((l) => `${l.layer} ${pct(l.covers)}`);
        for (const l of ls.filter((l) => l.covers <= 0)) missing.set(l.layer, [...(missing.get(l.layer) ?? []), `${o.path} (${mat})`]);
        const spots = ls[0]?.spots ?? 0;
        lines.push(`    layers on ${mat} (${spots} spot${spots === 1 ? "" : "s"}): ${on.join(", ") || "none show"}`);
      }
    }
    if (o.skeleton) lines.push(`    skeleton: ${o.skeleton.bones.length} bones, poses: ${o.skeleton.poses.join(", ") || "none"}`);
    o.warnings.forEach((w, wi) => {
      if (!shared.has(`${oi}:${wi}`)) lines.push(`    warning: ${w}`);
    });
  }
  if (r.repeated?.length) {
    lines.push("the same warning on several objects:");
    for (const g of r.repeated) lines.push(`- warning ${g.says}`);
  }
  if (r.piecesOnOthers?.length) {
    const n = r.piecesOnOthers.length;
    const shown = r.piecesOnOthers.slice(0, 8).join(", ") + (n > 8 ? ` and ${n - 8} more` : "");
    lines.push(`note: ${n} object${n > 1 ? "s are" : " is"} made of separate pieces that each touch another object (${shown}): fine for fittings like rivets, rails and lamps`);
  }
  if (missing.size) {
    lines.push("layers not on any sampled spot (nowhere there, or only on tiny areas):");
    for (const [layer, where] of missing) {
      const shown = where.slice(0, 6).join(", ") + (where.length > 6 ? ` and ${where.length - 6} more` : "");
      lines.push(`- ${layer}: ${shown}`);
    }
    lines.push("(layer numbers come from a few sampled spots: rough when there are few. See one layer with render --layer <name>)");
  }
  if (groups) lines.push(`(${groups} group${groups > 1 ? "s" : ""} with no surface of their own not shown)`);
  return lines.join("\n");
}

/**
 * The native engine, when there is one: many times faster than the WebAssembly
 * build, which runs on one thread. Used when CODETO3D_NATIVE names the binary, or
 * in a source checkout where `cargo build --release -p codeto3d-cli` made one at
 * least as new as the WebAssembly build. CODETO3D_NATIVE=0 turns it off.
 */
function nativeEngine(): string | undefined {
  const env = process.env.CODETO3D_NATIVE;
  if (env === "0") return undefined;
  if (env) return env;
  const exe = new URL(`../../../target/release/codeto3d${process.platform === "win32" ? ".exe" : ""}`, import.meta.url);
  const wasm = new URL("../wasm/codeto3d_wasm_bg.wasm", import.meta.url);
  try {
    if (statSync(exe).mtimeMs >= statSync(wasm).mtimeMs) return fileURLToPath(exe);
    // Many times slower: say so, or a long wait looks like a slow model.
    process.stderr.write("note: the native engine is older than the WebAssembly build, using the slower WebAssembly one (rebuild with cargo build --release, or set CODETO3D_NATIVE)\n");
    return undefined;
  } catch {
    return undefined;
  }
}

/** Whether the scene bakes its surfaces into pictures (as the engine decides it). */
function texturesOn(ir: SceneIR): boolean {
  const t = (ir as { settings?: { textures?: unknown } }).settings?.textures;
  if (t === false) return false;
  if (t) return true;
  return /"(pattern|wear|dirt|layers|images)":/.test(JSON.stringify(ir));
}

/** "x,y,z" as numbers. */
function vec3(text: string, flag: string): [number, number, number] {
  const v = text.split(",").map((x) => Number(x.trim()));
  if (v.length !== 3 || v.some((x) => !Number.isFinite(x))) usage(`--${flag} must be three numbers like 0,1.5,0, got ${text}`);
  return v as [number, number, number];
}

/** A positive length in meters. */
function meters(text: string | undefined, flag: string): number | undefined {
  if (text === undefined) return undefined;
  const v = Number(text);
  if (!Number.isFinite(v) || v < 0) usage(`--${flag} must be a length in meters (0 or more), got ${text}`);
  return v;
}

/** The questions the query flags ask, in the order: between, ray, closest, slide, then --q. */
function queriesFrom(flags: Record<string, string>): Query[] {
  const qs: Query[] = [];
  const tolerance = meters(flags.tolerance, "tolerance");
  const withTol = <T extends object>(q: T): T => (tolerance === undefined ? q : { ...q, tolerance });
  const names = (text: string) => text.split(",").map((x) => x.trim()).filter(Boolean);
  if (flags.between !== undefined) {
    const pair = names(flags.between);
    if (pair.length !== 2) usage(`--between needs two names, like --between table,chair`);
    qs.push(withTol({ between: pair as [string, string] }));
  }
  if (flags.ray !== undefined) {
    const parts = flags.ray.split(":");
    if (parts.length !== 2) usage(`--ray needs a start and a direction, like --ray 0,2,0:0,-1,0`);
    qs.push(withTol({ ray: { from: vec3(parts[0]!, "ray"), dir: vec3(parts[1]!, "ray"), ...(flags.only ? { only: names(flags.only) } : {}) } }));
  } else if (flags.only !== undefined) usage("--only goes with --ray");
  if (flags.closest !== undefined) {
    if (flags.point === undefined) usage("--closest needs --point x,y,z");
    qs.push(withTol({ closest: { to: flags.closest, point: vec3(flags.point, "point") } }));
  } else if (flags.point !== undefined) usage("--point goes with --closest");
  if (flags.slide !== undefined) {
    if (flags.onto === undefined) usage("--slide needs --onto: what it slides onto");
    qs.push(withTol({ slide: { move: flags.slide, onto: flags.onto, ...(flags.dir ? { dir: vec3(flags.dir, "dir") } : {}) } }));
  } else if (flags.onto !== undefined || flags.dir !== undefined) usage("--onto and --dir go with --slide");
  if (flags.q !== undefined) {
    let v: unknown;
    try {
      v = JSON.parse(flags.q);
    } catch (e) {
      usage(`--q is not valid JSON: ${(e as Error).message}`);
    }
    // --tolerance applies to every question that does not set its own.
    const given = (Array.isArray(v) ? v : [v]) as Query[];
    qs.push(...given.map((q) => (q && typeof q === "object" && !("tolerance" in q) ? withTol(q) : q)));
  }
  if (!qs.length) usage("query needs a question: --between, --ray, --closest, --slide or --q");
  return qs;
}

/** Prints a check report or query answers, as sentences or JSON. */
function printSpatial(cmd: string, result: CheckReport | Answer[], json: boolean, only?: string) {
  if (json) console.log(JSON.stringify(result, null, 2));
  else if (cmd === "check") for (const l of checkSummary(result as CheckReport, only)) console.log(l);
  else for (const a of result as Answer[]) console.log(a.says);
}

/** Runs a command on the native engine, passing the scene IR on stdin. */
async function runNative(exe: string, cmd: string, input: string, ir: SceneIR, flags: Record<string, string>, size: number | undefined, picture?: string) {
  const args = [cmd, "-"];
  if (cmd === "build") args.push("-o", outPath(input, flags.out, ".glb"));
  if (cmd === "inspect" && flags.object) args.push("--object", flags.object);
  if (cmd === "render") args.push("-o", outPath(input, flags.out, ".png"));
  if (cmd === "compare") {
    args.push(picture!, "-o", outPath(input, flags.out, compareExt(picture!)));
    if (flags.view) args.push(`--view=${flags.view}`);
    if (size !== undefined) args.push("--size", String(size));
    if (flags.source) args.push("--source", flags.source);
    if (flags.object) args.push("--object", flags.object);
  }
  if (flags.pose !== undefined) args.push("--pose", flags.pose);
  if (cmd === "build" && flags.quads !== undefined) args.push("--quads");
  if (cmd === "check") {
    args.push("--json");
    if (flags.tolerance !== undefined) args.push("--tolerance", String(meters(flags.tolerance, "tolerance")));
    if (flags.near !== undefined) args.push("--near", String(meters(flags.near, "near")));
  }
  if (cmd === "query") args.push("--json", "--q", JSON.stringify(queriesFrom(flags)));
  if (cmd === "guides") {
    args.push("-o", guidesDir(input, flags.out));
    if (size !== undefined) args.push("--size", String(size));
    if (flags.views) args.push(`--views=${flags.views}`);
  }
  if (cmd === "render") {
    if (size !== undefined) args.push("--size", String(size));
    if (flags.views) args.push(`--views=${flags.views}`);
    if (flags.source) args.push("--source", flags.source);
    if (flags.bones !== undefined) args.push("--bones");
    if (flags.object) args.push("--object", flags.object);
    // Joined with "=": a spot left of the middle starts with "-" (-0.99,0.27,0.5,0.015).
    if (flags.part !== undefined) args.push(`--part=${flags.part}`);
    if (flags.layer) args.push("--layer", flags.layer);
    if (flags.clip !== undefined) args.push("--clip");
  }
  // The scene goes in on stdin, ended by a 0 byte, and stdin then stays open:
  // the engine stops when it closes, so stopping this command (a time limit,
  // Ctrl+C, a closed terminal) never leaves the engine running on its own.
  const piped = cmd === "inspect" || cmd === "check" || cmd === "query";
  const child = spawn(exe, args, {
    stdio: ["pipe", piped ? "pipe" : "inherit", "pipe"],
    env: { ...process.env, CODETO3D_WATCH_PARENT: "1" },
  });
  const out: Buffer[] = [];
  const err: Buffer[] = [];
  child.stdout?.on("data", (b: Buffer) => out.push(b));
  // Shown as it comes (step times, notes), and kept for the crash hint.
  child.stderr!.on("data", (b: Buffer) => {
    err.push(b);
    process.stderr.write(b);
  });
  child.stdin!.on("error", () => {});
  child.stdin!.write(JSON.stringify(ir));
  child.stdin!.write(Buffer.from([0]));
  const r = await new Promise<{ status: number | null; signal: NodeJS.Signals | null; error?: Error }>((done) => {
    child.on("error", (error) => done({ status: null, signal: null, error }));
    child.on("close", (status, signal) => done({ status, signal }));
  });
  child.stdin!.destroy();
  if (r.error) throw new Error(`native engine ${exe}: ${r.error.message} (set CODETO3D_NATIVE=0 to use the built-in one)`);
  const stderr = Buffer.concat(err).toString("utf8");
  const stdout = Buffer.concat(out).toString("utf8");
  if (r.status !== 0) {
    if (r.signal) {
      process.stderr.write(`error: the engine was stopped (${r.signal})
`);
      process.exit(1);
    }
    const hint = crashHint(stderr, r.status);
    if (hint) process.stderr.write(`error: ${hint}\n`);
    process.exit(r.status ?? 1);
  }
  if (cmd === "inspect") {
    const report = JSON.parse(stdout) as Report;
    console.log(flags.summary !== undefined ? summary(report) : JSON.stringify(report, null, 2));
  }
  if (cmd === "check" || cmd === "query") printSpatial(cmd, JSON.parse(stdout) as CheckReport | Answer[], flags.json !== undefined, flags.only);
}

/** Draws a .glb file as it is, on the native engine when there is one. */
function renderGlbFile(input: string, flags: Record<string, string>, size: number | undefined) {
  for (const k of ["pose", "bones", "layer", "clip"]) {
    if (flags[k] !== undefined) usage(`a .glb file is drawn as it is: --${k} needs the model (.ts or .json)`);
  }
  const t0 = performance.now();
  const out = flags.out || input.replace(/\.glb$/i, "") + ".png";
  const native = nativeEngine();
  if (native) {
    const args = ["render", input, "-o", out];
    if (size !== undefined) args.push("--size", String(size));
    if (flags.views) args.push(`--views=${flags.views}`);
    if (flags.source) args.push("--source", flags.source);
    if (flags.object) args.push("--object", flags.object);
    if (flags.part !== undefined) args.push(`--part=${flags.part}`);
    const r = spawnSync(native, args, { stdio: ["ignore", "inherit", "pipe"], encoding: "utf8" });
    if (r.error) throw new Error(`native engine ${native}: ${r.error.message} (set CODETO3D_NATIVE=0 to use the built-in one)`);
    if (r.stderr) process.stderr.write(r.stderr);
    if (r.status !== 0) process.exit(r.status ?? 1);
    return;
  }
  const views = flags.views ? (flags.views.split(",") as View[]) : undefined;
  const source = flags.source as "glb" | "mesh" | "wireframe" | undefined;
  writeFileSync(out, renderGlbFilePng(readFileSync(input), { size, views, source, object: flags.object, part: flags.part }));
  console.error(`wrote ${out} in ${(performance.now() - t0).toFixed(0)} ms`);
}

/** A plain reason for an engine crash that printed little or nothing useful. */
function crashHint(stderr: string, status: number | null): string | undefined {
  if (/memory allocation of \d+ bytes failed|out of memory|os error 1455/i.test(stderr))
    return "the computer ran out of memory. Close other programs (or wait for other renders to finish) and run again; a coarser voxelSize also needs less";
  if (/os error 112|no space left on device|not enough space on the disk/i.test(stderr))
    return "the disk is full. Free some space and run again";
  // 128 + the signal: 130 Ctrl+C, 137 killed, 143 asked to stop (a time limit).
  if (status === 130 || status === 137 || status === 143) return `the engine was stopped from outside (exit ${status}: Ctrl+C, a time limit, or a kill), not by a fault of its own`;
  if (!/error/i.test(stderr))
    return `the engine stopped without a message (exit ${status ?? "signal"}). This often means the computer ran out of memory or disk space; run again, or with RUST_BACKTRACE=1 for details`;
  return undefined;
}

async function main() {
  const { pos, flags } = parseArgs(process.argv.slice(2));
  const [cmd, input, picture] = pos;
  if (!cmd || cmd === "help" || flags.help !== undefined) {
    console.log(HELP);
    process.exit(0);
  }
  if (cmd === "docs" || cmd === "cheatsheet") {
    if (Object.keys(flags).length) usage(`${cmd} takes no options`);
    if (pos.length > 2) usage(`${cmd} takes one topic, got "${pos.slice(1).join(" ")}"`);
    const { guide } = await import("./guide.js");
    const g = guide(input);
    if ("error" in g) usage(g.error);
    process.stdout.write(g.text);
    return;
  }
  const allowed = FLAGS[cmd];
  if (!allowed) usage(`unknown command "${cmd}"`);
  if (!input) usage(`${cmd} needs a model file`);
  if (cmd === "compare" && !picture) usage("compare needs a model file and a picture (PNG or JPEG)");
  const most = cmd === "compare" ? 3 : 2;
  if (pos.length > most) usage(`unexpected argument "${pos[most]}"`);
  if (picture && !existsSync(picture)) usage(`file not found: ${picture}`);
  for (const k of Object.keys(flags)) {
    if (!allowed.includes(k)) usage(`${cmd} does not take --${k}`);
  }
  if (!existsSync(input)) usage(`file not found: ${input}`);
  let size: number | undefined;
  if (flags.size !== undefined) {
    size = Number(flags.size);
    if (!Number.isInteger(size) || size < 32 || size > 4096) usage(`--size must be a whole number from 32 to 4096, got ${flags.size}`);
  }
  if (cmd === "render" && /\.glb$/i.test(input)) {
    renderGlbFile(input, flags, size);
    return;
  }
  if (/\.glb$/i.test(input)) usage(`${cmd} needs the model (.ts or .json); only render takes a .glb file`);
  if (cmd === "query") queriesFrom(flags);
  if (cmd === "check") {
    meters(flags.tolerance, "tolerance");
    meters(flags.near, "near");
    if (flags.only !== undefined) {
      try {
        checkSummary({ summary: [], sections: [] } as unknown as CheckReport, flags.only);
      } catch (e) {
        usage((e as Error).message);
      }
    }
  }
  if (cmd === "view") {
    const port = flags.port === undefined ? undefined : Number(flags.port);
    if (port !== undefined && (!Number.isInteger(port) || port < 1 || port > 65535)) usage(`--port must be a whole number from 1 to 65535, got ${flags.port}`);
    const { view } = await import("./view.js");
    await view(input, { port, open: flags["no-open"] === undefined });
    return;
  }
  const t0 = performance.now();
  const ir = await load(input);
  const ms = () => `${(performance.now() - t0).toFixed(0)} ms`;
  const native = nativeEngine();
  // (The mesh source draws the file itself when textures are on, except with
  // --bones or a posed zoom to a part.)
  const meshAsIs = flags.source === "mesh" && (flags.bones !== undefined || (flags.pose !== undefined && flags.part !== undefined && !flags.part.includes(",")));
  if (cmd === "render" && (meshAsIs || flags.source === "wireframe") && texturesOn(ir)) {
    console.error(`note: textures are on, so paint, patterns and layers live in the baked pictures, which --source ${flags.source} does not draw; --source glb does`);
  }
  if (native && cmd !== "ir") {
    await runNative(native, cmd, input, ir, flags, size, picture);
    return;
  }
  switch (cmd) {
    case "build": {
      const out = outPath(input, flags.out, ".glb");
      if (/\.obj$/i.test(out)) {
        if (flags.pose) usage("--pose is not supported for .obj files (build a .glb)");
        const mtlPath = out.replace(/\.obj$/i, ".mtl");
        const r = buildObj(ir, basename(mtlPath), { quads: flags.quads !== undefined });
        writeFileSync(out, r.obj);
        writeFileSync(mtlPath, r.mtl);
        console.error(
          `wrote ${out} (${(r.obj.length / 1024).toFixed(0)} KB, ${r.quads} quads + ${r.triangles} triangles, ` +
            `${(r.quadArea * 100).toFixed(0)}% of the surface in quads, ${(r.valence4 * 100).toFixed(0)}% of points with 4 edges, ` +
            `corners ${r.cornerMedian.toFixed(0)} deg off square (half), ${r.cornerWorst.toFixed(0)} deg (worst)) in ${ms()}`,
        );
        if (r.fallbacks > 0) console.error(`note: ${r.fallbacks} object(s) could not be remeshed cleanly and were paired instead`);
        break;
      }
      if (flags.quads !== undefined) usage("--quads is for .obj files (glTF holds only triangles): use -o model.obj");
      const glb = buildGlb(ir, { pose: flags.pose });
      writeFileSync(out, glb);
      console.error(`wrote ${out} (${(glb.length / 1024).toFixed(0)} KB) in ${ms()}`);
      break;
    }
    case "render": {
      const out = outPath(input, flags.out, ".png");
      const views = flags.views ? (flags.views.split(",") as View[]) : undefined;
      const source = flags.source as "field" | "mesh" | "wireframe" | "weights" | "glb" | undefined;
      writeFileSync(out, renderPng(ir, { size, views, source, pose: flags.pose, bones: flags.bones !== undefined, object: flags.object, part: flags.part, layer: flags.layer, clip: flags.clip !== undefined }));
      console.error(`wrote ${out} in ${ms()}`);
      break;
    }
    case "compare": {
      const out = outPath(input, flags.out, compareExt(picture!));
      const source = flags.source as "field" | "mesh" | undefined;
      const c = comparePng(ir, readFileSync(picture!), { view: flags.view, size, source, pose: flags.pose, object: flags.object });
      writeFileSync(out, c.png);
      if (c.tried.length) console.log(`views tried, best first: ${c.tried.map((t) => `${t.view} ${(t.outlineMatch * 100).toFixed(0)}%`).join(", ")}`);
      console.log(`view: ${c.view}`);
      console.log(`outline match: ${(c.outlineMatch * 100).toFixed(0)}%`);
      for (const n of c.notes) console.log(`- ${n}`);
      if (c.lookMatch !== null) {
        console.log(`look match: ${(c.lookMatch * 100).toFixed(0)}%`);
        for (const n of c.lookNotes) console.log(`- ${n}`);
      }
      console.error(`wrote ${out} in ${ms()}`);
      break;
    }
    case "guides": {
      const dir = guidesDir(input, flags.out);
      const views = flags.views ? (flags.views.split(",") as View[]) : undefined;
      const files = guides(ir, { views, size });
      mkdirSync(dir, { recursive: true });
      for (const [name, bytes] of files) writeFileSync(`${dir}/${name}`, bytes);
      console.error(`wrote ${files.size} files to ${dir} in ${ms()}`);
      break;
    }
    case "inspect": {
      if (flags.object) usage("inspect --object needs the native engine (target/release/codeto3d.exe)");
      const report = inspect(ir);
      console.log(flags.summary !== undefined ? summary(report) : JSON.stringify(report, null, 2));
      break;
    }
    case "check":
      if (flags.pose) usage("check --pose needs the native engine (target/release/codeto3d.exe); without it, check uses the scene's own pose");
      printSpatial(cmd, check(ir, { tolerance: meters(flags.tolerance, "tolerance"), near: meters(flags.near, "near") }), flags.json !== undefined, flags.only);
      break;
    case "query":
      printSpatial(cmd, query(ir, queriesFrom(flags)), flags.json !== undefined);
      break;
    case "ir":
      console.log(JSON.stringify(ir, null, 2));
      break;
  }
}

const [major = 0, minor = 0] = process.versions.node.split(".").map(Number);
if (major < 22 || (major === 22 && minor < 18)) {
  console.error(`error: codeto3d needs Node 22.18 or newer (it runs .ts model files directly); this is Node ${process.versions.node}`);
  process.exit(1);
}

/**
 * Where in the user's own files an error came from: the stack frames outside this
 * package and outside Node itself, as "file:line:column", innermost first.
 */
function userFrames(e: unknown): string[] {
  if (!(e instanceof Error) || !e.stack) return [];
  const pkg = new URL("../", import.meta.url).href;
  const out: string[] = [];
  // A syntax error starts its stack with "file:///x.ts:LINE", then that line of code.
  const head = /^(file:\/\/\S+):(\d+)\r?\n(.*)/.exec(e.stack);
  if (head && !head[1]!.startsWith(pkg)) {
    let file = head[1]!;
    try {
      file = relative(process.cwd(), fileURLToPath(file)) || file;
    } catch {
      /* keep the URL */
    }
    out.push(`${file}:${head[2]}` + (head[3]!.trim() ? `\n      ${head[3]!.trim()}` : ""));
  }
  for (const m of e.stack.matchAll(/(file:\/\/[^\s()]+):(\d+):(\d+)/g)) {
    const [, url, line, col] = m as unknown as [string, string, string, string];
    if (url.startsWith(pkg)) continue;
    let file = url;
    try {
      file = relative(process.cwd(), fileURLToPath(url)) || url;
    } catch {
      /* keep the URL */
    }
    const at = `${file}:${line}:${col}`;
    if (!out.includes(at)) out.push(at);
  }
  return out;
}

Error.stackTraceLimit = 50;
// Errors outside the main work (a stream write after the engine stopped, a full
// disk) would print only Node's own stack: say plainly what happened.
process.on("uncaughtException", (e: unknown) => {
  const code = (e as { code?: string })?.code;
  const msg = e instanceof Error ? e.message : String(e);
  if (code === "ENOSPC" || /no space left|not enough space|os error 112/i.test(msg)) console.error("error: the disk is full. Free some space and run again");
  else if (code === "EPIPE" || code === "ECONNRESET") console.error(`error: the engine stopped early (${code}); look above for its message, or run again`);
  else console.error(`error: ${msg}`);
  process.exit(1);
});
main().catch((e: unknown) => {
  const code = (e as { code?: string })?.code;
  if (code === "ENOSPC") {
    console.error("error: the disk is full. Free some space and run again");
    process.exit(1);
  }
  console.error(`error: ${e instanceof Error ? e.message : String(e)}`);
  const at = userFrames(e).slice(0, 3);
  if (at.length) console.error(at.map((a) => `  at ${a}`).join("\n"));
  process.exit(1);
});
