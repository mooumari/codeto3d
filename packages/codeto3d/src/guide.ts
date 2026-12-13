// `codeto3d docs [topic]`: the cheatsheet, the quickstart, or one topic of the API
// reference in full. The reference is the README's API section, split at its bold
// headings ("**Paint:**", "**Objects** (...)"), so the details live in one place.
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** The first of these files that exists (the package's own copy, then a source checkout's). */
function findFile(...candidates: string[]): string | undefined {
  for (const c of candidates) {
    const p = fileURLToPath(new URL(c, import.meta.url));
    if (existsSync(p)) return readFileSync(p, "utf8");
  }
  return undefined;
}

interface Topic {
  /** The heading as written ("Ropes, chains and straps"). */
  title: string;
  /** Lowercase, words joined by "-" ("ropes-chains-and-straps"). */
  slug: string;
  body: string;
}

/** Extra names people (and agents) reach for, pointing at a heading's slug. */
export const ALIASES: Record<string, string> = {
  shapes: "primitives",
  animation: "clips",
  animations: "clips",
  rig: "rigging",
  bones: "rigging",
  skeleton: "rigging",
  poses: "rigging",
  place: "placing-things-by-what-they-touch",
  placing: "placing-things-by-what-they-touch",
  ontop: "placing-things-by-what-they-touch",
  drop: "placing-things-by-what-they-touch",
  check: "checking-where-things-are",
  scatter: "scattering-copies",
  rope: "ropes-chains-and-straps",
  ropes: "ropes-chains-and-straps",
  strap: "ropes-chains-and-straps",
  hair: "strands",
  fur: "strands",
  lod: "levels-of-detail",
  lods: "levels-of-detail",
  collision: "collision-shapes",
  warp: "soft-push-and-pull",
  sculpt: "soft-push-and-pull",
  mirror: "space-operations",
  repeat: "space-operations",
  bend: "space-operations",
  twist: "space-operations",
  extrude: "profiles",
  revolve: "profiles",
  curve: "profiles",
  tube: "paths",
  slice: "cut",
  round: "surface",
  shell: "surface",
  color: "surface",
  rotate: "transform",
  move: "transform",
  aim: "transform",
  union: "combine",
  subtract: "combine",
  blend: "combine",
  boolean: "combine",
  booleans: "combine",
  sticker: "stickers",
  decals: "stickers",
  logo: "stickers",
  image: "pictures",
  images: "pictures",
  material: "materials",
  pattern: "patterns",
  wear: "wear-and-dirt",
  dirt: "wear-and-dirt",
  lights: "scene-layers-and-lights",
  render: "previews",
  preview: "previews",
  export: "export-formats",
  glb: "export-formats",
  obj: "export-formats",
  triangles: "triangle-count",
  voxel: "objects",
  voxelsize: "objects",
  detail: "objects",
  settings: "scene",
};

function slugOf(title: string): string {
  return title
    .replace(/\(.*?\)/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
}

/** The API reference's topics, in README order. */
function topics(readme: string): Topic[] {
  const lines = readme.split("\n");
  const start = lines.findIndex((l) => /^## API\b/.test(l));
  if (start < 0) return [];
  const out: Topic[] = [];
  let cur: Topic | undefined;
  for (const line of lines.slice(start + 1)) {
    if (/^## /.test(line)) break;
    // "**Paint:** ..." or "**Objects** (separate parts ...):" starts a topic.
    const m = /^\*\*([A-Z][^*]{0,60}?):?\*\*/.exec(line);
    if (m) {
      cur = { title: m[1]!.trim(), slug: slugOf(m[1]!), body: "" };
      out.push(cur);
    }
    if (cur) cur.body += line + "\n";
  }
  for (const t of out) t.body = t.body.trimEnd() + "\n";
  return out;
}

function list(all: Topic[]): string {
  const width = 76;
  let text = "";
  let row = " ";
  for (const t of all) {
    const word = " " + t.slug;
    if (row.length + word.length > width) {
      text += row + "\n";
      row = " ";
    }
    row += word;
  }
  return text + row + "\n";
}

/** What `codeto3d docs [topic]` prints, or an error message. */
export function guide(topic: string | undefined): { text: string } | { error: string } {
  const sheet = findFile("../guide/cheatsheet.md");
  const quick = findFile("../guide/quickstart.md");
  const readme = findFile("../README.md", "../../../README.md");
  const all = readme ? topics(readme) : [];
  const footer = all.length
    ? `\n## Topics\n\nEach is printed in full by \`codeto3d docs <topic>\` (a word from it is enough:\n\`docs paint\`, \`docs rigging\`). Also: \`docs quickstart\`.\n\n${list(all)}`
    : "";
  if (!topic) {
    if (!sheet) return { error: "the cheatsheet is missing from this installation (guide/cheatsheet.md)" };
    return { text: sheet.trimEnd() + "\n" + footer };
  }
  const q = topic.toLowerCase().trim();
  if (q === "quickstart" || q === "start") {
    if (!quick) return { error: "the quickstart is missing from this installation (guide/quickstart.md)" };
    return { text: quick };
  }
  if (q === "cheatsheet" || q === "sheet") return guide(undefined);
  if (!all.length) return { error: "the API reference (README.md) is missing from this installation" };
  const want = ALIASES[q] ?? slugOf(q);
  const words = (t: Topic) => t.slug.split("-");
  const found =
    [all.filter((t) => t.slug === want), all.filter((t) => t.slug.startsWith(want)), all.filter((t) => words(t).includes(want)),
      all.filter((t) => t.slug.includes(want))].find((f) => f.length > 0) ?? [];
  if (found.length === 0) {
    return { error: `no topic "${topic}". Topics:\n${list(all)}Or search the cheatsheet: codeto3d docs | grep -i ${JSON.stringify(topic)}` };
  }
  return { text: found.map((t) => t.body).join("\n") };
}
