#!/usr/bin/env node
// Real-model test set: builds every model in models/, and records what a user would care
// about: how long it takes, how many triangles, how big the file is, the warnings, and a
// picture of the exported file. Writes a report you can open in a browser, and compares
// the numbers against baseline.json.
//
//   node benchmarks/real-models/run.mjs                 run everything
//   node benchmarks/real-models/run.mjs --only phone,cake
//   node benchmarks/real-models/run.mjs --save-baseline  also store these numbers as the new baseline
//   node benchmarks/real-models/run.mjs --engine ../codeto3d   use another checkout's engine
//
// The engine is the checkout given by --engine (default: the one this file lives in). It
// must be built (npm run build, and cargo build --release -p codeto3d-cli for speed).
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const flag = (name) => {
  const i = args.indexOf(`--${name}`);
  return i < 0 ? undefined : args[i + 1];
};
const has = (name) => args.includes(`--${name}`);

const engineRoot = resolve(flag("engine") ?? join(here, "..", ".."));
const cli = join(engineRoot, "packages", "codeto3d", "bin", "codeto3d.js");
if (!existsSync(join(engineRoot, "packages", "codeto3d", "dist", "cli.js"))) {
  console.error(`The engine at ${engineRoot} is not built. Run "npm run build" there, or pass --engine <checkout>.`);
  process.exit(1);
}
const size = flag("size") ?? "384";
const only = flag("only")?.split(",").map((s) => s.trim());

// The scoreboard (inspect with CODETO3D_QUALITY): the export mesh sampled against the
// true shape. Lower is better for all of them.
const QUALITY = [
  // [key, label, unit, how much worse is a real change]
  ["offBad", "off the shape", "% of surface", (now, then) => now > then + Math.max(0.2, then * 0.25)],
  ["offMax", "worst spot off", "x tolerance", (now, then) => now > then * 1.25 + 0.2],
  ["lightMean", "light off, average", "°", (now, then) => now > then * 1.1 + 0.05],
  ["light99", "light off, worst 1%", "°", (now, then) => now > then + 1],
  ["lightBad", "light off by 10°+", "% of surface", (now, then) => now > then + Math.max(0.2, then * 0.25)],
  ["colorWrong", "wrong color", "% of surface", (now, then) => now > then + Math.max(0.2, then * 0.25)],
  ["materialWrong", "wrong material", "% of surface", (now, then) => now > then + Math.max(0.1, then * 0.25)],
];
const modelsDir = join(here, "models");
const models = readdirSync(modelsDir)
  .filter((f) => f.endsWith(".ts"))
  .map((f) => basename(f, ".ts"))
  .filter((m) => !only || only.includes(m))
  .sort();
if (models.length === 0) {
  console.error("No models matched.");
  process.exit(1);
}

const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
const outDir = join(here, "out", stamp);
mkdirSync(outDir, { recursive: true });

// Every command builds from scratch (CODETO3D_NO_CACHE): the times are what a
// first build costs, not a build of a model kept from the last command.
function run(cmdArgs, env = {}) {
  const t0 = performance.now();
  const r = spawnSync(process.execPath, [cli, ...cmdArgs], { encoding: "utf8", maxBuffer: 1 << 28, env: { ...process.env, CODETO3D_NO_CACHE: "1", ...env } });
  const seconds = (performance.now() - t0) / 1000;
  const fallback = /WebAssembly/i.test(r.stderr ?? "");
  return { ok: r.status === 0, seconds, stdout: r.stdout ?? "", stderr: r.stderr ?? "", fallback };
}

const shortErr = (r) => (r.stderr || r.stdout).trim().split("\n").slice(-6).join("\n");

