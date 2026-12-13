/**
 * Node / Bun entry: runs the engine (WebAssembly) on a scene.
 *   import { buildGlb, renderPng, inspect } from "codeto3d/node";
 */
import { createRequire } from "node:module";
import { toIR, type SceneInput, type SceneIR } from "./index.js";

interface Engine {
  buildGlb(ir: string, pose: string): Uint8Array;
  buildObj(ir: string, mtlName: string, quads: boolean): string;
  renderPng(ir: string, size: number, views: string, source: string, pose: string, bones: boolean, object: string, part: string, layer: string, clip: boolean): Uint8Array;
  renderGlbFilePng(glb: Uint8Array, size: number, views: string, source: string, object: string, part: string): Uint8Array;
  inspect(ir: string): string;
  checkJson(ir: string, tolerance: number, near: number): string;
  queryJson(ir: string, query: string): string;
  comparePng(ir: string, picture: Uint8Array, view: string, size: number, source: string, pose: string, object: string): { png: Uint8Array; report: string };
  guides(ir: string, views: string, size: number): string;
  version(): string;
}

const engine = createRequire(import.meta.url)("../wasm/codeto3d_wasm.js") as Engine;

/** A named view, or any angle as "yaw:pitch" or "yaw:pitch:fov" in degrees. */
export type View = "front" | "back" | "left" | "right" | "top" | "bottom" | "iso" | `${number}:${number}` | `${number}:${number}:${number}`;

export interface RenderOptions {
  /** Pixel size of each view tile (default 384). */
  size?: number;
  /** Default: front, right, top, iso. */
  views?: View[];
  /**
   * "field" (default): the exact shape, straight from the math.
   * "mesh": the triangles that export writes. "wireframe": the same, with edges drawn.
   * "weights": the mesh colored by skin weights, one color per bone.
   * "glb": the exported file itself, read back and drawn with its baked pictures.
   */
  source?: "field" | "mesh" | "wireframe" | "weights" | "glb";
  /** A named skeleton pose to show. Renders the mesh, deformed by the pose. */
  pose?: string;
  /**
   * Draw bones on top: a stick from head to tail, with a dot at the joint, colored
   * like the weights view. Renders the mesh. "weights" always draws them.
   */
  bones?: boolean;
  /** Show only this object (its name, or a path like "car/wheel") and its children, framed to fit. */
  object?: string;
  /**
   * Frame one spot, still drawing what is around it (like cropping a picture of the
   * whole scene): a part name (`.name()` on a shape: every part with that name), an
   * object (name or path), "object#part", a point and radius "x,y,z,r", or a box
   * "x0,y0,z0,x1,y1,z1".
   */
  part?: string;
  /**
   * Show only one material layer's mask on the exact shape: white where the layer
   * shows, dark blue where it doesn't, gray on materials without it. "wear" and
   * "dirt" are a material's own; other layers go by their `name`.
   */
  layer?: string;
  /**
   * With `part`: leave out what is in front of the zoomed spot (it casts no shadow
   * either), so a close-up is not hidden by what stands in front of it.
   */
  clip?: boolean;
}

function irString(input: SceneInput | SceneIR): string {
  const maybe = input as { version?: unknown; objects?: unknown };
  const ir = maybe.version !== undefined && Array.isArray(maybe.objects) ? (input as SceneIR) : toIR(input as SceneInput);
  return JSON.stringify(ir);
}

export interface BuildOptions {
  /** Freeze every skeleton in this named pose: deformed meshes, no skins. */
  pose?: string;
}

/** Meshes the scene and returns .glb bytes. */
/** A Wavefront OBJ export: four-sided faces where triangles pair well (for editing in Blender). */
export interface ObjExport {
  /** The .obj text. */
  obj: string;
  /** The .mtl text (materials), to save as `mtlName` next to the .obj. */
  mtl: string;
  quads: number;
  triangles: number;
  /** Share of the surface in quads, 0 to 1. */
  quadArea: number;
  /** Share of points with four edges (as in a regular grid), 0 to 1. */
  valence4: number;
  /** How far quad corners are from square, in degrees: half are within `cornerMedian`, all within `cornerWorst`. */
  cornerMedian: number;
  cornerWorst: number;
  /** With `quads`: objects that could not be remeshed cleanly and were paired instead. */
  fallbacks: number;
}

export interface ObjOptions {
  /**
   * Remesh every object into quads in rows that follow the shape (around a
   * mug's body, along a chair leg), from a direction field. Slower, and evenly
   * spaced (so often more faces). Without it, the exported triangles are
   * joined in pairs (flat parts become quads, round ones partly).
   */
  quads?: boolean;
}

