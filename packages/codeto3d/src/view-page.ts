// The page `codeto3d view` serves: three.js, a side panel (problems and objects)
// and an info card. The page script below is plain JavaScript inside a template
// string, so it uses no backticks and no dollar-brace.

const escapeHtml = (s: string) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);

export function page(name: string, importMap: string): string {
  return `<!doctype html>
<html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>${escapeHtml(name)} - codeto3d view</title>
<style>${CSS}</style>
<script type="importmap">${importMap}</script>
</head><body>
<aside id="side">
  <div id="head">
    <div id="bar" class="building"><b>${escapeHtml(name)}</b><span class="dot"></span><span id="msg">building...</span></div>
    <div id="sum" class="muted"></div>
  </div>
  <section><h2 id="probs-h">Problems</h2><div id="probs" class="muted">waiting for the first build...</div></section>
  <section><h2 id="objs-h">Objects</h2><div id="objs"></div></section>
</aside>
<main id="view">
  <div id="bonelabels" class="labels"></div>
  <div id="labels" class="labels"></div>
  <div id="tools">
    <div class="grp" id="looks"><span class="lbl">look</span><button data-look="normal" class="on">normal</button><button data-look="clay">clay</button><button data-look="wire">wireframe</button><button data-look="xray">x-ray</button></div>
    <div class="grp" id="views"><span class="lbl">view</span><button data-view="front">front</button><button data-view="back">back</button><button data-view="left">left</button><button data-view="right">right</button><button data-view="top">top</button><button data-view="bottom">bottom</button><button data-view="iso">iso</button></div>
    <div class="grp"><button id="measure-b" title="M">measure</button><button id="cut-b" title="C">cut</button></div>
    <div class="grp" id="chans"><span class="lbl">channel</span><button data-look="color" title="the color alone, no light">color</button><button data-look="rough" title="white: rough, black: shiny">roughness</button><button data-look="metal" title="white: metal">metal</button><button data-look="normals" title="surface directions, bumps included">normals</button></div>
    <div class="grp" id="rig" hidden><span class="lbl">pose</span><span id="pose-btns"></span><button id="bones-b" title="B">bones</button><button data-look="weights" title="which bone moves each spot">weights</button><span id="rig-msg" class="lbl"></span></div>
    <div class="grp" id="lodbar" hidden><span class="lbl">detail</span><span id="lod-btns"></span><span id="lod-msg" class="lbl"></span></div>
    <div class="grp" id="colbar" hidden><button id="col-b" title="the simple shapes a game uses for bumping">collision</button></div>
    <div class="grp" id="measbar" hidden><span id="meas-msg" class="lbl"></span><button id="meas-clear">clear</button></div>
    <div class="grp" id="cutbar" hidden><span class="lbl">cut along</span><button data-axis="x">X</button><button data-axis="y">Y</button><button data-axis="z">Z</button><input id="cut-t" type="range" min="0" max="1000" value="500"><span id="cut-pos" class="lbl"></span><button id="cut-flip">flip</button></div>
  </div>
  <div id="card" class="box"></div>
  <div id="help">click: pick &middot; drag: turn &middot; right-drag: move &middot; wheel: zoom &middot; F: frame &middot; H: hide &middot; M: measure &middot; C: cut &middot; B: bones &middot; Esc: clear</div>
  <pre id="err" class="box"></pre>
</main>
<script type="module">${SCRIPT}</script>
</body></html>`;
}

const CSS = `
  :root { --bg: #2a2c30; --panel: #1d1f22; --line: #34373c; --text: #e8e8e8; --muted: #9a9ea6; --sel: #4d8dff;
          --bad: #ff5a52; --warn: #ffab2e; --info: #8a8f98; }
  html, body { margin: 0; height: 100%; overflow: hidden; background: var(--bg); color: var(--text); font: 13px system-ui, sans-serif; }
  body { display: flex; }
  #side { width: 320px; flex: none; background: var(--panel); border-right: 1px solid var(--line); overflow-y: auto; }
  #view { flex: 1; position: relative; min-width: 0; }
  canvas { display: block; }
  #head { padding: 10px 12px; border-bottom: 1px solid var(--line); position: sticky; top: 0; background: var(--panel); z-index: 1; }
  #bar b { font-weight: 600; margin-right: 8px; }
  #sum { margin-top: 4px; }
  .muted { color: var(--muted); }
  section { padding: 8px 0; border-bottom: 1px solid var(--line); }
  section > .muted { padding: 0 12px; }
  h2 { font-size: 11px; text-transform: uppercase; letter-spacing: .06em; color: var(--muted); margin: 2px 12px 6px; font-weight: 600; }
  .dot { display: inline-block; width: 8px; height: 8px; border-radius: 50%; margin-right: 6px; background: #888; }
  .ok .dot { background: #4caf50; } .building .dot { background: #f5c542; } .error .dot, .lost .dot { background: #e5484d; }
  .row { display: flex; align-items: center; gap: 6px; padding: 3px 12px; cursor: pointer; white-space: nowrap; }
  .row:hover { background: #ffffff0d; }
  .row.sel { background: #4d8dff33; }
  .row.hit { background: #ff5a5222; }
  .row .name { overflow: hidden; text-overflow: ellipsis; flex: 1; min-width: 0; }
  .row .n { color: var(--muted); font-size: 11px; }
  .row.hidden .name { color: var(--muted); text-decoration: line-through; }
  .eye { width: 18px; text-align: center; color: var(--muted); border-radius: 3px; flex: none; }
  .eye:hover { background: #ffffff22; color: var(--text); }
  .prob { align-items: flex-start; white-space: normal; }
  .tag { font-size: 10px; font-weight: 600; padding: 1px 5px; border-radius: 3px; flex: none; margin-top: 1px; }
  .tag.bad { background: #ff5a5233; color: var(--bad); } .tag.warn { background: #ffab2e33; color: var(--warn); }
  .tag.info { background: #8a8f9833; color: #c4c8cf; }
  .prob .what { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .prob .d { color: var(--muted); font-size: 11px; }
  details > summary { padding: 3px 12px; cursor: pointer; color: var(--muted); }
  .box { position: absolute; padding: 6px 10px; border-radius: 6px; background: #000b; }
  #help { position: absolute; left: 10px; bottom: 8px; color: #8a8e96; font-size: 11px; text-shadow: 0 1px 2px #000; }
  #tools { position: absolute; left: 10px; top: 10px; right: 10px; display: flex; flex-wrap: wrap; gap: 6px; pointer-events: none; }
  .grp { pointer-events: auto; display: flex; align-items: center; gap: 2px; background: #000b; border-radius: 6px; padding: 3px; }
  .grp[hidden] { display: none; }
  .grp .lbl { color: var(--muted); font-size: 11px; padding: 0 6px; white-space: nowrap; }
  .grp button { background: transparent; color: var(--text); border: 0; border-radius: 4px; padding: 4px 8px; font: inherit; font-size: 12px; cursor: pointer; }
  .grp button:hover { background: #ffffff1a; }
  .grp button.on { background: var(--sel); color: #fff; }
  .grp input[type=range] { width: 160px; accent-color: var(--sel); }
  .labels { position: absolute; inset: 0; pointer-events: none; overflow: hidden; }
  .blabel { position: absolute; transform: translate(-50%, -50%); color: #fff; font-size: 10px; text-shadow: 0 0 3px #000, 0 0 2px #000; white-space: nowrap; }
  .grp button:disabled { opacity: .4; cursor: default; }
  .mlabel { position: absolute; transform: translate(-50%, calc(-100% - 8px)); background: #000d; color: #fff; padding: 2px 7px; border-radius: 4px;
            font-size: 12px; font-weight: 600; white-space: nowrap; text-align: center; border: 1px solid #ffd84d88; }
  .mlabel small { display: block; color: var(--muted); font-size: 10px; font-weight: 400; }
  #card { right: 10px; bottom: 10px; width: 340px; max-height: calc(100% - 70px); overflow-y: auto; padding: 10px 12px; display: none; }
  #card h3 { margin: 0 0 6px; font-size: 14px; overflow-wrap: anywhere; }
  #card .x { float: right; cursor: pointer; color: var(--muted); padding: 0 4px; }
  #card table { border-collapse: collapse; width: 100%; }
  #card td { padding: 2px 0; vertical-align: top; }
  #card td:first-child { color: var(--muted); width: 96px; padding-right: 8px; }
  #card .says { white-space: pre-wrap; margin: 6px 0; line-height: 1.4; }
  #card .warnline { color: var(--warn); margin-top: 6px; line-height: 1.4; }
  .btns { display: flex; gap: 6px; margin: 2px 0 8px; }
  .btns button { background: #ffffff14; color: var(--text); border: 1px solid #ffffff22; border-radius: 4px; padding: 3px 8px; font: inherit; font-size: 12px; cursor: pointer; }
  .btns button:hover { background: #ffffff26; }
  #card a { color: #8db4ff; cursor: pointer; text-decoration: none; }
  #card a:hover { text-decoration: underline; }
  #err { left: 10px; right: 360px; bottom: 30px; max-height: 45%; overflow: auto; margin: 0; padding: 10px 12px;
         background: #2a0d0ee8; color: #ffc9c9; white-space: pre-wrap; font: 12px ui-monospace, Consolas, monospace; display: none; }
`;