const results = [];
for (const name of models) {
  const file = join(modelsDir, `${name}.ts`);
  const glb = join(outDir, `${name}.glb`);
  const png = join(outDir, `${name}.png`);
  process.stdout.write(`${name.padEnd(16)} `);
  const res = { name, ok: true, errors: [] };

  // 1. Inspect: triangles, pieces, holes and warnings (meshes the model once), and the
  // scoreboard: how close the mesh looks to the true shape (see QUALITY below).
  const ins = run(["inspect", file], { CODETO3D_QUALITY: "1" });
  res.inspectSeconds = round(ins.seconds, 1);
  if (ins.fallback) res.errors.push("used the slow WebAssembly engine (the native one was missing or out of date)");
  if (ins.ok) {
    try {
      const report = JSON.parse(ins.stdout.replace(/^ï»¿/, ""));
      writeFileSync(join(outDir, `${name}.inspect.json`), JSON.stringify(report, null, 2));
      res.objects = report.objects.length;
      res.triangles = report.triangles;
      res.pieces = sum(report.objects, (o) => o.pieces);
      res.openEdges = sum(report.objects, (o) => o.openEdges);
      res.nonManifoldEdges = sum(report.objects, (o) => o.nonManifoldEdges);
      res.warnings = report.objects.flatMap((o) => o.warnings.map((w) => `${o.path}: ${w}`));
      res.size = report.sceneBounds?.size?.map((v) => round(v, 3));
      res.quality = report.quality;
    } catch (e) {
      res.ok = false;
      res.errors.push(`inspect gave no readable report: ${e.message}`);
    }
  } else {
    res.ok = false;
    res.errors.push(`inspect failed:\n${shortErr(ins)}`);
  }

  // 2. Build the .glb a game would load. This time is the main speed number.
  const b = run(["build", file, "-o", glb]);
  res.buildSeconds = round(b.seconds, 1);
  if (b.ok && existsSync(glb)) res.glbKB = Math.round(statSync(glb).size / 1024);
  else {
    res.ok = false;
    res.errors.push(`build failed:\n${shortErr(b)}`);
  }

  // 3. A picture of the exported file itself (baked textures included).
  if (res.glbKB !== undefined) {
    const r = run(["render", file, "--source", "glb", "--size", size, "-o", png]);
    res.renderSeconds = round(r.seconds, 1);
    if (r.ok && existsSync(png)) res.picture = basename(png);
    else res.errors.push(`render failed:\n${shortErr(r)}`);
  }

  results.push(res);
  console.log(
    res.ok
      ? `${String(res.buildSeconds).padStart(6)} s  ${String(res.triangles).padStart(8)} tris  ${String(res.glbKB).padStart(6)} KB  ${res.warnings.length} warnings  ${scoreLine(res.quality)}`
      : `FAILED: ${res.errors[0].split("\n")[0]}`,
  );
}

// Compare with the baseline.
const baselinePath = join(here, "baseline.json");
const baseline = existsSync(baselinePath) ? JSON.parse(readFileSync(baselinePath, "utf8")) : null;
const base = Object.fromEntries((baseline?.results ?? []).map((r) => [r.name, r]));

const commit = spawnSync("git", ["-C", engineRoot, "log", "-1", "--format=%h %s"], { encoding: "utf8" }).stdout.trim();
const summary = {
  when: new Date().toISOString(),
  engine: relative(process.cwd(), engineRoot) || ".",
  commit,
  totals: totalsOf(results),
  results,
};

function totalsOf(list) {
  return {
    models: list.length,
    failed: list.filter((r) => !r.ok).length,
    buildSeconds: round(sum(list, (r) => r.buildSeconds ?? 0), 1),
    triangles: sum(list, (r) => r.triangles ?? 0),
    glbKB: sum(list, (r) => r.glbKB ?? 0),
    warnings: sum(list, (r) => r.warnings?.length ?? 0),
  };
}
writeFileSync(join(outDir, "results.json"), JSON.stringify(summary, null, 2));
writeFileSync(join(outDir, "report.html"), reportHtml(summary, base, baseline));

