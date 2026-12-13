// Shows how models look outside codeto3d. For each model file it:
//   1. builds the .glb and checks it with the Khronos glTF validator,
//   2. renders our own preview (the exact shape, which is what the textures carry),
//   3. renders the .glb in three.js (headless Chrome, room lighting, neutral tone mapping),
//   4. renders the .glb in Blender (Cycles, a gray studio room, Khronos PBR Neutral),
// and writes index.html with the three pictures side by side.
//
//   node scripts/look-check/look.mjs model.ts [more.ts ...] [--out dir]
//        [--views iso,front,30:15,back:20] [--size 512]
//
// Every view is drawn by all three, from the same direction with a 35 degree lens
// (or the lens given as yaw:pitch:lens). Blender draws all views in one run.
// Pictures are named by model and view: <name>-iso-ours.png, <name>-30_15-three.png,
// <name>-front-blender.png.
//
// Chrome and Blender are found in the usual install folders; set CHROME or BLENDER
// to choose. A missing one is skipped with a note.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
import { validateBytes } from "gltf-validator";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../..");
const cli = join(root, "packages/codeto3d/bin/codeto3d.js");
const threeDir = resolve(dirname(createRequire(import.meta.url).resolve("three")), "..");

const USAGE = "usage: node scripts/look-check/look.mjs <model.ts> [...] [--out dir] [--views iso,front,30:15] [--size 512]";
const args = process.argv.slice(2);
let out = "out/look";
let viewList = "iso";
let size = 512;
const files = [];
for (let i = 0; i < args.length; i++) {
  if (args[i] === "--help" || args[i] === "-h") {
    console.log(USAGE);
    process.exit(0);
  } else if (args[i] === "--out") out = args[++i];
  else if (args[i] === "--views" || args[i] === "--view") viewList = args[++i];
  else if (args[i] === "--size") size = Number(args[++i]);
  else if (args[i].startsWith("--")) {
    console.error(`unknown option ${args[i]}\n${USAGE}`);
    process.exit(2);
  } else files.push(args[i]);
}
if (!files.length) {
  console.error(USAGE);
  process.exit(2);
}
if (!(size >= 64 && size <= 2048)) {
  console.error("--size must be between 64 and 2048");
  process.exit(2);
}

// Views as yaw:pitch (degrees): yaw turns toward the model's left (+X), pitch
// looks down from above. Same meaning as codeto3d's own views.
const NAMED = { iso: [35.5, 23.6], front: [0, 0], back: [180, 0], right: [90, 0], left: [-90, 0], top: [0, 90], bottom: [0, -90] };
const views = viewList.split(",").map((v) => {
  const [a, b, c] = v.trim().split(":");
  let yp;
  if (a in NAMED) yp = [NAMED[a][0], b !== undefined ? Number(b) : NAMED[a][1]];
  else yp = [Number(a), Number(b ?? 0)];
  const fov = c === undefined ? 35 : Number(c);
  if (yp.some((x) => !Number.isFinite(x)) || !(fov >= 1 && fov <= 120)) {
    console.error(`bad view ${JSON.stringify(v)}: use a name (${Object.keys(NAMED).join(", ")}), yaw:pitch or yaw:pitch:lens (lens 1 to 120 degrees)`);
    process.exit(2);
  }
  return { yaw: yp[0], pitch: Math.max(-89.9, Math.min(89.9, yp[1])), fov, tag: "-" + v.trim().replace(/[^\w.-]+/g, "_") };
});
out = resolve(out);
mkdirSync(out, { recursive: true });

function find(env, candidates) {
  if (process.env[env]) return process.env[env];
  return candidates.find((c) => c && existsSync(c));
}
function blenderPath() {
  const d = "C:/Program Files/Blender Foundation";
  const win = existsSync(d)
    ? readdirSync(d).sort().reverse().map((v) => join(d, v, "blender.exe"))
    : [];
  return find("BLENDER", [...win, "/Applications/Blender.app/Contents/MacOS/Blender", "/usr/bin/blender", "/snap/bin/blender"]);
}
const chrome = find("CHROME", [
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
]);
const blender = blenderPath();
if (!chrome) console.log("note: Chrome not found, skipping three.js (set CHROME)");
if (!blender) console.log("note: Blender not found, skipping Blender (set BLENDER)");