/** Builds the scene as a Wavefront OBJ with quads. `mtlName`: the .mtl file the .obj names. */
export function buildObj(input: SceneInput | SceneIR, mtlName = "model.mtl", opts: ObjOptions = {}): ObjExport {
  return JSON.parse(engine.buildObj(irString(input), mtlName, opts.quads ?? false)) as ObjExport;
}

export function buildGlb(input: SceneInput | SceneIR, opts: BuildOptions = {}): Uint8Array {
  return engine.buildGlb(irString(input), opts.pose ?? "");
}

/** Renders a labeled PNG grid of views, of the exact shape or of the exported mesh. */
export function renderPng(input: SceneInput | SceneIR, opts: RenderOptions = {}): Uint8Array {
  const views = (opts.views ?? ["front", "right", "top", "iso"]).join(",");
  return engine.renderPng(irString(input), opts.size ?? 384, views, opts.source ?? "field", opts.pose ?? "", opts.bones ?? false, opts.object ?? "", opts.part ?? "", opts.layer ?? "", opts.clip ?? false);
}

/**
 * Draws a .glb file (made here or anywhere else) as it is: its meshes, normals
 * and pictures. `object` shows one node (by name or path) and what hangs under
 * it; `part` zooms to a node, "x,y,z,r" or "x0,y0,z0,x1,y1,z1". `source`: "glb"
 * (the default) or "wireframe".
 */
export function renderGlbFilePng(glb: Uint8Array, opts: Omit<RenderOptions, "pose" | "bones" | "layer" | "clip"> = {}): Uint8Array {
  const views = (opts.views ?? ["front", "right", "top", "iso"]).join(",");
  return engine.renderGlbFilePng(glb, opts.size ?? 384, views, opts.source ?? "glb", opts.object ?? "", opts.part ?? "");
}

export interface CompareOptions {
  /**
   * The picture's angle: "front", "right", "iso", ... or "yaw:pitch" / "yaw:pitch:fov"
   * in degrees (yaw 90 is the right side, pitch 90 looks straight down, fov 0 means
   * no perspective), or a side with a pitch ("back:30"). Default "front".
   * Several, comma-separated: each is scored and the best one is drawn.
   * "auto": searches for the angle and lens the picture was taken from (5 to 40
   * seconds); the result says which it found.
   */
  view?: string;
  /** Width of each of the three panels (default 512). */
  size?: number;
  source?: "field" | "mesh";
  pose?: string;
  object?: string;
}

export interface Comparison {
  /**
   * PICTURE | MODEL | DIFFERENCE | LOOK (DIFFERENCE: blue only in the picture, red
   * only in the model; LOOK: gray where the colors match, yellow to red where not).
   */
  png: Uint8Array;
  /** Shared area over combined area of the two outlines, 0 to 1. */
  outlineMatch: number;
  /** Where they differ, in words, biggest first. */
  notes: string[];
  /** The view that was compared, as written for `view`. */
  view: string;
  /** With several views or "auto": the views tried and their outline match, best first. */
  tried: { view: string; outlineMatch: number }[];
  /**
   * How close the colors and fine surface detail are where both have the object,
   * 0 to 1, after evening out the overall lightness (a photo's light is not the
   * preview's). null when the outlines share too little area to say.
   */
  lookMatch: number | null;
  /** What differs in color and detail, in words, biggest first. */
  lookNotes: string[];
  /** The picture's color areas, biggest first, and how the model does in each. */
  regions: LookRegion[];
}

/** One color area of the object in the picture. */
export interface LookRegion {
  /** A plain color name, like "dark brown". */
  name: string;
  /** Where most of it is in the object's box: "top left", "middle", ... */
  place: string;
  /** Share of the compared area, 0 to 1. */
  area: number;
  /** Mean colors, "#rrggbb". */
  picture: string;
  model: string;
  /** Color distance (Oklab): about 0.02 is just visible, 0.1 is clearly another color. */
  colorDiff: number;
  /** Fine detail (grain, speckles, scratches): mean lightness change against the nearby average. */
  detailPicture: number;
  detailModel: number;
  /** What differs, in words; empty when the area matches. */
  says: string;
}

/**
 * Compares the model with a picture of the real thing (PNG or JPEG bytes, with a
 * plain or transparent background), drawn from the picture's angle.
 */