console.log("");
console.log(
  `${summary.totals.models} models, ${summary.totals.failed} failed, ${summary.totals.buildSeconds} s building, ` +
    `${summary.totals.triangles} triangles, ${summary.totals.glbKB} KB, ${summary.totals.warnings} warnings`,
);
if (baseline) {
  const t = baseline.totals;
  console.log(
    `baseline (${baseline.commit.split(" ")[0]}): ${t.buildSeconds} s, ${t.triangles} triangles, ${t.glbKB} KB, ${t.warnings} warnings`,
  );
  for (const r of results) {
    const o = base[r.name];
    if (!o) continue;
    const notes = [];
    if (r.ok !== o.ok) notes.push(r.ok ? "now builds" : "NOW FAILS");
    if (o.buildSeconds && r.buildSeconds && r.buildSeconds > o.buildSeconds * 1.3 + 1) notes.push(`slower ${o.buildSeconds} -> ${r.buildSeconds} s`);
    if (o.triangles && r.triangles && Math.abs(r.triangles - o.triangles) > o.triangles * 0.1)
      notes.push(`triangles ${o.triangles} -> ${r.triangles}`);
    if ((r.warnings?.length ?? 0) !== (o.warnings?.length ?? 0)) notes.push(`warnings ${o.warnings?.length ?? 0} -> ${r.warnings?.length ?? 0}`);
    notes.push(...qualityNotes(r.quality, o.quality));
    if (notes.length) console.log(`  ${r.name}: ${notes.join(", ")}`);
  }
}
console.log(`report: ${join(outDir, "report.html")}`);

if (has("save-baseline")) {
  // With --only, replace just those models and keep the rest of the old baseline.
  let saved = summary;
  if (only && baseline) {
    const fresh = Object.fromEntries(results.map((r) => [r.name, r]));
    const merged = baseline.results.map((r) => fresh[r.name] ?? r);
    for (const r of results) if (!base[r.name]) merged.push(r);
    merged.sort((a, b) => a.name.localeCompare(b.name));
    saved = { ...summary, results: merged, totals: totalsOf(merged) };
  }
  writeFileSync(baselinePath, JSON.stringify(saved, null, 2) + "\n");
  console.log(`saved as the new baseline: ${baselinePath}`);
}

function scoreLine(q) {
  if (!q) return "";
  const c = q.colorWrong === undefined ? "" : `  color ${q.colorWrong}%`;
  return `off ${q.offBad}%  light ${q.lightMean}°/${q.light99}°  material ${q.materialWrong}%${c}`;
}
function qualityNotes(now, then) {
  if (!now || !then) return [];
  return QUALITY.filter(([k, , , worse]) => now[k] !== undefined && then[k] !== undefined && worse(now[k], then[k])).map(
    ([k, label, unit]) => `WORSE ${label} ${then[k]} -> ${now[k]} ${unit}`,
  );
}

function sum(list, f) {
  return list.reduce((a, x) => a + (f(x) ?? 0), 0);
}
function round(v, d) {
  const k = 10 ** d;
  return Math.round(v * k) / k;
}
function esc(s) {
  return String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
}
function delta(now, then, unit, lowerIsBetter = true) {
  if (now === undefined) return "";
  if (then === undefined) return `${now}${unit}`;
  const change = then === 0 ? 0 : (now - then) / then;
  const cls = Math.abs(change) < 0.05 ? "same" : (change < 0) === lowerIsBetter ? "better" : "worse";
  const sign = change > 0 ? "+" : "";
  return `${now}${unit} <span class="${cls}">${cls === "same" ? "" : `${sign}${Math.round(change * 100)}%`}</span>`;
}