// A tiny file server for the three.js page: /three/* from node_modules, /glb/* from out.
const types = { ".js": "text/javascript", ".html": "text/html", ".glb": "model/gltf-binary" };
// Pictures the page sends back, by name: the page posts only once everything is drawn.
const waiting = new Map();
const server = http.createServer((req, res) => {
  const url = decodeURIComponent(req.url.split("?")[0]);
  if (req.method === "POST" && url === "/shot") {
    const name = new URLSearchParams(req.url.split("?")[1]).get("out");
    const parts = [];
    req.on("data", (d) => parts.push(d));
    req.on("end", () => {
      res.writeHead(200);
      res.end();
      waiting.get(name)?.(Buffer.concat(parts));
    });
    return;
  }
  let file = null;
  if (url === "/look.html") file = join(here, "three_look.html");
  else if (url.startsWith("/three/") && !url.includes("..")) file = join(threeDir, url.slice(7));
  else if (url.startsWith("/glb/") && !url.includes("..")) file = join(out, url.slice(5));
  if (!file || !existsSync(file)) {
    res.writeHead(404);
    res.end();
    return;
  }
  res.writeHead(200, { "content-type": types[file.slice(file.lastIndexOf("."))] ?? "application/octet-stream" });
  res.end(readFileSync(file));
});
await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
const port = server.address().port;

// spawnSync would block the server above, so Chrome and Blender run through a promise.
function run(cmd, argv, opts = {}) {
  return new Promise((ok) => {
    const p = spawn(cmd, argv, { ...opts, stdio: ["ignore", "pipe", "pipe"] });
    let text = "";
    p.stdout.on("data", (d) => (text += d));
    p.stderr.on("data", (d) => (text += d));
    p.on("close", (code) => ok({ code, text }));
  });
}

// The end of a failed step's output, with a plain reason when the computer ran
// out of memory or disk space (the engine then stops with only a short note).
function why(text) {
  const t = String(text ?? "");
  const end = t.trim().split("\n").map((l) => l.trim()).filter(Boolean).slice(-3).join(" | ");
  if (/memory allocation of \d+ bytes failed|out of memory|os error 1455/i.test(t)) return `the computer ran out of memory (close other programs and run again): ${end}`;
  if (/os error 112|no space left on device|not enough space on the disk/i.test(t)) return `the disk is full (free some space and run again): ${end}`;
  return end || "no output";
}