export function comparePng(input: SceneInput | SceneIR, picture: Uint8Array, opts: CompareOptions = {}): Comparison {
  const c = engine.comparePng(irString(input), picture, opts.view ?? "front", opts.size ?? 512, opts.source ?? "field", opts.pose ?? "", opts.object ?? "");
  const r = JSON.parse(c.report) as Omit<Comparison, "png">;
  return { png: c.png, ...r };
}

export interface ObjectReport {
  path: string;
  vertices: number;
  triangles: number;
  /** Triangles in each lower level of detail (`.lods()`), if any. */
  lods?: number[];
  /** Asked levels left out: they could not get a fifth simpler without changing the shape. */
  lodsDropped?: number;
  /** The collision shape (`.collision()`) and how much of it the object fills (1: all). */
  collision?: { shape: string; fill: number; fitted?: string };
  /** The object whose mesh this one shares in the exported file (it is the same but turned or moved). */
  sameMeshAs?: string;
  /** Why a copy keeps its own baked pictures in the file (its mesh is still shared). */
  ownPicturesInFile?: string;
  /** Set when the name says what everyday thing it is and its size is off. */
  realSize?: { thing: string; longest: number; usual: [number, number] };
  /** How mirror-same left and right are (share of the surface), across x = middle. */
  symmetry?: { middle: number; same: number; sticksOutAt?: string };
  voxelSize: number;
  localBounds: Bounds | null;
  worldBounds: Bounds | null;
  volume: number;
  /** Separate solid pieces that do not touch. */
  pieces: number;
  /** Closed surfaces sealed inside the solid (hidden cavities). */
  hollowSpaces: number;
  /** Every piece (up to 20, largest first), with the named part it sits in. */
  pieceList: { triangles: number; worldBounds: Bounds | null; hollow?: boolean; part?: string }[];
  /** Edges used by one triangle (holes). 0 for a closed surface. */
  openEdges: number;
  /** Edges shared by more than two triangles. */
  nonManifoldEdges: number;
  /** Triangles per material name. */
  materials: Record<string, number>;
  /** Materials on the surface that own no triangles: with textures, thin paints live only in the pictures. */
  paints: string[];
  /**
   * Material layers on this object (wear and dirt included) and how much of
   * that material's surface each covers, 0 to 1 (from about 2000 spots spread
   * over the object; `spots` says how many landed on that material: few means rough).
   * Absent without layers.
   */
  layers?: { material: string; layer: string; covers: number; spots: number }[];
  /** Named shape parts (`shape.name(...)`), with approximate world bounds. Repeated names get [i]. */
  parts: { name: string; worldBounds: Bounds | null }[];
  /** Present when the object has a skeleton. */
  skeleton?: {
    /** Bone heads and tails in world space (rest pose). `vertices`: how many vertices it moves most. */
    bones: {
      name: string;
      parent: string | null;
      head: Vec3;
      tail: Vec3;
      parts: string[];
      orient: "object" | "bone";
      /** The bone's own X, Y, Z axes in world space. Pose rotations turn around these. */
      axes: [Vec3, Vec3, Vec3];
      vertices: number;
    }[];
    poses: string[];
  };
  /** The parent's bone this object follows. */
  attach?: string;
  warnings: string[];
}
export interface Bounds {
  min: [number, number, number];
  max: [number, number, number];
  size: [number, number, number];
  center: [number, number, number];
}
export interface Report {
  objectCount: number;
  triangles: number;
  sceneBounds: Bounds | null;
  objects: ObjectReport[];
  /** Where each placed object went (onTop, against, apart, drop), one sentence each. */
  placed?: string[];
  /**
   * The same kind of warning on several objects, said once naming them all.
   * `items`: which warnings it stands for, as [index in objects, index in its warnings].
   */
  repeated?: { says: string; objects: string[]; items: [number, number][] }[];
  /** Objects made of separate pieces that each touch another object (rivets on a boiler): fitted on purpose, so not warned about one by one. */
  piecesOnOthers?: string[];
  /** The mesh files `meshShape` shapes are made from. */
  meshFiles?: MeshFileReport[];
}

/** What `inspect` says about a mesh file (`meshShape`). */
export interface MeshFileReport {
  file: string;
  node?: string;
  triangles: number;
  points: number;
  bounds: { min: Vec3; max: Vec3; size: Vec3 };
  /** Every edge has exactly two triangles. */
  closed: boolean;
  openEdges: number;
  edgesSharedByMore?: number;
  /** Pairs of triangles that cut through each other. */
  crossingTriangles: number;
  /** Share of spots just off the surface where inside and outside are unclear. */
  unclearShare: number;
  pictures: { kind: string; width: number; height: number }[];
  /** Whether it has colors or pictures to carry onto the surface. */
  look: boolean;
  warnings?: string[];
}