function reportHtml(s, base, baseline) {
  const cards = s.results
    .map((r) => {
      const o = base[r.name] ?? {};
      const warn = (r.warnings ?? []).map((w) => `<li>${esc(w)}</li>`).join("");
      const err = r.errors.map((e) => `<li class="err">${esc(e)}</li>`).join("");
      return `<article>
  <h2>${esc(r.name)} ${r.ok ? "" : '<span class="worse">failed</span>'}</h2>
  ${r.picture ? `<img src="${esc(r.picture)}" alt="${esc(r.name)}">` : '<div class="nopic">no picture</div>'}
  <table>
    <tr><td>build</td><td>${delta(r.buildSeconds, o.buildSeconds, " s")}</td></tr>
    <tr><td>triangles</td><td>${delta(r.triangles, o.triangles, "")}</td></tr>
    <tr><td>file</td><td>${delta(r.glbKB, o.glbKB, " KB")}</td></tr>
    <tr><td>objects / pieces</td><td>${r.objects ?? "?"} / ${r.pieces ?? "?"}</td></tr>
    <tr><td>holes / bad edges</td><td>${r.openEdges ?? "?"} / ${r.nonManifoldEdges ?? "?"}</td></tr>
    <tr><td>warnings</td><td>${delta(r.warnings?.length, o.warnings?.length, "")}</td></tr>
    ${QUALITY.filter(([k]) => r.quality?.[k] !== undefined)
      .map(([k, label, unit]) => `<tr><td>${esc(label)}</td><td>${delta(r.quality[k], o.quality?.[k], unit.startsWith("%") || unit === "°" ? unit.replace(" of surface", "") : ` ${unit}`)}</td></tr>`)
      .join("")}
  </table>
  ${warn || err ? `<details><summary>warnings and errors</summary><ul>${err}${warn}</ul></details>` : ""}
</article>`;
    })
    .join("\n");
  const t = s.totals;
  const bt = baseline?.totals;
  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Real Models Report</title>
<style>
:root { --bg:#f6f5f2; --card:#fff; --ink:#1d1d1f; --mute:#6b6b70; --line:#e3e1dc; --good:#1a7f37; --bad:#c62828; }
@media (prefers-color-scheme: dark) { :root { --bg:#151517; --card:#1f1f22; --ink:#ececef; --mute:#9a9aa2; --line:#333338; --good:#5ad17a; --bad:#ff6b6b; } }
body { margin:0; padding:24px 16px; background:var(--bg); color:var(--ink); font:14px/1.45 system-ui, sans-serif; }
header { max-width:1200px; margin:0 auto 20px; }
h1 { font-size:22px; margin:0 0 6px; }
.meta { color:var(--mute); }
main { max-width:1200px; margin:0 auto; display:grid; grid-template-columns:repeat(auto-fill, minmax(320px, 1fr)); gap:16px; }
article { background:var(--card); border:1px solid var(--line); border-radius:10px; padding:14px; min-width:0; }
h2 { font-size:16px; margin:0 0 10px; }
img { width:100%; height:auto; border-radius:6px; background:#888; }
.nopic { height:200px; display:grid; place-items:center; color:var(--mute); border:1px dashed var(--line); border-radius:6px; }
table { width:100%; border-collapse:collapse; margin-top:10px; }
td { padding:3px 0; border-bottom:1px solid var(--line); }
td:first-child { color:var(--mute); }
.better { color:var(--good); } .worse { color:var(--bad); } .same { color:var(--mute); }
details { margin-top:8px; } ul { padding-left:18px; margin:6px 0; overflow-wrap:anywhere; } .err { color:var(--bad); white-space:pre-wrap; }
</style></head><body>
<header>
<h1>Real models: ${t.models} models, ${t.failed} failed</h1>
<div class="meta">Engine ${esc(s.commit)} Â· ${esc(s.when)}</div>
<div class="meta">Total: ${t.buildSeconds} s building Â· ${t.triangles} triangles Â· ${t.glbKB} KB Â· ${t.warnings} warnings${
    bt ? ` (baseline ${esc(baseline.commit.split(" ")[0])}: ${bt.buildSeconds} s Â· ${bt.triangles} triangles Â· ${bt.glbKB} KB Â· ${bt.warnings} warnings)` : " (no baseline yet)"
  }</div>
</header>
<main>
${cards}
</main>
</body></html>
`;
}