const rows = [];
const missing = [];
const T0 = Date.now();
const step = (what) => process.env.LOOK_DEBUG && console.error(`${((Date.now() - T0) / 1000).toFixed(1)} s: ${what}`);
for (const file of files) {
  const name = basename(file).replace(/\.(ts|js|json)$/, "");
  const abs = resolve(file);
  const glb = join(out, `${name}.glb`);
  const row = { name, notes: [] };
  rows.push(row);

  const b = spawnSync(process.execPath, [cli, "build", basename(abs), "-o", glb], { cwd: dirname(abs), encoding: "utf8" });
  if (b.status !== 0) {
    row.notes.push("build failed: " + why((b.stderr || "") + (b.stdout || "")));
    console.log(`${name}: build failed`);
    continue;
  }
  step("built");
  const report = await validateBytes(new Uint8Array(readFileSync(glb)), { maxIssues: 20 });
  const iss = report.issues;
  row.notes.push(`glTF validator: ${iss.numErrors} errors, ${iss.numWarnings} warnings`);
  for (const m of iss.messages.filter((m) => m.severity <= 1)) row.notes.push(`  ${m.code} ${m.pointer ?? ""}: ${m.message}`);

  step("validated");
  // Pictures from an earlier run must not pass for this run's.
  for (const v of views) for (const k of ["ours", "three", "blender"]) rmSync(join(out, `${name}${v.tag}-${k}.png`), { force: true });
  // Blender loads the file once and draws every view, while the others run.
  const blenderDone = blender
    ? run(blender, [
        "-b", "--python-exit-code", "1", "-P", join(here, "blender_look.py"), "--", glb, join(out, `${name}-blender.json`), "CYCLES", String(size),
        ...views.flatMap((v) => [join(out, `${name}${v.tag}-blender.png`), String(v.yaw), String(v.pitch), String(v.fov)]),
      ])
    : null;
  for (const v of views) {
    const ours = join(out, `${name}${v.tag}-ours.png`);
    const r = spawnSync(process.execPath, [cli, "render", basename(abs), "-o", ours, "--views", `${v.yaw}:${v.pitch}:${v.fov}`, "--size", String(size)], { cwd: dirname(abs), encoding: "utf8" });
    step("ours");
    if (r.status !== 0 || !existsSync(ours)) row.notes.push("our preview failed: " + why((r.stderr || "") + (r.stdout || "")));

    if (chrome) {
      const pic = `${name}${v.tag}-three.png`;
      const t0 = Date.now();
      const got = new Promise((ok) => {
        waiting.set(pic, ok);
        // unref: a timer left waiting must not keep the script alive for minutes.
        setTimeout(() => ok(null), 180_000).unref();
      });
      const page = `http://127.0.0.1:${port}/look.html?f=${encodeURIComponent(name)}.glb&out=${encodeURIComponent(pic)}&size=${size}&yaw=${v.yaw}&pitch=${v.pitch}&fov=${v.fov}`;
      const p = spawn(chrome, [
        "--headless=new", "--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--hide-scrollbars",
        `--window-size=${size},${size}`, `--user-data-dir=${join(out, ".chrome")}`, page,
      ], { stdio: "ignore" });
      const shot = await got;
      step("three shot");
      waiting.delete(pic);
      p.kill();
      await new Promise((ok) => (p.exitCode !== null ? ok() : p.on("close", ok)));
      step("chrome closed");
      if (!shot) row.notes.push(`three.js: no picture after 180 s (${pic})`);
      else if (shot.subarray(0, 6).toString() === "error:") row.notes.push(`three.js failed: ${shot.toString().slice(7)}`);
      else {
        writeFileSync(join(out, pic), shot);
        if (Date.now() - t0 > 60_000) row.notes.push(`three.js took ${Math.round((Date.now() - t0) / 1000)} s (${pic})`);
      }
    }
  }
  if (blenderDone) {
    // Blender reports success even when the script fails, unless told otherwise.
    const r = await blenderDone;
    step("blender");
    for (const v of views) {
      if (r.code !== 0 || !existsSync(join(out, `${name}${v.tag}-blender.png`))) row.notes.push(`Blender wrote no picture for ${v.tag.slice(1)}: ` + why(r.text));
    }
  }
  for (const v of views) {
    for (const k of ["ours", ...(chrome ? ["three"] : []), ...(blender ? ["blender"] : [])]) {
      if (!existsSync(join(out, `${name}${v.tag}-${k}.png`))) missing.push(`${name}${v.tag}-${k}.png`);
    }
  }
  console.log(`${name}: ${row.notes[0]}`);
}
server.close();

const img = (n, k) => (existsSync(join(out, `${n}-${k}.png`)) ? `<img src="${n}-${k}.png">` : `<div class=miss>no ${k.replace(/.*-/, "")}</div>`);
const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;");
writeFileSync(
  join(out, "index.html"),
  `<!doctype html><meta charset=utf-8><title>Look check</title>
<style>body{font:14px system-ui;margin:16px;background:#fff}h2{margin:24px 0 6px}.row{display:grid;grid-template-columns:repeat(3,1fr);gap:8px}
img,.miss{width:100%;aspect-ratio:1;object-fit:contain;background:#e8eaec}.miss{display:grid;place-items:center;color:#888}
.lab{display:grid;grid-template-columns:repeat(3,1fr);gap:8px;color:#555}pre{margin:4px 0;color:#444}</style>
<h1>How the models look outside codeto3d</h1>
${rows.map((r) => `<h2>${esc(r.name)}</h2><div class=lab><span>our preview</span><span>three.js</span><span>Blender (Cycles)</span></div>
${views.map((v) => `<div class=row>${img(r.name + v.tag, "ours")}${img(r.name + v.tag, "three")}${img(r.name + v.tag, "blender")}</div>`).join("")}<pre>${esc(r.notes.join("\n"))}</pre>`).join("\n")}`,
);
console.log(`wrote ${join(out, "index.html")}`);
if (missing.length) {
  console.log(`warning: ${missing.length} picture(s) missing (see the notes in index.html): ${missing.join(", ")}`);
  process.exitCode = 1;
}