/** Sizes, triangle counts, disconnected pieces and warnings for every object. */
export function inspect(input: SceneInput | SceneIR): Report {
  return JSON.parse(engine.inspect(irString(input))) as Report;
}

export type Vec3 = [number, number, number];

export interface CheckOptions {
  /** Touching distance in meters (default: half the finer voxel of each pair). */
  tolerance?: number;
  /** Largest gap reported as a near miss, in meters (default: a sixth of the scene, at most 10 cm). */
  near?: number;
}

/** A measured gap: `gap` is the best value, always between `lower` and `upper`. */
export interface Gap {
  gap: number;
  lower: number;
  upper: number | null;
  /** True when lower and upper agree (within the tolerance, or 1%). */
  exact: boolean;
  /** The two nearest surface points, when found. */
  pointA: Vec3 | null;
  pointB: Vec3 | null;
}

export interface Box {
  min: Vec3;
  max: Vec3;
  size: Vec3;
  center: Vec3;
}

/** How two objects sit: apart, touching, or overlapping. */
export type Relation =
  | { a: string; b: string; relation: "apart"; tolerance: number; gap: Gap; says: string }
  | { a: string; b: string; relation: "touching"; tolerance: number; at: Vec3; gap: Gap; says: string }
  | {
      a: string;
      b: string;
      relation: "overlapping";
      tolerance: number;
      /** How deep they reach into each other, in meters. */
      thickness: number;
      /** About how much space they share, in cubic meters. */
      volume: number;
      /** The deepest shared point. */
      deepest: Vec3;
      /** The box around the shared space. */
      region: Box;
      /** The one to move (the smaller of the two). */
      move: string;
      /** Ways to move it so they no longer overlap, shortest first. */
      push: { direction: Vec3; distance: number }[];
      says: string;
    };

export interface CheckReport {
  objects: number;
  pairsChecked: number;
  overlaps: Extract<Relation, { relation: "overlapping" }>[];
  /** Overlaps between an object and its own parent or child (often on purpose). */
  nestedOverlaps: Extract<Relation, { relation: "overlapping" }>[];
  /**
   * Overlaps on purpose: one object `setInto` the other (or a group it is in, or
   * `"*"`: anything), or both in one `layered()` group; also scattered copies sunk
   * by a negative `gap`, and a rope's end in what it hangs from (`ropeEnd: true`).
   * Listed without ways apart.
   */
  setInto: (Extract<Relation, { relation: "overlapping" }> & { ropeEnd?: boolean })[];
  touching: { a: string; b: string; at: Vec3; says: string }[];
  nearMisses: { a: string; b: string; gap: Gap; says: string }[];
  /**
   * Objects held inside another without touching it (a liquid in its glass: wholly
   * within the other's box, meeting it if moved down or sideways), or a `setInto` pair that ends
   * up just apart. They count as resting there: not floating, not a near miss.
   */
  inside: { object: string; in: string; gap: number; says: string }[];
  /**
   * Objects (with what touches them: `objects`) that touch nothing but are a hair
   * (at most 5 mm, and a 25th of their size) from something held up, `by`: a
   * weight under its rope, a cobweb on a wall. They count as held, not floating.
   */
  nearlyHeld: { object: string; objects: string[]; by: string; gap: number; says: string }[];
  /**
   * Groups of objects that touch each other but nothing that reaches the ground
   * (y = 0): how far they would drop, and onto what (null: the ground). `object`
   * is the one that would land first; `objects` is the whole group. Always empty
   * in a scene with `ground: false`.
   */
  floating: { object: string; objects: string[]; drop: number; onto: string | null; says: string }[];
  /** Objects wholly below the ground (y = 0). */
  belowGround: { object: string; top: number; says: string }[];
  /** The whole report as short sentences, most important first. */
  summary: string[];
  /** The summary's parts (after its first lines, the counts), each with its key, title and lines. */
  sections: { key: CheckSection; title: string; lines: string[] }[];
  /** For each object that overlaps three or more others: the one `setInto` call (names, copies as "name_*") that marks them all as meant. */
  setIntoCalls: { object: string; setInto: string[] }[];
}

/** The parts of a check report's summary. */
export type CheckSection = "overlaps" | "builtin" | "near" | "floating" | "below" | "nested" | "setinto" | "inside" | "hair" | "touching";

const CHECK_SECTIONS: CheckSection[] = ["overlaps", "builtin", "near", "floating", "below", "nested", "setinto", "inside", "hair", "touching"];