const SCRIPT = String.raw`
import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";

const $ = (id) => document.getElementById(id);
function h(tag, props, ...kids) {
  const e = document.createElement(tag);
  for (const k in props || {}) {
    const v = props[k];
    if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
    else if (k === "class") e.className = v;
    else e.setAttribute(k, v);
  }
  for (const c of kids.flat()) if (c != null && c !== false) e.append(c.nodeType ? c : String(c));
  return e;
}
const round = (v, d) => +v.toFixed(d);
function fmtLen(m) {
  const a = Math.abs(m);
  if (a >= 1) return round(m, 2) + " m";
  if (a >= 0.01) return round(m * 100, 1) + " cm";
  return round(m * 1000, 2) + " mm";
}
const fmtSize = (s) => s.map(fmtLen).join(" x ");
const fmtPt = (p) => "[" + p.map((v) => round(v, 3)).join(", ") + "]";
const fmtInt = (n) => n.toLocaleString("en-US");
function fmtVol(v) {
  if (v >= 1) return round(v, 2) + " m³";
  if (v >= 1e-3) return round(v * 1000, 2) + " liters";
  return round(v * 1e6, 2) + " cm³";
}

// ---------- 3D ----------
const view = $("view");
const renderer = new THREE.WebGLRenderer({ antialias: true, logarithmicDepthBuffer: true });
renderer.setPixelRatio(devicePixelRatio);
renderer.toneMapping = THREE.NeutralToneMapping;
renderer.localClippingEnabled = true;
view.prepend(renderer.domElement);
const scene = new THREE.Scene();
scene.background = new THREE.Color(0x2a2c30);
scene.environment = new THREE.PMREMGenerator(renderer).fromScene(new RoomEnvironment(), 0.04).texture;
const camera = new THREE.PerspectiveCamera(35, 1, 0.001, 1000);
camera.position.set(1, 0.7, 1.4);
const controls = new OrbitControls(camera, renderer.domElement);
controls.enableDamping = true;
const overlay = new THREE.Group();
overlay.renderOrder = 10;
scene.add(overlay);
function resize() {
  const w = view.clientWidth, hgt = view.clientHeight;
  renderer.setSize(w, hgt);
  camera.aspect = w / Math.max(1, hgt);
  camera.updateProjectionMatrix();
}
new ResizeObserver(resize).observe(view);
resize();

let model = null, grid = null, shown = -1, shownPose = "rest", loading = false, wanted = -1, sceneSize = 1;
let ownerOf = new Map();  // mesh -> object path
let meshesOf = new Map(); // object path -> its own meshes
let glbPaths = [];        // object paths in the 3D file, in order
let facts = null, factsWanted = 0;
let selected = null;      // { kind: "object", path, point?, material? } or { kind: "problem", p }
let focusBox = null;      // what the selection is about, for the view buttons
let sceneBox = new THREE.Box3();
const hidden = new Set();
const tinted = new Set(); // meshes wearing a highlight copy of their material
const loader = new GLTFLoader();

const COLOR = { sel: 0x4d8dff, a: 0xff2fb9, b: 0xff9f0a };

function status(cls, text) { $("bar").className = cls; $("msg").textContent = text; }

// Which object each mesh belongs to. The 3D file has a node per object (named
// after it), plus: bones (skin joints), a skinned mesh as an extra root node named
// <object>_mesh, a <object>_LOD0 holder for far-away levels, and collision nodes.
function mapObjects(gltf) {
  const json = gltf.parser.json, nodes = json.nodes || [];
  const joints = new Set((json.skins || []).flatMap((s) => s.joints));
  const owner = new Array(nodes.length).fill(null);
  const paths = [];
  const skinned = (i) => nodes[i].skin != null && (nodes[i].name || "").endsWith("_mesh");
  const visit = (i, parentPath, parentName) => {
    const n = nodes[i], name = n.name || "node" + i, ext = n.extensions || {};
    let path = parentPath, me = parentName;
    if (joints.has(i) || ext.KHR_physics_rigid_bodies) owner[i] = parentPath;
    else if (ext.MSFT_lod && parentName != null && name === parentName + "_LOD0") owner[i] = parentPath;
    else {
      path = parentPath ? parentPath + "/" + name : name;
      me = name;
      owner[i] = path;
      paths.push(path);
    }
    for (const c of n.children || []) visit(c, path, me);
  };
  const roots = ((json.scenes || [])[json.scene || 0] || {}).nodes || [];
  for (const r of roots) if (!skinned(r)) visit(r, null, null);
  for (const r of roots) {
    if (!skinned(r)) continue;
    const base = nodes[r].name.slice(0, -5), skel = (json.skins[nodes[r].skin] || {}).skeleton;
    if (skel == null || owner[skel] == null) owner[r] = base;
    else owner[r] = base === nodes[skel].name ? owner[skel] : owner[skel] + "/" + base;
  }
  ownerOf = new Map();
  meshesOf = new Map();
  const assoc = gltf.parser.associations;
  nodeObject = new Map();
  gltf.scene.traverse((o) => {
    const a = assoc.get(o);
    if (a && a.nodes != null && !nodeObject.has(a.nodes)) nodeObject.set(a.nodes, o);
    if (!o.isMesh) return;
    let p = o, path = null, node = null;
    while (p) {
      const b = assoc.get(p);
      if (b && b.nodes != null) { node = b.nodes; path = owner[node]; break; }
      p = p.parent;
    }
    o.userData.node = node;
    addMesh(o, path || "(unknown)");
  });
  nodeOwner = owner;
  glbPaths = paths;
}
let nodeObject = new Map(), nodeOwner = [];
function addMesh(o, path) {
  o.userData.orig = o.material;
  o.userData.geom = o.geometry;
  ownerOf.set(o, path);
  if (!meshesOf.has(path)) meshesOf.set(path, []);
  meshesOf.get(path).push(o);
}

// ---------- LODs and collision shapes (three.js skips both; read them here) ----------
let lodMax = 0, detail = 0;
async function addLods(gltf) {
  lodMax = 0;
  const nodes = gltf.parser.json.nodes || [];
  for (let i = 0; i < nodes.length; i++) {
    const ext = nodes[i].extensions || {}, holder = nodeObject.get(i);
    if (!ext.MSFT_lod || !holder || !holder.parent) continue;
    const ids = ext.MSFT_lod.ids, max = ids.length;
    for (const m of ownerOf.keys()) if (m.userData.node === i) m.userData.lod = { level: 0, max };
    for (let k = 0; k < ids.length; k++) {
      // Same place as the full mesh: the far levels carry its transform (or none, like it).
      const obj = await gltf.parser.getDependency("node", ids[k]);
      holder.parent.add(obj);
      obj.traverse((x) => { if (x.isMesh) { addMesh(x, nodeOwner[i] || "(unknown)"); x.userData.lod = { level: k + 1, max }; } });
    }
    lodMax = Math.max(lodMax, max);
  }
  if (detail > lodMax) detail = 0;
}
const lodShows = (m) => !m.userData.lod || m.userData.lod.level === Math.min(detail, m.userData.lod.max);

let showCol = false, colliders = [];
async function addColliders(gltf) {
  colliders = [];
  const json = gltf.parser.json, nodes = json.nodes || [];
  const shapes = ((json.extensions || {}).KHR_implicit_shapes || {}).shapes || [];
  for (let i = 0; i < nodes.length; i++) {
    const c = ((nodes[i].extensions || {}).KHR_physics_rigid_bodies || {}).collider, holder = nodeObject.get(i);
    if (!c || !c.geometry || !holder) continue;
    const g = c.geometry;
    let geo = null;
    if (g.shape != null && shapes[g.shape]) {
      const s = shapes[g.shape], d = s[s.type];
      // Round shapes stand along Y; a capsule's height is between its two ball centers.
      if (s.type === "box") geo = new THREE.BoxGeometry(d.size[0], d.size[1], d.size[2]);
      else if (s.type === "sphere") geo = new THREE.SphereGeometry(d.radius, 24, 12);
      else if (s.type === "capsule") geo = new THREE.CapsuleGeometry(d.radiusTop, d.height, 8, 20);
      else if (s.type === "cylinder") geo = new THREE.CylinderGeometry(d.radiusTop, d.radiusBottom, d.height, 24);
    } else if (g.mesh != null) {
      const mesh = await gltf.parser.getDependency("mesh", g.mesh);
      mesh.traverse((x) => { if (!geo && x.isMesh) geo = x.geometry; });
    }
    if (!geo) continue;
    const group = new THREE.Group();
    const fill = new THREE.Mesh(geo, new THREE.MeshBasicMaterial({ color: 0x3ddc84, transparent: true, opacity: 0.12, depthWrite: false }));
    const wire = new THREE.Mesh(geo, new THREE.MeshBasicMaterial({ color: 0x3ddc84, wireframe: true, transparent: true, opacity: 0.6 }));
    for (const x of [fill, wire]) { x.raycast = () => {}; x.renderOrder = 5; group.add(x); }
    group.visible = showCol;
    holder.add(group);
    colliders.push(group);
  }
}

/** The meshes of an object; for a group with no surface of its own, all below it. */
function meshesFor(path) {
  const own = meshesOf.get(path);
  if (own && own.length) return own;
  const out = [];
  for (const [p, ms] of meshesOf) if (p.startsWith(path + "/")) out.push(...ms);
  return out;
}

function boxOf(meshes) {
  const b = new THREE.Box3();
  for (const m of meshes) b.expandByObject(m);
  return b;
}
const boxFrom = (bounds) => new THREE.Box3(new THREE.Vector3(...bounds.min), new THREE.Vector3(...bounds.max));
function objBox(path) {
  const o = info(path);
  if (o && o.worldBounds) return boxFrom(o.worldBounds);
  return boxOf(meshesFor(path));
}

function frameAll() {
  if (!model) return;
  const box = new THREE.Box3().setFromObject(model);
  if (!box.isEmpty()) flyTo(box, false);
}

let anim = null;
/** Moves the camera to show the box, from where it looks now (or from the direction "from"). */
function flyTo(box, smooth = true, from = null) {
  if (box.isEmpty()) return;
  const c = box.getCenter(new THREE.Vector3());
  const r = Math.max(box.getSize(new THREE.Vector3()).length() / 2, sceneSize / 400);
  const dist = r / Math.sin(THREE.MathUtils.degToRad(camera.fov / 2)) * 1.05;
  const dir = from ? from.clone() : camera.position.clone().sub(controls.target);
  if (dir.lengthSq() < 1e-12) dir.set(1, 0.6, 1.3);
  dir.normalize();
  const toP = c.clone().addScaledVector(dir, dist);
  if (!smooth) { camera.position.copy(toP); controls.target.copy(c); controls.update(); return; }
  anim = { t0: performance.now(), fromP: camera.position.clone(), fromT: controls.target.clone(), toP, toT: c };
}

function fitScene() {
  const box = new THREE.Box3().setFromObject(model);
  sceneBox = box.clone();
  sceneSize = box.isEmpty() ? 1 : box.getSize(new THREE.Vector3()).length() || 1;
  camera.near = sceneSize / 1e5; camera.far = sceneSize * 1000; camera.updateProjectionMatrix();
  controls.minDistance = sceneSize / 1e4; controls.maxDistance = sceneSize * 50;
  if (grid) { scene.remove(grid); grid.geometry.dispose(); grid.material.dispose(); grid = null; }
  if (box.isEmpty()) return;
  const s = box.getSize(new THREE.Vector3()), span = Math.max(s.x, s.z, 1e-3) * 3;
  const step = Math.pow(10, Math.floor(Math.log10(span / 4)));
  const cells = Math.ceil(span / step);
  grid = new THREE.GridHelper(cells * step, cells, 0x5a5d63, 0x3c3f44);
  const c = box.getCenter(new THREE.Vector3());
  grid.position.set(Math.round(c.x / step) * step, box.min.y, Math.round(c.z / step) * step);
  scene.add(grid);
}

function dispose(root) {
  for (const m of tinted) m.material.dispose();
  tinted.clear();
  root.traverse((o) => {
    if (o.userData.cap) { o.material.dispose(); return; } // shares its mesh's geometry
    if (o.geometry) o.geometry.dispose();
    if (o.userData.geom) o.userData.geom.dispose();
    if (o.userData.wgeom) o.userData.wgeom.dispose();
    // The file's own materials (and the looks made from them), not the shared clay or wireframe ones.
    const mats = o.userData.orig ? [o.userData.orig, ...Object.values(o.userData.looks || {})] : [].concat(o.material || []);
    for (const m of mats) {
      if (!m) continue;
      for (const v of Object.values(m)) if (v && v.isTexture) v.dispose();
      m.dispose();
    }
  });
}

// ---------- looks ----------
// Every mesh shows its base material for the current look; highlights are copies of it.
let look = "normal";
const clayMat = new THREE.MeshStandardMaterial({ color: 0xc9c9c9, roughness: 0.8, metalness: 0 });
const wireMat = new THREE.MeshBasicMaterial({ color: 0x9ec5ff, wireframe: true });
function baseMaterial(m) {
  if (look === "normal") return m.userData.orig;
  if (look === "clay") return clayMat;
  if (look === "wire") return wireMat;
  const cache = m.userData.looks || (m.userData.looks = {});
  return cache[look] || (cache[look] = makeLook(m, look));
}
/** The mesh's shape data for the current look (the weights look adds colors). */
const baseGeometry = (m) => (look === "weights" && m.userData.wgeom) || m.userData.geom;

function makeLook(m, l) {
  const o = m.userData.orig;
  const vc = !!(o.vertexColors && m.userData.geom.attributes.color);
  if (l === "xray") {
    const c = o.clone();
    c.transparent = true; c.opacity = 0.22; c.depthWrite = false;
    return c;
  }
  if (l === "color") return new THREE.MeshBasicMaterial({ color: o.color ? o.color.clone() : 0xffffff, map: o.map || null, vertexColors: vc, side: o.side });
  // glTF keeps roughness in the green channel and metal in the blue one of one picture.
  if (l === "rough") return channel(o.roughness == null ? 1 : o.roughness, o.roughnessMap, "g");
  if (l === "metal") return channel(o.metalness == null ? 0 : o.metalness, o.metalnessMap, "b");
  if (l === "normals") return new THREE.MeshNormalMaterial({ normalMap: o.normalMap || null, normalScale: o.normalScale ? o.normalScale.clone() : new THREE.Vector2(1, 1), side: o.side });
  if (l === "weights") return weights(m);
  return o;
}
function channel(factor, map, ch) {
  const mat = new THREE.MeshBasicMaterial({ color: new THREE.Color(factor, factor, factor), map: map || null });
  mat.onBeforeCompile = (s) => {
    s.fragmentShader = s.fragmentShader.replace("#include <map_fragment>",
      "#ifdef USE_MAP\n  diffuseColor.rgb *= vec3(texture2D(map, vMapUv)." + ch + ");\n#endif");
  };
  mat.customProgramCacheKey = () => "channel-" + ch;
  return mat;
}

// The engine's bone colors (render --source weights): 18 that are easy to tell
// apart, darker each time the list starts over.
const BONE_COLORS = [0xE6194B, 0x4363D8, 0x3CB44B, 0xFFE119, 0x911EB4, 0x42D4F4, 0xF58231, 0xF032E6, 0xBFEF45,
  0x800000, 0x469990, 0xFABED4, 0x000075, 0x9A6324, 0xDCBEFF, 0x808000, 0xAAFFC3, 0xFFD8B1];
function boneColor(i, out = new THREE.Color()) {
  return out.setHex(BONE_COLORS[i % BONE_COLORS.length]).multiplyScalar(Math.pow(0.6, Math.floor(i / BONE_COLORS.length)));
}
function weights(m) {
  const g0 = m.userData.geom, si = g0.attributes.skinIndex, sw = g0.attributes.skinWeight;
  if (m.isSkinnedMesh && si && sw) {
    // Each bone's color, mixed by its weight cubed: the strongest bone shows clearly.
    const n = si.count, col = new Float32Array(n * 3), c = new THREE.Color();
    const J = [si.getX.bind(si), si.getY.bind(si), si.getZ.bind(si), si.getW.bind(si)];
    const W = [sw.getX.bind(sw), sw.getY.bind(sw), sw.getZ.bind(sw), sw.getW.bind(sw)];
    for (let v = 0; v < n; v++) {
      let r = 0, gg = 0, b = 0, t = 0;
      for (let k = 0; k < 4; k++) {
        const w = Math.pow(Math.max(0, W[k](v)), 3);
        if (!w) continue;
        boneColor(J[k](v), c);
        r += c.r * w; gg += c.g * w; b += c.b * w; t += w;
      }
      if (t <= 0) { r = gg = b = 0.35; t = 1; }
      col[v * 3] = r / t; col[v * 3 + 1] = gg / t; col[v * 3 + 2] = b / t;
    }
    const g = g0.clone();
    g.setAttribute("color", new THREE.BufferAttribute(col, 3));
    m.userData.wgeom = g;
    return new THREE.MeshStandardMaterial({ vertexColors: true, roughness: 0.7 });
  }
  // An object on a bone takes that bone's color; anything else is gray.
  const path = ownerOf.get(m), o = info(path), color = new THREE.Color(0x595959);
  if (o && o.attach) {
    const parent = info(path.split("/").slice(0, -1).join("/"));
    const i = parent && parent.skeleton ? parent.skeleton.bones.findIndex((b) => b.name === o.attach) : -1;
    if (i >= 0) boneColor(i, color);
  }
  return new THREE.MeshStandardMaterial({ color, roughness: 0.7 });
}

function setLook(l) {
  look = l;
  for (const b of document.querySelectorAll("[data-look]")) b.classList.toggle("on", b.dataset.look === l);
  applySelection(false);
}

// ---------- highlight and markers ----------
// "glow": keep the look, add a glow. "flat": one strong color. "ghost": see-through.
function tint(meshes, color, how = "glow") {
  for (const m of meshes) {
    const c = baseMaterial(m).clone();
    if (how === "ghost") { c.transparent = true; c.opacity = 0.12; c.depthWrite = false; }
    else if (how === "flat" && c.color) {
      c.color.setHex(color); c.map = null;
      if (c.emissive) { c.emissive.setHex(color).multiplyScalar(0.25); c.emissiveMap = null; }
    } else if (c.emissive) { c.emissive.setHex(color); c.emissiveIntensity = 0.45; c.emissiveMap = null; }
    else if (c.color) c.color.setHex(color);
    if (tinted.has(m)) m.material.dispose();
    tinted.add(m);
    m.material = c;
  }
}
function resetMaterials() {
  for (const m of tinted) m.material.dispose();
  tinted.clear();
  for (const m of ownerOf.keys()) {
    m.material = baseMaterial(m);
    m.geometry = baseGeometry(m);
  }
}
const ownMaterial = (m) => m.userData.orig;

// ---------- cut ----------
// One clipping plane across the scene. Each mesh gets a "cap": the same mesh drawn
// from inside in a darker shade of its color, so a cut solid looks filled.
const cut = { axis: null, t: 0.5, flip: false };
const plane = new THREE.Plane(new THREE.Vector3(-1, 0, 0), 0);
const AXIS = { x: 0, y: 1, z: 2 };
let cutOutline = null, capsOn = false;
function setCut(axis) {
  cut.axis = axis;
  $("cut-b").classList.toggle("on", !!axis);
  $("cutbar").hidden = !axis;
  for (const b of document.querySelectorAll("#cutbar [data-axis]")) b.classList.toggle("on", b.dataset.axis === axis);
  updatePlane();
  applyClip();
}
function updatePlane() {
  if (cutOutline) { scene.remove(cutOutline); cutOutline.geometry.dispose(); cutOutline.material.dispose(); cutOutline = null; }
  if (!cut.axis || sceneBox.isEmpty()) return;
  const i = AXIS[cut.axis], j = (i + 1) % 3, k = (i + 2) % 3;
  const lo = sceneBox.min.getComponent(i), hi = sceneBox.max.getComponent(i), pad = (hi - lo) * 0.01;
  const pos = lo - pad + (hi - lo + 2 * pad) * cut.t;
  // Keeps the side below pos (above it when flipped).
  plane.normal.set(0, 0, 0).setComponent(i, cut.flip ? 1 : -1);
  plane.constant = cut.flip ? -pos : pos;
  const b = sceneBox.clone().expandByScalar(sceneSize * 0.02);
  const corner = (u, v) => { const p = new THREE.Vector3(); p.setComponent(i, pos); p.setComponent(j, u.getComponent(j)); p.setComponent(k, v.getComponent(k)); return p; };
  const g = new THREE.BufferGeometry().setFromPoints([corner(b.min, b.min), corner(b.max, b.min), corner(b.max, b.max), corner(b.min, b.max)]);
  const mat = onTop(new THREE.LineBasicMaterial({ color: 0xffd84d }));
  mat.opacity = 0.55;
  cutOutline = new THREE.LineLoop(g, mat);
  scene.add(cutOutline);
  $("cut-pos").textContent = cut.axis + " = " + fmtLen(pos);
}
function applyClip() {
  const planes = cut.axis ? [plane] : null;
  const set = (mat) => {
    if (!!(mat.clippingPlanes && mat.clippingPlanes.length) !== !!planes) mat.needsUpdate = true;
    mat.clippingPlanes = planes;
  };
  for (const m of ownerOf.keys()) set(m.material);
  set(clayMat);
  set(wireMat);
  if (cut.axis && look !== "wire" && model) { if (!capsOn) makeCaps(); }
  else removeCaps();
}
function makeCaps() {
  for (const m of ownerOf.keys()) {
    const o = m.userData.orig;
    // Darker than the outside: the same color, point colors and picture, at 55%.
    const color = o && o.color ? o.color.clone().multiplyScalar(0.55) : new THREE.Color(0x777777);
    const mat = new THREE.MeshBasicMaterial({ color, side: THREE.BackSide, clippingPlanes: [plane],
      vertexColors: !!(o && o.vertexColors && m.geometry.attributes.color), map: (o && o.map) || null });
    let cap;
    // A child of its mesh, so it moves (and hides) with it; a skinned one bends with the same bones.
    if (m.isSkinnedMesh) { cap = new THREE.SkinnedMesh(m.geometry, mat); cap.bind(m.skeleton, m.bindMatrix); }
    else cap = new THREE.Mesh(m.geometry, mat);
    cap.userData.cap = m;
    m.add(cap);
  }
  capsOn = true;
}
function removeCaps() {
  if (!capsOn) return;
  for (const m of ownerOf.keys()) for (const c of [...m.children]) if (c.userData.cap) { m.remove(c); c.material.dispose(); }
  capsOn = false;
}

// ---------- measure ----------
let measuring = false, pending = null;
const measures = []; // { a, b, el }
const measureGroup = new THREE.Group();
scene.add(measureGroup);
function setMeasuring(on) {
  measuring = on;
  pending = null;
  $("measure-b").classList.toggle("on", on);
  renderer.domElement.style.cursor = on ? "crosshair" : "";
  renderMeasures();
}
function renderMeasures() {
  for (const o of [...measureGroup.children]) { measureGroup.remove(o); o.geometry.dispose(); o.material.dispose(); }
  const dots = [];
  for (const m of measures) {
    const line = new THREE.Line(new THREE.BufferGeometry().setFromPoints([m.a, m.b]), onTop(new THREE.LineBasicMaterial({ color: 0xffd84d })));
    line.renderOrder = 12;
    measureGroup.add(line);
    dots.push(m.a, m.b);
  }
  if (pending) dots.push(pending);
  if (dots.length) {
    const p = new THREE.Points(new THREE.BufferGeometry().setFromPoints(dots), onTop(new THREE.PointsMaterial({ color: 0xffd84d, size: 8, sizeAttenuation: false })));
    p.renderOrder = 12;
    measureGroup.add(p);
  }
  $("labels").replaceChildren(...measures.map((m) => {
    const d = m.b.clone().sub(m.a);
    m.el = h("div", { class: "mlabel" }, fmtLen(d.length()),
      h("small", {}, "x " + fmtLen(Math.abs(d.x)) + " · y " + fmtLen(Math.abs(d.y)) + " · z " + fmtLen(Math.abs(d.z))));
    return m.el;
  }));
  $("measbar").hidden = !measuring && !measures.length;
  const n = measures.length ? measures.length + " measured" : "";
  $("meas-msg").textContent = measuring ? (pending ? "click the second point" : "click the first point") + (n ? " · " + n : "") : n;
  placeLabels();
}
function placeLabels() {
  const w = view.clientWidth, hh = view.clientHeight;
  for (const m of measures) {
    if (!m.el) continue;
    const p = m.a.clone().add(m.b).multiplyScalar(0.5).project(camera);
    m.el.style.display = p.z > 1 ? "none" : "";
    m.el.style.left = ((p.x * 0.5 + 0.5) * w) + "px";
    m.el.style.top = ((-p.y * 0.5 + 0.5) * hh) + "px";
  }
}

function onTop(mat) { mat.depthTest = false; mat.transparent = true; return mat; }
function clearOverlay() {
  for (const o of [...overlay.children]) {
    overlay.remove(o);
    o.traverse((x) => { if (x.geometry) x.geometry.dispose(); if (x.material) x.material.dispose(); });
  }
}
function addBox(box, color, opacity = 0.9) {
  if (box.isEmpty()) return;
  const helper = new THREE.Box3Helper(box, color);
  onTop(helper.material).opacity = opacity;
  helper.renderOrder = 10;
  overlay.add(helper);
}
function addDots(points, color) {
  const g = new THREE.BufferGeometry().setFromPoints(points.map((p) => new THREE.Vector3(...p)));
  const dots = new THREE.Points(g, onTop(new THREE.PointsMaterial({ color, size: 9, sizeAttenuation: false })));
  dots.renderOrder = 11;
  overlay.add(dots);
}
function addLine(a, b, color) {
  const g = new THREE.BufferGeometry().setFromPoints([new THREE.Vector3(...a), new THREE.Vector3(...b)]);
  const line = new THREE.Line(g, onTop(new THREE.LineBasicMaterial({ color })));
  line.renderOrder = 11;
  overlay.add(line);
}
function addArrow(from, length, color) {
  const arrow = new THREE.ArrowHelper(new THREE.Vector3(0, -1, 0), from, Math.max(length, 1e-6), color, Math.min(length * 0.3, sceneSize / 30), Math.min(length * 0.2, sceneSize / 50));
  arrow.traverse((x) => { if (x.material) onTop(x.material); x.renderOrder = 11; });
  overlay.add(arrow);
}

// ---------- facts ----------
function info(path) {
  if (!facts || !facts.inspect) return null;
  return facts.inspect.objects.find((o) => o.path === path) || null;
}
function objectPaths() {
  if (facts && facts.inspect) return facts.inspect.objects.map((o) => o.path);
  return glbPaths;
}

function problems() {
  const list = [];
  if (!facts) return list;
  const c = facts.check, r = facts.inspect;
  const short = (t) => (t.length > 90 ? t.slice(0, 88) + "..." : t);
  if (c) {
    for (const o of c.overlaps) list.push({ key: "o:" + o.a + "|" + o.b, tag: "overlap", cls: "bad", names: [o.a, o.b], text: o.a + " and " + o.b, d: fmtLen(o.thickness) + " deep", says: o.says, dots: [o.deepest], region: o.region });
    for (const o of c.floating) list.push({ key: "f:" + o.object, tag: "floating", cls: "bad", names: o.objects, text: o.objects.join(", "), d: "falls " + fmtLen(o.drop) + " onto " + (o.onto || "the ground"), says: o.says, drop: o.drop });
    for (const o of c.belowGround) list.push({ key: "b:" + o.object, tag: "below ground", cls: "bad", names: [o.object], text: o.object, d: "top at " + fmtLen(o.top), says: o.says });
    for (const o of c.nearMisses) list.push({ key: "n:" + o.a + "|" + o.b, tag: "almost touch", cls: "warn", names: [o.a, o.b], text: o.a + " and " + o.b, d: fmtLen(o.gap.gap) + " apart", says: o.says, dots: [o.gap.pointA, o.gap.pointB].filter(Boolean), gap: o.gap.gap });
  }
  if (r) {
    // A warning on several objects is one problem naming them all.
    const shared = new Set((r.repeated || []).flatMap((g) => g.items.map((it) => it[0] + ":" + it[1])));
    for (const g of r.repeated || []) list.push({ key: "r:" + g.objects.join("|") + ":" + g.says.length, tag: "warning", cls: "warn", names: g.objects, text: g.objects.length + " objects", d: short(g.says), says: g.says });
    r.objects.forEach((o, oi) => o.warnings.forEach((w, i) => { if (!shared.has(oi + ":" + i)) list.push({ key: "w:" + o.path + ":" + i, tag: "warning", cls: "warn", names: [o.path], text: o.path, d: short(w), says: w }); }));
  }
  if (c) for (const o of c.nestedOverlaps) list.push({ key: "c:" + o.a + "|" + o.b, tag: "child overlap", cls: "info", nested: true, names: [o.a, o.b], text: o.a + " and " + o.b, d: fmtLen(o.thickness) + " deep", says: o.says, dots: [o.deepest], region: o.region });
  return list;
}

// ---------- selection ----------
function select(s, fly) {
  selected = s;
  applySelection(fly);
}
function applySelection(fly) {
  resetMaterials();
  clearOverlay();
  focusBox = null;
  if (selected && selected.kind === "object") {
    const path = selected.path;
    tint(meshesFor(path), COLOR.sel);
    const box = objBox(path);
    focusBox = box;
    addBox(box, 0xffd84d);
    const o = info(path);
    // Pieces after the largest (pink), and hollow spaces sealed inside (light blue).
    if (o) o.pieceList.forEach((p, i) => {
      if (!p.worldBounds || (i === 0 && !p.hollow)) return;
      if (p.hollow || o.pieces > 1) addBox(boxFrom(p.worldBounds), p.hollow ? 0x4dd0ff : 0xff4dff, 0.8);
    });
    if (selected.point) addDots([selected.point], 0xffffff);
    if (fly) flyTo(box);
  } else if (selected && selected.kind === "problem") {
    const p = selected.p;
    const involved = new Set();
    p.names.forEach((n, i) => { const ms = meshesFor(n); ms.forEach((m) => involved.add(m)); tint(ms, i === 0 ? COLOR.a : COLOR.b, "flat"); });
    tint([...ownerOf.keys()].filter((m) => !involved.has(m)), 0, "ghost");
    const focus = new THREE.Box3();
    if (p.region) { const b = boxFrom(p.region); addBox(b, 0xff3b30); focus.union(b); }
    if (p.dots && p.dots.length) {
      addDots(p.dots, 0xffffff);
      if (p.dots.length === 2) addLine(p.dots[0], p.dots[1], 0xffffff);
      const b = new THREE.Box3().setFromPoints(p.dots.map((d) => new THREE.Vector3(...d)));
      b.expandByScalar(Math.max((p.gap || 0) * 4, sceneSize * 0.03));
      focus.union(b);
    }
    const all = new THREE.Box3();
    for (const n of p.names) all.union(objBox(n));
    if (p.drop != null && !all.isEmpty()) {
      const c = all.getCenter(new THREE.Vector3());
      addArrow(new THREE.Vector3(c.x, all.min.y, c.z), p.drop, 0xff3b30);
      all.expandByPoint(new THREE.Vector3(c.x, all.min.y - p.drop, c.z));
    }
    if (focus.isEmpty()) focus.union(all);
    focusBox = focus;
    if (fly) flyTo(focus);
  }
  applyClip();
  renderPanel();
  renderCard();
}

function setHidden(path, hide) {
  const own = meshesOf.get(path);
  const paths = own && own.length ? [path] : [...meshesOf.keys()].filter((p) => p.startsWith(path + "/"));
  for (const p of [path, ...paths]) hide ? hidden.add(p) : hidden.delete(p);
  applyHidden();
  renderPanel();
  renderCard();
}
function applyHidden() {
  for (const [p, ms] of meshesOf) for (const m of ms) m.visible = !hidden.has(p) && lodShows(m);
}

// ---------- bones, poses, detail, collision ----------
let pose = "rest", showBones = false, posing = false;
const boneGroup = new THREE.Group();
scene.add(boneGroup);
let boneLabels = [];
function skeletons() {
  return facts && facts.inspect ? facts.inspect.objects.filter((o) => o.skeleton) : [];
}
function renderBones() {
  for (const o of [...boneGroup.children]) { boneGroup.remove(o); o.geometry.dispose(); o.material.dispose(); }
  boneLabels = [];
  $("bonelabels").replaceChildren();
  // The bones come from inspect, in the rest pose.
  if (!showBones || pose !== "rest") return;
  const pos = [], cols = [], heads = [], headCols = [], c = new THREE.Color();
  const all = skeletons().flatMap((o) => o.skeleton.bones.map((b, i) => ({ b, i })));
  for (const { b, i } of all) {
    boneColor(i, c);
    pos.push(...b.head, ...b.tail);
    cols.push(c.r, c.g, c.b, c.r, c.g, c.b);
    heads.push(...b.head);
    headCols.push(c.r, c.g, c.b);
  }
  if (!all.length) return;
  const lg = new THREE.BufferGeometry();
  lg.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  lg.setAttribute("color", new THREE.Float32BufferAttribute(cols, 3));
  const lines = new THREE.LineSegments(lg, onTop(new THREE.LineBasicMaterial({ vertexColors: true })));
  const pg = new THREE.BufferGeometry();
  pg.setAttribute("position", new THREE.Float32BufferAttribute(heads, 3));
  pg.setAttribute("color", new THREE.Float32BufferAttribute(headCols, 3));
  const dots = new THREE.Points(pg, onTop(new THREE.PointsMaterial({ vertexColors: true, size: 9, sizeAttenuation: false })));
  lines.renderOrder = dots.renderOrder = 13;
  boneGroup.add(lines, dots);
  // Names, unless there are so many they would cover the model.
  if (all.length <= 40) {
    for (const { b } of all) {
      const el = h("div", { class: "blabel" }, b.name);
      boneLabels.push({ el, at: new THREE.Vector3(...b.head).lerp(new THREE.Vector3(...b.tail), 0.5) });
    }
    $("bonelabels").replaceChildren(...boneLabels.map((l) => l.el));
  }
}
function placeBoneLabels() {
  const w = view.clientWidth, hh = view.clientHeight;
  for (const l of boneLabels) {
    const p = l.at.clone().project(camera);
    l.el.style.display = p.z > 1 ? "none" : "";
    l.el.style.left = ((p.x * 0.5 + 0.5) * w) + "px";
    l.el.style.top = ((-p.y * 0.5 + 0.5) * hh) + "px";
  }
}
function setPose(p) {
  pose = p;
  renderTools();
  renderBones();
  if (shown >= 0) load(shown);
}

/** The toolbar groups that depend on the model: poses, detail levels, collision. */
function renderTools() {
  const skel = skeletons();
  $("rig").hidden = !skel.length;
  const names = ["rest", ...new Set(skel.flatMap((o) => o.skeleton.poses))];
  if (!names.includes(pose)) pose = "rest";
  $("pose-btns").replaceChildren(...names.map((n) => h("button", { class: n === pose ? "on" : "", onclick: () => setPose(n) }, n)));
  const bb = $("bones-b");
  bb.classList.toggle("on", showBones && pose === "rest");
  bb.disabled = pose !== "rest";
  bb.title = pose === "rest" ? "B" : "bones show in the rest pose only";
  $("rig-msg").textContent = posing ? "posing..." : "";

  $("lodbar").hidden = lodMax === 0;
  const levels = Array.from({ length: lodMax + 1 }, (_, i) => i);
  $("lod-btns").replaceChildren(...levels.map((i) => h("button", { class: i === detail ? "on" : "", onclick: () => { detail = i; applyHidden(); renderTools(); } }, i === 0 ? "full" : "LOD " + i)));
  const r = facts && facts.inspect;
  if (r) {
    const tris = r.objects.reduce((s, o) => s + (detail === 0 || !(o.lods && o.lods.length) ? o.triangles : o.lods[Math.min(detail, o.lods.length) - 1]), 0);
    $("lod-msg").textContent = fmtInt(tris) + " triangles";
  }

  $("colbar").hidden = !colliders.length;
  $("col-b").classList.toggle("on", showCol);
}

// ---------- panel ----------
function renderPanel() {
  const r = facts && facts.inspect;
  const stale = facts && facts.version !== shown;
  $("sum").textContent = r
    ? r.objectCount + " objects · " + fmtInt(r.triangles) + " triangles · " + (r.sceneBounds ? fmtSize(r.sceneBounds.size) : "empty")
    : model ? "reading the facts..." : "";

  // Problems
  const probs = $("probs");
  probs.replaceChildren();
  probs.className = "";
  if (!facts) {
    probs.className = "muted";
    probs.textContent = model ? "checking the model..." : "waiting for the first build...";
  } else {
    const list = problems();
    const main = list.filter((p) => !p.nested), nested = list.filter((p) => p.nested);
    $("probs-h").textContent = "Problems (" + main.length + ")" + (stale ? " · updating..." : "");
    const row = (p) => {
      const isSel = selected && selected.kind === "problem" && selected.p.key === p.key;
      return h("div", { class: "row prob" + (isSel ? " sel" : ""), onclick: () => select({ kind: "problem", p }, true) },
        h("span", { class: "tag " + p.cls }, p.tag),
        h("div", { class: "what" }, p.text, h("div", { class: "d" }, p.d)));
    };
    if (!main.length) probs.append(h("div", { class: "muted", style: "padding:0 12px" }, "none found"));
    probs.append(...main.map(row));
    if (nested.length) {
      const d = h("details", {}, h("summary", {}, nested.length + " child overlap" + (nested.length > 1 ? "s" : "") + " (often on purpose: eyes in a head)"), ...nested.map(row));
      if (selected && selected.kind === "problem" && selected.p.nested) d.open = true;
      probs.append(d);
    }
    for (const e of facts.errors) probs.append(h("div", { class: "muted", style: "padding:4px 12px;color:var(--bad)" }, e));
  }

  // Objects
  const objs = $("objs");
  objs.replaceChildren();
  const paths = objectPaths();
  $("objs-h").textContent = "Objects (" + paths.length + ")";
  const hits = new Set(selected && selected.kind === "problem" ? selected.p.names : []);
  for (const path of paths) {
    const depth = path.split("/").length - 1, name = path.split("/").pop();
    const o = info(path);
    const own = meshesOf.get(path);
    const group = !(own && own.length);
    const isHidden = group ? [...meshesOf.keys()].some((p) => p.startsWith(path + "/")) && [...meshesOf.keys()].filter((p) => p.startsWith(path + "/")).every((p) => hidden.has(p)) : hidden.has(path);
    const warn = o && o.warnings.length ? h("span", { class: "tag warn", title: o.warnings.length + " warning(s)" }, "!") : null;
    const cls = "row" + (selected && selected.kind === "object" && selected.path === path ? " sel" : "") + (hits.has(path) ? " hit" : "") + (isHidden ? " hidden" : "");
    objs.append(h("div", { class: cls, style: "padding-left:" + (12 + depth * 16) + "px", onclick: () => select({ kind: "object", path }, true) },
      h("span", { class: "eye", title: isHidden ? "show" : "hide", onclick: (e) => { e.stopPropagation(); setHidden(path, !isHidden); } }, isHidden ? "◌" : "●"),
      h("span", { class: "name" }, name),
      warn,
      h("span", { class: "n" }, group ? "group" : o ? fmtInt(o.triangles) : "")));
  }
}

// ---------- card ----------
function link(path) { return h("a", { onclick: () => select({ kind: "object", path }, true) }, path); }
function tr(k, ...v) { return h("tr", {}, h("td", {}, k), h("td", {}, ...v)); }

function renderCard() {
  const card = $("card");
  card.replaceChildren();
  if (!selected) { card.style.display = "none"; return; }
  card.style.display = "block";
  const close = h("span", { class: "x", title: "clear (Esc)", onclick: () => select(null) }, "✕");
  if (selected.kind === "problem") {
    const p = selected.p;
    card.append(close, h("h3", {}, p.tag), h("div", { class: "says" }, p.says));
    const t = h("table", {});
    p.names.forEach((n, i) => t.append(tr(i === 0 ? "pink" : "orange", link(n))));
    card.append(t);
    return;
  }
  const path = selected.path, o = info(path);
  card.append(close, h("h3", {}, path));
  const own = meshesOf.get(path), mine = new Set(meshesFor(path));
  const isHidden = own && own.length ? hidden.has(path) : false;
  const others = [...meshesOf.keys()].filter((p) => !meshesOf.get(p).some((m) => mine.has(m)));
  card.append(h("div", { class: "btns" },
    h("button", { onclick: () => setHidden(path, !isHidden) }, isHidden ? "show" : "hide"),
    h("button", { onclick: () => { for (const p of others) hidden.add(p); for (const [p, ms] of meshesOf) if (ms.some((m) => mine.has(m))) hidden.delete(p); applyHidden(); renderPanel(); renderCard(); } }, "show only this"),
    h("button", { onclick: () => { hidden.clear(); applyHidden(); renderPanel(); renderCard(); } }, "show all")));
  const t = h("table", {});
  if (selected.point) {
    t.append(tr("clicked at", fmtPt(selected.point)));
    if (selected.material) t.append(tr("material", selected.material));
  }
  if (!o) {
    const b = boxOf(meshesFor(path));
    if (!b.isEmpty()) t.append(tr("size", fmtSize(b.getSize(new THREE.Vector3()).toArray())));
    card.append(t, h("div", { class: "muted", style: "margin-top:6px" }, facts ? "no facts for this object" : "reading the facts..."));
    return;
  }
  const wb = o.worldBounds;
  if (wb) { t.append(tr("size", fmtSize(wb.size))); t.append(tr("center", fmtPt(wb.center))); }
  t.append(tr("triangles", fmtInt(o.triangles) + " (" + fmtInt(o.vertices) + " points)"));
  const mats = Object.entries(o.materials);
  if (mats.length) t.append(tr("materials", h("div", {}, ...mats.map(([k, v]) => h("div", {}, k + " ", h("span", { class: "muted" }, fmtInt(v)))))));
  if (o.paints && o.paints.length) t.append(tr("paints", o.paints.join(", ")));
  if (o.volume) t.append(tr("volume", fmtVol(o.volume)));
  t.append(tr("pieces", String(o.pieces) + (o.pieces > 1 ? " (pink boxes)" : "")));
  if (o.hollowSpaces) t.append(tr("hollow spaces", o.hollowSpaces + " (blue boxes)"));
  if (o.openEdges) t.append(tr("open edges", fmtInt(o.openEdges) + " (holes)"));
  if (o.nonManifoldEdges) t.append(tr("bad edges", fmtInt(o.nonManifoldEdges) + " (shared by 3+ triangles)"));
  t.append(tr("voxel", fmtLen(o.voxelSize)));
  if (o.parts && o.parts.length) t.append(tr("parts", o.parts.slice(0, 30).map((p) => p.name).join(", ") + (o.parts.length > 30 ? " ..." : "")));
  if (o.skeleton) t.append(tr("skeleton", o.skeleton.bones.length + " bones" + (o.skeleton.poses.length ? "; poses: " + o.skeleton.poses.join(", ") : "")));
  if (o.attach) t.append(tr("follows bone", o.attach));
  if (o.layers && o.layers.length) {
    // Per material: how much of it each layer covers (from about 2000 sampled spots).
    const byMat = new Map();
    for (const l of o.layers) byMat.set(l.material, [...(byMat.get(l.material) || []), l]);
    const pct = (c) => (c <= 0 ? "none found" : c < 0.01 ? "<1%" : Math.round(c * 100) + "%");
    t.append(tr("layers", h("div", {}, ...[...byMat].map(([mat, ls]) =>
      h("div", {}, mat + ": ", h("span", { class: "muted" }, ls.map((l) => l.layer + " " + pct(l.covers)).join(", ")))))));
  }
  if (o.lods && o.lods.length) t.append(tr("LODs", o.lods.map(fmtInt).join(" / ") + " triangles"));
  if (o.collision) t.append(tr("collision", o.collision.shape + " (fills " + Math.round(o.collision.fill * 100) + "%)"));
  if (o.symmetry) t.append(tr("mirror-same", Math.round(o.symmetry.same * 100) + "%" + (o.symmetry.sticksOutAt ? " (sticks out at " + o.symmetry.sticksOutAt + ")" : "")));
  if (o.realSize) t.append(tr("real size", "a " + o.realSize.thing + " is usually " + fmtLen(o.realSize.usual[0]) + " to " + fmtLen(o.realSize.usual[1]) + "; this one is " + fmtLen(o.realSize.longest)));
  card.append(t);
  for (const w of o.warnings) card.append(h("div", { class: "warnline" }, "⚠ " + w));
}

// ---------- picking ----------
const ray = new THREE.Raycaster();
let down = null;
renderer.domElement.addEventListener("pointerdown", (e) => { down = { x: e.clientX, y: e.clientY, b: e.button }; });
renderer.domElement.addEventListener("pointerup", (e) => {
  if (!down || down.b !== 0 || Math.hypot(e.clientX - down.x, e.clientY - down.y) > 4 || !model) return;
  const rect = renderer.domElement.getBoundingClientRect();
  ray.setFromCamera(new THREE.Vector2(((e.clientX - rect.left) / rect.width) * 2 - 1, -((e.clientY - rect.top) / rect.height) * 2 + 1), camera);
  const seen = (o) => { for (let p = o; p; p = p.parent) if (!p.visible) return false; return true; };
  // Skip what the cut takes away. A cap hit means the cut face was clicked:
  // the spot is where the ray meets the cut.
  const hit = ray.intersectObject(model, true).find((x) => x.object.isMesh && seen(x.object) && !(cut.axis && plane.distanceToPoint(x.point) < 0));
  if (!hit) { if (!measuring) select(null); return; }
  let mesh = hit.object, point = hit.point.clone();
  if (mesh.userData.cap) {
    mesh = mesh.userData.cap;
    ray.ray.intersectPlane(plane, point);
  }
  if (measuring) {
    if (!pending) pending = point;
    else { measures.push({ a: pending, b: point }); pending = null; }
    renderMeasures();
    return;
  }
  const mat = ownMaterial(mesh);
  select({ kind: "object", path: ownerOf.get(mesh), point: point.toArray(), material: mat && mat.name }, false);
});

// ---------- buttons ----------
const VIEWS = { front: [0, 0, 1], back: [0, 0, -1], right: [1, 0, 0], left: [-1, 0, 0], top: [0, 1, 1e-4], bottom: [0, -1, -1e-4], iso: [1, 0.75, 1.4] };
for (const b of document.querySelectorAll("[data-look]")) b.onclick = () => setLook(b.dataset.look);
function toggleBones() { if (pose !== "rest") return; showBones = !showBones; renderTools(); renderBones(); }
$("bones-b").onclick = toggleBones;
$("col-b").onclick = () => { showCol = !showCol; for (const c of colliders) c.visible = showCol; renderTools(); };
for (const b of document.querySelectorAll("#views button"))
  b.onclick = () => flyTo(focusBox && !focusBox.isEmpty() ? focusBox : sceneBox, true, new THREE.Vector3(...VIEWS[b.dataset.view]));
$("measure-b").onclick = () => setMeasuring(!measuring);
$("meas-clear").onclick = () => { measures.length = 0; pending = null; renderMeasures(); };
$("cut-b").onclick = () => setCut(cut.axis ? null : "x");
for (const b of document.querySelectorAll("#cutbar [data-axis]")) b.onclick = () => setCut(b.dataset.axis);
$("cut-t").oninput = (e) => { cut.t = e.target.value / 1000; updatePlane(); };
$("cut-flip").onclick = () => { cut.flip = !cut.flip; $("cut-flip").classList.toggle("on", cut.flip); updatePlane(); };

addEventListener("keydown", (e) => {
  if (e.ctrlKey || e.metaKey || e.altKey || e.target.closest("input,textarea")) return;
  const k = e.key.toLowerCase();
  if (k === "f") {
    if (selected) applySelection(true); else frameAll();
  } else if (k === "m") setMeasuring(!measuring);
  else if (k === "b") toggleBones();
  else if (k === "c") setCut(cut.axis ? null : "x");
  else if (k === "escape") {
    if (measuring && pending) { pending = null; renderMeasures(); }
    else if (measuring) setMeasuring(false);
    else select(null);
  }
  else if (k === "h" && selected && selected.kind === "object") {
    const own = meshesOf.get(selected.path);
    const isHidden = own && own.length ? hidden.has(selected.path) : false;
    setHidden(selected.path, !isHidden);
  }
});

// ---------- loading ----------
async function load(version) {
  wanted = version;
  if (loading) return;
  loading = true;
  try {
    while (shown !== wanted || shownPose !== pose) {
      const v = wanted, p = pose;
      // A pose is the model built again, frozen in that pose (build --pose).
      posing = p !== "rest";
      renderTools();
      const res = await fetch(p === "rest" ? "/model.glb?v=" + v : "/pose.glb?pose=" + encodeURIComponent(p) + "&v=" + v);
      posing = false;
      if (!res.ok) {
        const msg = await res.text();
        if (p === "rest") throw new Error(msg);
        $("err").textContent = "could not show the pose " + p + ":\n" + msg;
        $("err").style.display = "block";
        pose = "rest";
        renderTools();
        continue;
      }
      const buf = await res.arrayBuffer();
      if (v !== wanted || p !== pose) continue; // asked for something else meanwhile
      const gltf = await loader.parseAsync(buf, "");
      const first = !model;
      removeCaps();
      if (model) { scene.remove(model); dispose(model); }
      model = gltf.scene;
      scene.add(model);
      mapObjects(gltf);
      await addLods(gltf);
      await addColliders(gltf);
      shown = v;
      shownPose = p;
      fitScene();
      updatePlane();
      applyHidden();
      renderTools();
      renderBones();
      if (selected && selected.kind === "object" && !meshesFor(selected.path).length && !glbPaths.includes(selected.path)) selected = null;
      applySelection(false);
      if (first) frameAll(); // later builds keep your view
    }
  } catch (e) {
    $("err").textContent = "could not show the model: " + ((e && e.message) || e);
    $("err").style.display = "block";
  }
  posing = false;
  loading = false;
  renderTools();
}

async function loadFacts(version) {
  factsWanted = version;
  try {
    const f = await (await fetch("/facts.json?v=" + version)).json();
    if (f.version < factsWanted) return;
    facts = f;
    // The weights look of objects on bones depends on the facts.
    for (const m of ownerOf.keys()) {
      const w = m.userData.looks && m.userData.looks.weights;
      if (w && !m.userData.wgeom) { w.dispose(); delete m.userData.looks.weights; }
    }
    renderTools();
    renderBones();
    // Keep a selected problem if it is still there (same kind, same objects).
    if (selected && selected.kind === "problem") {
      const same = problems().find((p) => p.key === selected.p.key);
      selected = same ? { kind: "problem", p: same } : null;
    }
    applySelection(false);
  } catch (e) {
    console.error(e);
  }
}

const events = new EventSource("/events");
events.addEventListener("build", (e) => {
  const s = JSON.parse(e.data);
  if (s.state === "building") status("building", "building...");
  if (s.state === "ok") {
    status("ok", "built in " + (s.ms / 1000).toFixed(1) + "s, " + s.kb + " KB");
    $("err").style.display = "none";
    if (s.version !== shown) load(s.version);
  }
  if (s.state === "error") {
    status("error", "build failed" + (model ? " (showing the last good one)" : ""));
    $("err").textContent = s.message;
    $("err").style.display = "block";
    if (s.version > 0 && s.version !== shown) load(s.version);
  }
  renderPanel();
});
events.addEventListener("facts", (e) => loadFacts(JSON.parse(e.data).version));
events.onerror = () => status("lost", "lost the connection (is codeto3d view still running?)");

renderer.setAnimationLoop(() => {
  if (anim) {
    const k = Math.min(1, (performance.now() - anim.t0) / 450), s = k < 0.5 ? 2 * k * k : 1 - Math.pow(-2 * k + 2, 2) / 2;
    camera.position.lerpVectors(anim.fromP, anim.toP, s);
    controls.target.lerpVectors(anim.fromT, anim.toT, s);
    if (k === 1) anim = null;
  }
  controls.update();
  renderer.render(scene, camera);
  if (measures.length) placeLabels();
  if (boneLabels.length) placeBoneLabels();
});
renderPanel();
`;