/**
 * A check report's summary with only some parts: `only` is a comma-separated
 * list of part names (overlaps, near, floating, below, nested, setinto, inside,
 * hair, touching), or "problems" (overlaps, near, floating, below). The first
 * lines (the counts) always stay. Without `only`, the whole summary.
 */
export function checkSummary(report: CheckReport, only?: string): string[] {
  if (only === undefined) return report.summary;
  const keys = new Set<CheckSection>();
  const alias: Record<string, CheckSection[]> = {
    problems: ["overlaps", "near", "floating", "below"],
    "near-misses": ["near"], nearmisses: ["near"], "near-miss": ["near"],
    float: ["floating"], floats: ["floating"], overlap: ["overlaps"],
  };
  for (const raw of only.split(",")) {
    const w = raw.trim().toLowerCase();
    if (!w) continue;
    const ks = alias[w] ?? (CHECK_SECTIONS.includes(w as CheckSection) ? [w as CheckSection] : undefined);
    if (!ks) throw new Error(`check --only ${JSON.stringify(w)}: not a part of the report (parts: problems, ${CHECK_SECTIONS.join(", ")})`);
    ks.forEach((k) => keys.add(k));
  }
  const titles = new Set(report.sections.map((p) => `${p.title}:`));
  const out: string[] = [];
  for (const l of report.summary) {
    if (titles.has(l) || l.startsWith("touching: ")) break;
    out.push(l);
  }
  const lead = out.length;
  for (const p of report.sections) {
    if (!keys.has(p.key)) continue;
    if (p.key === "touching") out.push(`touching: ${p.lines.join(", ")}`);
    else out.push(`${p.title}:`, ...p.lines.map((l) => `- ${l}`));
  }
  if (out.length === lead) out.push(`nothing of that kind (${only})`);
  return out;
}

/**
 * Checks the whole scene: what overlaps, what touches, what almost touches, and
 * what floats in the air with nothing under it. Every number is a measured,
 * guaranteed range, not a guess from the triangles.
 */
export function check(input: SceneInput | SceneIR, opts: CheckOptions = {}): CheckReport {
  return JSON.parse(engine.checkJson(irString(input), opts.tolerance ?? -1, opts.near ?? -1)) as CheckReport;
}

/**
 * One spatial question. Names are object names or paths ("car/wheel"), a group's
 * name (all its objects), "path/*" (an object with all its children), or a named
 * part ("table#top"; "table#leg" means all parts named leg, "table#leg[0]" one).
 */
export type Query =
  | { between: [string, string]; tolerance?: number }
  | { ray: { from: Vec3; dir: Vec3; only?: string[]; ignore?: string[] }; tolerance?: number }
  | { closest: { to: string; point: Vec3 }; tolerance?: number }
  | { slide: { move: string; onto: string; dir?: Vec3 }; tolerance?: number };

/** An answer: the numbers, plus `says`, the answer in one sentence. */
export interface Answer {
  says: string;
  [key: string]: unknown;
}

/**
 * Asks spatial questions about a scene: how far apart two things are (or how deep
 * they overlap), where a ray first hits, the nearest surface point, how far one
 * thing can slide before it touches another.
 */
export function query(input: SceneInput | SceneIR, q: Query): Answer;
export function query(input: SceneInput | SceneIR, q: Query[]): Answer[];
export function query(input: SceneInput | SceneIR, q: Query | Query[]): Answer | Answer[] {
  const answers = JSON.parse(engine.queryJson(irString(input), JSON.stringify(q))) as Answer[];
  return Array.isArray(q) ? answers : answers[0]!;
}

export interface GuidesOptions {
  /** Default: front, right, back, left, top, iso. */
  views?: View[];
  /** Picture size in pixels (square, default 1024). */
  size?: number;
}

/**
 * Guide pictures for painting the model with an image tool, made with the same
 * cameras as `renderPng`: per view `<view>.shaded.png`, `.color.png`,
 * `.normal.png`, `.depth.png`, `.material.png`, `.object.png`, and
 * `cameras.json`. Returns file name -> bytes (write them into one folder;
 * pictures painted from these views go back on with `fromViews(folder)`).
 */
export function guides(input: SceneInput | SceneIR, opts: GuidesOptions = {}): Map<string, Uint8Array> {
  const views = (opts.views ?? ["front", "right", "back", "left", "top", "iso"]).join(",");
  const list = JSON.parse(engine.guides(irString(input), views, opts.size ?? 1024)) as { name: string; data: string }[];
  return new Map(list.map((f) => [f.name, new Uint8Array(Buffer.from(f.data, "base64"))]));
}

export const engineVersion = (): string => engine.version();
