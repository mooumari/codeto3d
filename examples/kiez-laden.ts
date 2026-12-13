// "Mein Kiez-Laden": a small corner shop diorama, built from a reference picture.
// Everything here is plain primitives; shelves, products, plants and people are
// ordinary functions in this file. Meters, Y up, the shop's open side faces +Z/+X.
import {
  box, capsule, cone, cylinder, ellipsoid, group, material, object, random, scene, smoothUnion,
  sphere, subtract, text, torus, tube, union,
  type Shape, type Vec3,
} from "codeto3d";

const rnd = random(7);
const U = (...s: Shape[]): Shape => (s.length === 1 ? s[0] : union(...s));
const pick = <T>(a: T[]): T => a[Math.floor(rnd(0, a.length - 0.001))];

// ---------- materials ----------
const wood = material({ name: "wood", color: "#c98b52", roughness: 0.75 });
const woodTop = material({ name: "wood_top", color: "#e2b47c", roughness: 0.7 });
const woodDark = material({ name: "wood_dark", color: "#6b4230", roughness: 0.7 });
const wallM = material({ name: "wall", color: "#f2dccf", roughness: 0.95 });
const floorM = material({ name: "floor", color: "#dcd2d6", roughness: 0.55 });
const glass = material({ name: "glass", color: "#d4ecf7", roughness: 0.05, opacity: 0.15 });
const metal = material({ name: "metal", color: "#9aa6b2", metallic: 0.7, roughness: 0.35 });
const plastic = material({ name: "plastic", roughness: 0.35 });
const cloth = material({ name: "cloth", roughness: 0.9 });
const skin = material({ name: "skin", color: "#f3c6a0", roughness: 0.6 });
const glow = material({ name: "lamp", color: "#fff3c4", emissive: "#ffe9a8", emissiveStrength: 2 });
const fridgeLight = material({ name: "fridge_light", color: "#f2f9ff", emissive: "#e6f4ff", emissiveStrength: 0.35 });
const cream = "#f7ead0";

// ---------- small helpers ----------
/** Raised letters on a board front. Board centered at origin, front at z = d/2. */
function sign(label: string, w: number, h: number, size: number, opts: { board?: string; ink?: string; d?: number } = {}): Shape {
  const d = opts.d ?? 0.05;
  const board = box([w, h, d], 0.012).color(opts.board ?? "#6b4230").material(woodDark);
  const lines = label.split("\n").length;
  const letters = text(label, { height: size, weight: 0.15, depth: 0.012 })
    .move(0, (lines - 1) * size * 0.75 - size / 2, d / 2)
    .color(opts.ink ?? cream);
  return union(board, letters);
}

/** Items spread evenly along X over `width`, each made by `make(i)` and sitting on y = 0. */
function row(width: number, n: number, make: (i: number) => Shape): Shape {
  const step = width / n;
  return U(...Array.from({ length: n }, (_, i) => make(i).move(-width / 2 + step * (i + 0.5), 0, 0)));
}

// ---------- products (each sits on y = 0, centered) ----------
function bottle(r: number, h: number, body: string, cap: string, label?: string): Shape {
  let b = union(
    cylinder(r, h * 0.62, r * 0.25).move(0, h * 0.31, 0),
    cone(r, r * 0.42, h * 0.22).move(0, h * 0.72, 0),
    cylinder(r * 0.46, h * 0.1).move(0, h * 0.88, 0).color(cap),
  ).color(body);
  if (label) b = b.paint(cylinder(r * 1.3, h * 0.22).move(0, h * 0.34, 0).color(label));
  return b.material(plastic);
}
const jar = (r: number, h: number, c: string, lid: string) =>
  union(cylinder(r, h, r * 0.2).move(0, h / 2, 0).color(c), cylinder(r * 1.05, h * 0.18, 0.003).move(0, h * 1.02, 0).color(lid))
    .paint(cylinder(r * 1.2, h * 0.35).move(0, h * 0.45, 0).color("#fbf3e4"));
const carton = (w: number, h: number, d: number, c: string, band = "#ffffff") =>
  box([w, h, d], 0.004).move(0, h / 2, 0).color(c).paint(box([w * 1.2, h * 0.22, d * 1.2]).move(0, h * 0.62, 0).color(band));
const can = (r: number, h: number, c: string) =>
  cylinder(r, h, r * 0.12).move(0, h / 2, 0).color(c).paint(cylinder(r * 1.2, h * 0.12).move(0, h * 0.97, 0).color("#c9ced4"));

// ---------- shelves ----------
/** A wall shelf facing +Z, centered on x, back at z = -d/2, standing on y = 0. */
function shelf(w: number, h: number, d: number, levels: number[], fill: (i: number, width: number) => Shape | null): Shape {
  const t = 0.045;
  const parts: Shape[] = [
    box([t, h, d], 0.01).move(-w / 2 + t / 2, h / 2, 0),
    box([t, h, d], 0.01).move(w / 2 - t / 2, h / 2, 0),
    box([w, h, 0.02]).move(0, h / 2, -d / 2 + 0.01).color("#d9a46c"),
    box([w, 0.1, d], 0.01).move(0, 0.05, 0),
    box([w + 0.04, 0.04, d + 0.03], 0.01).move(0, h, 0.0).material(woodTop),
  ];
  levels.forEach((y, i) => {
    parts.push(box([w - 2 * t, 0.03, d], 0.006).move(0, y, 0).material(woodTop));
    const f = fill(i, w - 2 * t - 0.06);
    if (f) parts.push(f.move(0, y + 0.015, 0.02));
  });
  return U(...parts).material(wood);
}

const dryGoods = (i: number, w: number) => {
  if (i === 0) return row(w, 7, (k) => jar(0.045, 0.11, pick(["#e9b44c", "#c2512f", "#8b5a2b", "#e8d7a8"]), pick(["#c0392b", "#f1c40f", "#3b6fb6"])));
  if (i === 1) return row(w, 6, (k) => carton(0.13, 0.2 + rnd(0, 0.06), 0.09, pick(["#3d74c4", "#f0c419", "#d9532c", "#5aa05a", "#e8e0cf"])));
  if (i === 2) return row(w, 7, (k) => k % 2 ? can(0.04, 0.11, pick(["#d24b3e", "#e9a23b", "#4a8fd1"])) : jar(0.042, 0.12, "#f1e0b0", "#c0392b"));
  return row(w, 5, (k) => carton(0.16, 0.13, 0.1, pick(["#eed9a5", "#f4f1ea", "#e7b75a"]), "#c0392b"));
};
const drinks = (i: number, w: number) => {
  const kinds = [
    () => bottle(0.036, 0.25, "#cfe6f7", "#2f7fd1", "#3a8fe0"),  // water
    () => bottle(0.036, 0.24, "#f29b26", "#f7f7f7", "#f6d04d"),  // orange juice
    () => bottle(0.033, 0.26, "#3a1d14", "#d32f2f", "#d32f2f"),  // cola
    () => bottle(0.033, 0.26, "#3f9a4a", "#e8e8e8", "#f1e7c4"),  // green
  ];
  return row(w, 9, (k) => kinds[(k + i) % 4]());
};
const breads = (i: number, w: number) => {
  const score = (n: number, len: number) => U(...Array.from({ length: n }, (_, k) => box([0.014, 0.3, len]).rotate(0, 35, 0).move((k - (n - 1) / 2) * 0.05, 0.15, 0))).color("#f2d7a0");
  const loaf = () => ellipsoid([0.13, 0.085, 0.1]).move(0, 0.07, 0).color(pick(["#c9853f", "#b8722f", "#d69a52"])).paint(score(3, 0.25));
  const round = () => sphere(0.1).scale([1, 0.7, 1]).move(0, 0.06, 0).color(pick(["#a8642a", "#c27c38"]))
    .paint(U(box([0.3, 0.3, 0.014]).rotate(0, 45, 0), box([0.3, 0.3, 0.014]).rotate(0, -45, 0)).move(0, 0.15, 0).color("#e8c48a"));
  const baguette = (a: number) => capsule([-0.2, 0, 0], [0.2, 0, 0], 0.04).color("#d5934a").paint(score(5, 0.12)).rotate(0, 0, a);
  const roll = () => sphere(0.05).scale([1.1, 0.75, 1]).move(0, 0.035, 0).color(pick(["#d8964c", "#c98436"]));
  const basket = (inner: Shape) => union(subtract(box([0.36, 0.12, 0.3], 0.02), box([0.32, 0.2, 0.26]).move(0, 0.115, 0)).move(0, 0.06, 0).color("#b98a50"), inner.move(0, 0.06, 0));
  if (i === 0) return row(w, 4, () => basket(grid(0.26, 0.2, 3, 2, roll)));
  if (i === 1) return row(w, 5, () => round());
  if (i === 2) return row(w, 3, (k) => U(baguette(8).move(0, 0.05, -0.07), baguette(-6).move(0.02, 0.06, 0), baguette(12).move(-0.02, 0.06, 0.07)));
  return row(w, 5, () => loaf().rotate(0, rnd(-15, 15), 0));
};
const household = (i: number, w: number) => {
  if (i === 0) return row(w, 4, () => carton(0.16, 0.22, 0.1, pick(["#e46aa8", "#4fb3d9", "#f2c94c"]), "#ffffff"));
  if (i === 1) return row(w, 6, (k) => {
    const c = k % 2 ? "#2f86d6" : "#3fb6c9";
    return union(box([0.07, 0.17, 0.05], 0.015).move(0, 0.085, 0).color(c),
      box([0.03, 0.05, 0.03]).move(0, 0.19, 0).color("#ffffff"),
      box([0.02, 0.025, 0.06]).move(0, 0.2, 0.03).color("#ffffff"));
  });
  if (i === 2) return row(w, 6, () => bottle(0.035, 0.2, "#f6f6f6", "#e74c8c", "#ff9ec7"));
  // toilet paper: rolls stacked two high
  const roll = () => subtract(cylinder(0.055, 0.1, 0.01), cylinder(0.018, 0.2)).color("#ffffff");
  return row(w, 5, () => union(roll().move(0, 0.05, 0), roll().move(0, 0.145, 0)));
};

// ---------- fridge ----------
function fridge(): Shape {
  const w = 1.3, h = 2.0, d = 0.7;
  const body = subtract(box([w, h, d], 0.04), box([w - 0.12, h - 0.42, d]).move(0, -0.07, 0.08))
    .move(0, h / 2, 0).color("#a9bfd4");
  const lining = box([w - 0.14, h - 0.44, 0.02]).move(0, h / 2 - 0.07, -d / 2 + 0.06).material(fridgeLight);
  const header = box([w, 0.3, 0.04], 0.01).move(0, h - 0.17, d / 2 + 0.01).color("#46566b");
  const label = text("Molkereiprodukte", { height: 0.075, weight: 0.17, depth: 0.012 }).move(0, h - 0.205, d / 2 + 0.03).color(cream);
  const shelvesY = [0.32, 0.72, 1.12];
  const shelves = shelvesY.map((y) => box([w - 0.14, 0.02, d - 0.15]).move(0, y, 0.0).color("#e3edf6"));
  const milk = () => bottle(0.04, 0.24, "#ffffff", "#2f6fd1", "#6fb2ff");
  const yog = () => union(cone(0.04, 0.045, 0.07).move(0, 0.035, 0).color(pick(["#ffffff", "#ffd1e3", "#d6e8ff"])), cylinder(0.046, 0.006).move(0, 0.072, 0).color(pick(["#e8578e", "#4a8fd1", "#f0c419"])));
  const butter = () => box([0.13, 0.05, 0.07], 0.006).move(0, 0.025, 0).color("#f6dd7c");
  const cheese = () => subtract(cylinder(0.11, 0.09, 0.005).move(0, 0.045, 0),
    box([0.3, 0.3, 0.3]).rotate(0, 30, 0).move(-0.15, 0, -0.1))
    .color("#f2c94c");
  const iw = w - 0.24;
  const goods = U(
    row(iw, 6, () => milk()).move(0, 0.13, 0.02),
    row(iw, 8, () => yog()).move(0, 0.325, 0.05),
    row(iw, 5, () => butter()).move(0, 0.725, 0.05),
    row(iw, 3, () => cheese()).move(0, 1.125, 0.04),
    row(iw, 6, () => milk()).move(0, 1.125, -0.12),
  );
  // two glass doors in frames, with handles
  const door = (x: number) => union(
    subtract(box([w / 2 - 0.02, h - 0.4, 0.035], 0.01), box([w / 2 - 0.12, h - 0.5, 0.2])).color("#7f95ab"),
    box([w / 2 - 0.1, h - 0.48, 0.02]).material(glass),
    box([0.025, 0.4, 0.025], 0.008).move(x > 0 ? -(w / 4 - 0.07) : w / 4 - 0.07, 0, 0.025).material(metal),
  ).move(x, h / 2 - 0.07, d / 2 - 0.01);
  return union(body.material(metal), lining, header, label, ...shelves, goods, door(-w / 4), door(w / 4));
}

// ---------- produce stand ----------
function crate(w: number, d: number, h: number, fill: Shape, floor = 0.03): Shape {
  const c = subtract(box([w, h, d], 0.008), box([w - 0.04, h, d - 0.04]).move(0, floor, 0))
    .move(0, h / 2, 0)
    .paint(U(box([w + 0.1, 0.012, d + 0.1]).move(0, h * 0.35, 0), box([w + 0.1, 0.012, d + 0.1]).move(0, h * 0.7, 0)).color("#9b6337"))
    .material(wood);
  return union(c, fill.move(0, h - 0.025, 0));
}
const grid = (w: number, d: number, nx: number, nz: number, make: () => Shape): Shape => {
  const parts: Shape[] = [];
  for (let i = 0; i < nx; i++) for (let k = 0; k < nz; k++) {
    const x = -w / 2 + (w / nx) * (i + 0.5) + rnd(-0.008, 0.008);
    const z = -d / 2 + (d / nz) * (k + 0.5) + rnd(-0.008, 0.008);
    parts.push(make().move(x, rnd(0, 0.015), z));
  }
  return U(...parts);
};
const apple = () => union(sphere(0.042).color(pick(["#d62f2f", "#c22424", "#e04a2f"])), capsule([0, 0.035, 0], [0.005, 0.055, 0], 0.006).color("#5b3a1e"));
const tomato = () => union(ellipsoid([0.038, 0.032, 0.038]).color("#e0352b"), cylinder(0.014, 0.012).move(0, 0.032, 0).color("#3c8c3a"));
const pepper = () => union(ellipsoid([0.04, 0.05, 0.04]).color(pick(["#e0352b", "#f2b01e", "#2f9e44"])), cylinder(0.008, 0.03).move(0, 0.055, 0).color("#2f6e2f"));
const lettuce = () => sphere(0.075).displace(0.012, 28, Math.floor(rnd(0, 99))).scale([1, 0.8, 1]).color(pick(["#8fd16b", "#7cc35a"]));
const carrot = () => union(cone(0.022, 0.004, 0.2).color("#f07f1f"), ...[-20, 0, 20].map((a) => capsule([0, 0.1, 0], [0, 0.17, 0], 0.008).rotate(0, 0, a).color("#3f9b3a")))
  .rotate(90, 0, 0);
const bananas = () => U(...[0, 1, 2, 3].map((i) => torus(0.11, 0.022, 110).rotate(0, 0, 70).move(i * 0.035 - 0.05, 0, 0))).color("#f6d13a");
const grapes = () => {
  const s: Shape[] = [];
  for (let lay = 0; lay < 4; lay++) for (let a = 0; a < 6 - lay; a++) {
    const ang = (a / (6 - lay)) * Math.PI * 2 + lay;
    const r = 0.04 - lay * 0.008;
    s.push(sphere(0.02).move(Math.cos(ang) * r, 0.06 - lay * 0.025, Math.sin(ang) * r));
  }
  return U(...s).rotate(90, 0, 0).color("#a9d65a");
};

function produceStand(): Shape {
  const cw = 0.58, cd = 0.42, ch = 0.26;
  const steps = [0.12, 0.42, 0.72];               // crate base heights, front to back
  const zs = [0.42, 0, -0.42];
  const base = U(
    box([1.9, 0.12, 1.3], 0.01).move(0, 0.06, 0),
    box([1.9, 0.3, 0.85], 0.01).move(0, 0.27, -0.22),
    box([1.9, 0.3, 0.42], 0.01).move(0, 0.57, -0.43),
  ).material(woodDark).color("#8a5a3a");
  const fills = [
    [grid(cw - 0.06, cd - 0.06, 4, 3, lettuce), grid(cw - 0.06, cd - 0.06, 3, 3, lettuce), grid(cw - 0.06, cd - 0.06, 6, 4, pepper)],
    [grid(cw - 0.06, cd - 0.06, 7, 5, tomato), U(...[-0.1, -0.05, 0, 0.05, 0.1].map((x) => carrot().rotate(0, 90, 0).move(x, 0.01, 0))), grid(cw - 0.06, cd - 0.06, 7, 5, tomato)],
    [grid(cw - 0.06, cd - 0.06, 6, 4, apple), U(bananas().move(-0.12, 0, 0), bananas().move(0.08, 0, 0.06), bananas().move(0.1, 0, -0.1)), U(grapes().move(-0.13, 0, 0), grapes().move(0.0, 0, 0.05), grapes().move(0.14, 0, -0.03))],
  ];
  // Each crate's floor sits just under its produce, so nothing floats inside.
  const floors = [[0.215, 0.215, 0.215], [0.225, 0.235, 0.225], [0.215, 0.215, 0.215]];
  const crates: Shape[] = [];
  for (let r = 0; r < 3; r++) for (let c = 0; c < 3; c++) {
    crates.push(crate(cw, cd, ch, fills[r][c], floors[r][c]).move((c - 1) * (cw + 0.03), steps[r], zs[r]));
  }
  const header = sign("Obst und Gemuese", 1.5, 0.2, 0.1).move(0, 1.32, -0.55);
  const posts = box([0.05, 0.5, 0.05]).move(0, 1.07, -0.6).mirror("x").material(woodDark);
  return union(base, ...crates, posts.move(0, 0, 0), box([0.05, 0.5, 0.05]).move(0.7, 1.07, -0.6).material(woodDark), box([0.05, 0.5, 0.05]).move(-0.7, 1.07, -0.6).material(woodDark), header);
}

function chalkboard(): Shape {
  const leg = (x: number) => box([0.04, 1.0, 0.03]).move(x, 0.5, 0);
  const front = union(
    leg(-0.3), leg(0.3),
    box([0.64, 0.04, 0.03]).move(0, 0.98, 0), box([0.64, 0.04, 0.03]).move(0, 0.3, 0),
    box([0.58, 0.66, 0.02]).move(0, 0.64, -0.005).color("#2f3a35"),
    text("Frisches\nObst und\nGemuese", { height: 0.07, weight: 0.13, depth: 0.006 }).move(0, 0.82, 0.008).color("#f4f1e8"),
    sphere(0.03).move(-0.12, 0.42, 0.01).scale([1, 1, 0.3]).color("#f4f1e8"),
    cone(0.02, 0.003, 0.09).rotate(0, 0, -30).move(0.12, 0.42, 0.006).scale([1, 1, 0.3]).color("#f4a24a"),
  ).material(wood).rotate(-12, 0, 0);
  const back = union(leg(-0.3), leg(0.3), box([0.64, 0.7, 0.02]).move(0, 0.62, 0)).material(wood).rotate(12, 0, 0).move(0, 0, -0.42);
  return union(front, back);
}

// ---------- counters ----------
function infoDesk(): Shape {
  const r = 0.55;
  const desk = union(
    cylinder(r, 0.95, 0.03).move(0, 0.475, 0).material(wood)
      .paint(U(...[0.25, 0.55].map((y) => torus(r, 0.012).move(0, y, 0))).color("#a96d3d")),
    cylinder(r + 0.06, 0.05, 0.02).move(0, 0.97, 0).material(woodTop),
  );
  const plaque = union(
    box([0.78, 0.16, 0.04], 0.03).color("#f1e6d2"),
    cylinder(0.055, 0.02).rotate(90, 0, 0).move(-0.3, 0, 0.025).color("#2f6fd1"),
    text("i", { height: 0.06, weight: 0.2, depth: 0.01 }).move(-0.3, -0.03, 0.04).color("#ffffff"),
    text("Information", { height: 0.055, weight: 0.16, depth: 0.01 }).move(0.06, -0.027, 0.025).color("#3b2a20"),
  ).move(0, 0.62, r + 0.01);
  const brochures = union(
    box([0.16, 0.14, 0.08], 0.005).color("#cfd8e3"),
    box([0.12, 0.16, 0.016]).rotate(-10, 0, 0).move(0, 0.04, 0.01).color("#7fb0e0"),
    box([0.12, 0.13, 0.016]).rotate(-10, 0, 0).move(0, 0.03, 0.035).color("#f4d06f"),
  ).move(0.2, 1.06, 0.25);
  return union(desk, plaque, brochures, pottedPlant(0.09, 0.22, 3).move(0.3, 0.995, -0.1));
}

function checkout(): Shape {
  const w = 2.3, h = 1.0, d = 0.8;
  const counter = union(
    box([w, h - 0.05, d], 0.02).move(0, (h - 0.05) / 2, 0).material(wood),
    box([w + 0.06, 0.05, d + 0.06], 0.01).move(0, h - 0.025, 0).material(woodTop),
    box([0.9, 0.26, 0.03], 0.02).move(-0.25, 0.55, d / 2 + 0.01).color("#4a4a52"),
    text("Kasse", { height: 0.11, weight: 0.15, depth: 0.012 }).move(-0.15, 0.5, d / 2 + 0.03).color(cream),
    // register icon
    union(box([0.09, 0.06, 0.012], 0.006), box([0.06, 0.03, 0.012]).move(0, 0.045, 0)).move(-0.55, 0.53, d / 2 + 0.03).color(cream),
  );
  const register = union(
    box([0.42, 0.1, 0.34], 0.015).move(0, 0.05, 0).color("#3a3d45"),
    box([0.05, 0.24, 0.05]).move(0, 0.2, -0.07).color("#3a3d45"),
    box([0.4, 0.28, 0.04], 0.012).rotate(-15, 0, 0).move(0, 0.38, -0.06).color("#2b2e35")
      .paint(box([0.34, 0.22, 0.2]).rotate(-15, 0, 0).move(0, 0.38, 0.02).color("#3f6f8f")),
  ).move(0.1, h, -0.05).material(plastic);
  const terminal = union(
    box([0.11, 0.05, 0.17], 0.01).color("#2b2e35"),
    box([0.08, 0.02, 0.05]).move(0, 0.025, -0.04).color("#8fd3ff"),
  ).rotate(-10, -20, 0).move(0.55, h + 0.03, 0.18);
  const scanner = box([0.4, 0.015, 0.25], 0.005).move(-0.45, h + 0.005, 0.08).color("#555a63");
  const bag = union(
    subtract(box([0.26, 0.32, 0.16], 0.01), box([0.22, 0.4, 0.12]).move(0, 0.05, 0)).move(0, 0.16, 0),
    torus(0.06, 0.007, 180).rotate(-90, 0, 0).move(0, 0.31, 0.07),
    torus(0.06, 0.007, 180).rotate(-90, 0, 0).move(0, 0.31, -0.07),
  ).color("#c9a274").move(0.95, h, 0.05);
  return union(counter, register, terminal, scanner, bag, pottedPlant(0.08, 0.2, 9).move(-0.8, h, -0.15));
}

// ---------- plants ----------
function pottedPlant(potR: number, height: number, seed: number): Shape {
  const r = random(seed);
  const pot = union(
    cone(potR * 0.75, potR, potR * 1.4).move(0, potR * 0.7, 0),
    cylinder(potR * 1.08, potR * 0.25, potR * 0.05).move(0, potR * 1.35, 0),
  ).color("#c8774f");
  const leaves: Shape[] = [];
  const n = 11;
  for (let i = 0; i < n; i++) {
    const yaw = (i / n) * 360 + r(-15, 15);
    const tilt = r(25, 70);
    const len = height * r(0.45, 0.7);
    leaves.push(ellipsoid([len * 0.28, len * 0.5, len * 0.05])
      .move(0, len * 0.5, 0).rotate(tilt, 0, 0).rotate(0, yaw, 0).move(0, potR * 1.4, 0));
  }
  leaves.push(ellipsoid([height * 0.12, height * 0.35, height * 0.04]).move(0, potR * 1.4 + height * 0.35, 0));
  return union(pot, U(...leaves).color("#4d9a3f"));
}

function hangingIvy(len: number, seed: number): Shape {
  const r = random(seed);
  const pot = union(cone(0.12, 0.16, 0.16).rotate(180, 0, 0).move(0, -0.08, 0), cylinder(0.17, 0.03).move(0, 0.0, 0)).color("#c8774f");
  const parts: Shape[] = [pot];
  for (let v = 0; v < 6; v++) {
    const a = (v / 6) * Math.PI * 2;
    const ox = Math.cos(a) * 0.12, oz = Math.sin(a) * 0.12;
    const l = len * r(0.5, 1);
    const pts: Vec3[] = [[ox, 0, oz], [ox * 1.4, -l * 0.3, oz * 1.4], [ox * 1.2 + r(-0.05, 0.05), -l * 0.65, oz * 1.2], [ox * 1.3, -l, oz * 1.3]];
    parts.push(tube(pts, 0.006, { smooth: true }).color("#3d7a32"));
    // a point on the vine at height y (straight between its points)
    const onVine = (y: number): Vec3 => {
      let i = 0;
      while (i < pts.length - 2 && pts[i + 1][1] > y) i++;
      const [a, b] = [pts[i], pts[i + 1]];
      const f = (y - a[1]) / (b[1] - a[1]);
      return [a[0] + (b[0] - a[0]) * f, y, a[2] + (b[2] - a[2]) * f];
    };
    for (let k = 1; k < 7; k++) {
      const t = k / 7;
      const y = -l * t;
      r(-0.2, 0.2); r(-0.2, 0.2);   // (kept so the random sequence stays the same)
      parts.push(ellipsoid([0.035, 0.022, 0.012]).rotate(r(-40, 40), r(0, 180), r(-30, 30)).move(...onVine(y)).color(pick(["#4fa046", "#3f8f3a", "#6ab84f"])));
    }
  }
  // a crown of leaves on top
  for (let k = 0; k < 10; k++) {
    const a = (k / 10) * 360;
    parts.push(ellipsoid([0.05, 0.02, 0.09]).move(0, 0, 0.09).rotate(-25, a, 0).move(0, 0.005, 0).color("#4fa046"));
  }
  return U(...parts);
}

function flowerBox(w: number): Shape {
  const r = random(21);
  const boxS = box([w, 0.16, 0.22], 0.01).move(0, 0.08, 0).material(wood);
  const parts: Shape[] = [boxS];
  for (let i = 0; i < 9; i++) {
    const x = -w / 2 + 0.08 + (i / 8) * (w - 0.16);
    const y = 0.2 + r(0, 0.1);
    const z = r(-0.05, 0.05);
    parts.push(U(...[0, 72, 144, 216, 288].map((a) => sphere(0.03).move(0.03, 0, 0).rotate(0, a, 0))).move(x, y, z).color(pick(["#e38bd3", "#c76ad8", "#f2a0d9"])));
    parts.push(sphere(0.018).move(x, y + 0.01, z).color("#f7e27a"));
    parts.push(capsule([x, 0.12, z], [x, y - 0.01, z], 0.008).color("#4d9a3f"));
  }
  for (let i = 0; i < 12; i++) {
    parts.push(ellipsoid([0.06, 0.02, 0.04]).rotate(0, r(0, 180), r(-30, 30)).move(r(-w / 2 + 0.05, w / 2 - 0.05), 0.16 + r(0, 0.06), r(-0.08, 0.08)).color("#4d9a3f"));
  }
  return U(...parts);
}

// ---------- people (built facing +Z, feet on y = 0) ----------
function face(r: number, opts: { brows: string; smile?: number }): Shape {
  const eye = union(
    ellipsoid([r * 0.11, r * 0.15, r * 0.06]).color("#2b1d17"),
    sphere(r * 0.045).move(r * 0.03, r * 0.05, r * 0.05).color("#ffffff"),
  ).move(r * 0.34, r * 0.02, r * 0.9).mirror("x");
  const brows = capsule([r * 0.22, r * 0.25, r * 0.9], [r * 0.46, r * 0.22, r * 0.83], r * 0.035).mirror("x").color(opts.brows);
  const mouth = torus(r * 0.16, r * 0.03, opts.smile ?? 130).rotate(90, 0, 0).move(0, -r * 0.24, r * 0.89).color("#7a2f2a");
  return union(eye, brows, mouth);
}

function headBase(r: number): Shape {
  return smoothUnion(r * 0.08,
    ellipsoid([r, r * 1.02, r * 0.97]),
    ellipsoid([r * 0.15, r * 0.24, r * 0.12]).move(r * 0.97, -r * 0.05, 0).mirror("x"),
    sphere(r * 0.13).move(0, -r * 0.1, r * 0.93),
  ).color("#f3c6a0").paint(sphere(r * 0.17).move(r * 0.52, -r * 0.24, r * 0.82).mirror("x").color("#f2a39a"), r * 0.08);
}

function boy(): Shape {
  const r = 0.2, hy = 1.37;
  const hair = "#7a4528";
  const cap = subtract(
    ellipsoid([r * 1.1, r * 0.95, r * 1.1]).move(0, r * 0.3, -r * 0.08),
    box([r * 3, r * 1.2, r * 2]).move(0, -r * 0.3, r * 1.15),
  );
  const tufts = U(
    ...[-0.5, -0.15, 0.2, 0.5].map((x, i) => ellipsoid([r * 0.32, r * 0.18, r * 0.3]).rotate(20, 0, (i - 1.5) * 15).move(x * r, r * 0.55, r * 0.72)),
    ...[[0, 1.1, -0.1], [0.4, 1.0, 0.2], [-0.45, 0.95, 0.15], [0.1, 0.95, -0.55], [-0.3, 0.9, -0.5]].map(([x, y, z], i) =>
      ellipsoid([r * 0.22, r * 0.4, r * 0.22]).rotate(z * 60, 0, -x * 70).move(x * r, y * r, z * r)),
  );
  const head = union(headBase(r), face(r, { brows: "#5a321d" }), smoothUnion(r * 0.12, cap, tufts).color(hair)).move(0, hy, 0);
  const green = "#5d7a46";
  const torso = smoothUnion(0.05,
    ellipsoid([0.2, 0.26, 0.14]).move(0, 0.98, 0),
    torus(0.1, 0.045).move(0, 1.16, -0.02),            // hood around the neck
    ellipsoid([0.15, 0.1, 0.08]).move(0, 1.12, -0.12),  // hood lying on the back
  ).color(green).paint(box([0.24, 0.1, 0.2]).move(0, 0.86, 0.14).color("#52703d"))
    .paint(box([0.5, 0.06, 0.5]).move(0, 0.75, 0).color("#4c6a39"));
  const strings = U(capsule([0.04, 1.12, 0.12], [0.045, 1.0, 0.14], 0.007), capsule([-0.04, 1.12, 0.12], [-0.045, 1.0, 0.14], 0.007)).color("#f1ece0");
  const neck = cylinder(0.05, 0.12).move(0, 1.17, 0).color("#f3c6a0");
  const armL = union(capsule([0.2, 1.1, 0], [0.26, 0.86, 0.02], 0.055), capsule([0.26, 0.86, 0.02], [0.27, 0.7, 0.05], 0.05)).color(green);
  const armR = union(capsule([-0.2, 1.1, 0], [-0.27, 0.88, 0.02], 0.055), capsule([-0.27, 0.88, 0.02], [-0.3, 0.72, 0.08], 0.05)).color(green);
  const hands = union(sphere(0.045).move(0.27, 0.64, 0.06), sphere(0.045).move(-0.3, 0.66, 0.1)).color("#f3c6a0");
  const legs = union(
    capsule([0.085, 0.78, 0], [0.09, 0.14, 0.0], 0.075),
    capsule([-0.085, 0.78, 0], [-0.09, 0.14, 0.0], 0.075),
    ellipsoid([0.19, 0.12, 0.13]).move(0, 0.76, 0),
  ).color("#3b4a6b").paint(box([0.5, 0.05, 0.3]).move(0, 0.17, 0).color("#5b6d92"));
  const shoe = (x: number) => union(
    ellipsoid([0.075, 0.055, 0.13]).move(x, 0.055, 0.03).color("#f4f1ea")
      .paint(box([0.2, 0.025, 0.4]).move(x, 0.012, 0.03).color("#c9c2b5")),
  );
  const backpack = union(
    box([0.3, 0.34, 0.14], 0.05).move(0, 1.0, -0.2).color("#d8c39a"),
    box([0.31, 0.16, 0.15], 0.04).move(0, 1.1, -0.2).color("#c7ad80"),
    box([0.2, 0.12, 0.05], 0.03).move(0, 0.9, -0.29).color("#c7ad80"),
    tube([[0.12, 1.15, -0.13], [0.15, 1.2, 0.02], [0.15, 1.0, 0.13], [0.14, 0.88, 0.1]], 0.016, { smooth: true }).color("#a88a5f"),
    tube([[-0.12, 1.15, -0.13], [-0.15, 1.2, 0.02], [-0.15, 1.0, 0.13], [-0.14, 0.88, 0.1]], 0.016, { smooth: true }).color("#a88a5f"),
  ).material(cloth);
  // red basket in the right hand with bread and milk
  const basket = union(
    subtract(box([0.34, 0.16, 0.22], 0.02), box([0.3, 0.2, 0.18]).move(0, 0.04, 0)).color("#d8322c"),
    torus(0.15, 0.01, 180).rotate(-90, 0, 0).rotate(0, 90, 0).move(0, 0.02, 0).color("#d8322c"),
    bottle(0.035, 0.2, "#ffffff", "#2f6fd1", "#6fb2ff").move(-0.06, -0.065, 0),
    capsule([0.0, 0.0, 0], [0.14, 0.18, 0.0], 0.035).color("#d5934a").move(0.0, -0.035, 0.02),
    sphere(0.04).move(0.08, 0.005, -0.04).color("#d62f2f"),
  ).move(-0.32, 0.5, 0.12);
  return union(head, neck, torso, strings, armL, armR, hands, legs, shoe(0.09), shoe(-0.09), backpack, basket);
}

function cashier(): Shape {
  const r = 0.195, hy = 1.52;
  const hair = "#9a4b2a";
  const cap = subtract(ellipsoid([r * 1.1, r * 0.98, r * 1.08]).move(0, r * 0.28, -r * 0.06), box([r * 3, r * 1.2, r * 2]).move(0, -r * 0.26, r * 1.2));
  const hairS = smoothUnion(r * 0.12,
    cap,
    sphere(r * 0.42).move(0, r * 1.15, -r * 0.35),                         // bun
    ellipsoid([r * 0.45, r * 0.2, r * 0.3]).rotate(0, 0, 15).move(r * 0.35, r * 0.62, r * 0.68), // side fringe
    ellipsoid([r * 0.35, r * 0.18, r * 0.28]).rotate(0, 0, -20).move(-r * 0.4, r * 0.6, r * 0.65),
    ellipsoid([r * 0.18, r * 0.5, r * 0.25]).move(r * 0.95, -r * 0.1, r * 0.05).mirror("x"),  // side locks
  ).color(hair);
  const g = "#2a2a2a";
  const lens = torus(r * 0.17, r * 0.025).rotate(90, 0, 0).move(r * 0.34, r * 0.02, r * 0.99);
  const glasses = union(lens, lens.mirror("x"), capsule([-r * 0.17, r * 0.05, r * 1.0], [r * 0.17, r * 0.05, r * 1.0], r * 0.02),
    capsule([r * 0.5, r * 0.04, r * 0.95], [r * 0.95, r * 0.05, r * 0.1], r * 0.02).mirror("x")).color(g);
  const head = union(headBase(r), face(r, { brows: "#6b3420", smile: 160 }), hairS, glasses).move(0, hy, 0);
  const blouse = "#f2e8d3", apron = "#2f6b70";
  const torso = smoothUnion(0.05,
    ellipsoid([0.2, 0.28, 0.13]).move(0, 1.1, 0),
    ellipsoid([0.2, 0.3, 0.14]).move(0, 0.75, 0),
  ).color(blouse)
    .paint(union(box([0.3, 0.5, 0.3]).move(0, 0.86, 0.14), box([0.22, 0.25, 0.3]).move(0, 1.2, 0.14)).color(apron))
    .paint(box([0.08, 0.04, 0.3]).move(0.09, 1.2, 0.16).color("#ffffff"));
  const neck = cylinder(0.048, 0.12).move(0, 1.35, 0).color("#f3c6a0");
  const arm = (s: number) => union(
    capsule([s * 0.2, 1.24, 0], [s * 0.25, 1.04, 0.12], 0.05).color(blouse),
    capsule([s * 0.25, 1.04, 0.12], [s * 0.18, 1.04, 0.36], 0.042).color("#f3c6a0"),
    sphere(0.045).move(s * 0.17, 1.04, 0.39).color("#f3c6a0"),
  );
  return union(head, neck, torso, arm(1), arm(-1), capsule([0, 0.5, 0], [0, 0.05, 0], 0.15).color("#3b4a6b"));
}

function oldMan(): Shape {
  const r = 0.19, hy = 1.53;
  const grey = "#dcdcdc";
  const hairS = smoothUnion(r * 0.15,
    subtract(ellipsoid([r * 1.12, r * 0.92, r * 1.1]).move(0, r * 0.3, -r * 0.08), box([r * 3, r * 1.2, r * 2]).move(0, -r * 0.2, r * 1.2)),
    ...[-0.6, -0.2, 0.2, 0.6].map((x) => ellipsoid([r * 0.3, r * 0.22, r * 0.28]).move(x * r, r * 0.78, r * 0.45)),
    ellipsoid([r * 0.25, r * 0.4, r * 0.4]).move(r * 0.95, r * 0.05, -r * 0.1).mirror("x"),
  ).color(grey);
  const beard = smoothUnion(r * 0.12,
    ellipsoid([r * 0.78, r * 0.7, r * 0.55]).move(0, -r * 0.62, r * 0.5),
    ellipsoid([r * 0.95, r * 0.35, r * 0.4]).move(0, -r * 0.15, r * 0.55),
    ellipsoid([r * 0.5, r * 0.15, r * 0.2]).move(0, -r * 0.18, r * 0.9),   // moustache
  ).color(grey);
  const face0 = union(
    union(ellipsoid([r * 0.1, r * 0.13, r * 0.06]).color("#2b1d17"), sphere(r * 0.04).move(r * 0.03, r * 0.05, r * 0.05).color("#ffffff")).move(r * 0.33, r * 0.08, r * 0.9).mirror("x"),
    ellipsoid([r * 0.2, r * 0.07, r * 0.1]).rotate(0, 0, -10).move(r * 0.36, r * 0.32, r * 0.86).mirror("x").color("#e8e8e8"),
    torus(r * 0.14, r * 0.035, 140).rotate(90, 0, 0).move(0, -r * 0.33, r * 1.04).color("#7a2f2a"),
  );
  const head = union(headBase(r), face0, hairS, beard).move(0, hy, 0);
  const cardigan = "#7a4a30";
  const torso = smoothUnion(0.05,
    ellipsoid([0.23, 0.3, 0.15]).move(0, 1.1, 0),
    ellipsoid([0.23, 0.3, 0.16]).move(0, 0.75, 0),
  ).color(cardigan)
    .paint(cone(0.0, 0.14, 0.32).rotate(180, 0, 0).move(0, 1.22, 0.14).color("#b5583c"))   // shirt in the V
    .paint(box([0.08, 0.04, 0.3]).move(0.11, 1.12, 0.16).color("#ffffff"))
    .paint(U(...[1.0, 0.9, 0.8].map((y) => sphere(0.012).move(0, y, 0.16))).color("#3a2416"));
  const arm = (s: number) => union(
    capsule([s * 0.22, 1.27, 0], [s * 0.28, 1.04, 0.1], 0.06).color(cardigan),
    capsule([s * 0.28, 1.04, 0.1], [s * 0.18, 1.02, 0.34], 0.05).color(cardigan),
    sphere(0.048).move(s * 0.16, 1.02, 0.38).color("#f3c6a0"),
  );
  return union(head, cylinder(0.05, 0.12).move(0, 1.37, 0).color("#f3c6a0"), torso, arm(1), arm(-1), capsule([0, 0.5, 0], [0, 0.05, 0], 0.15).color("#4a3a30"));
}

function shippingBox(w: number, h: number, d: number): Shape {
  return box([w, h, d], 0.01).color("#b58a57")
    .paint(box([0.06, h + 0.02, d + 0.02]).color("#d8c39a"))   // tape over the top
    .paint(box([w * 0.3, 0.02, 0.06]).move(0, h * 0.2, d / 2).color("#3b2a20"));   // label
}

// ---------- room ----------
const W = 8.4, D = 7.4, H = 3.0;
const backZ = -D / 2, leftX = -W / 2;

function floorSlab(): Shape {
  const lines = union(
    box([0.035, 0.1, D * 1.5]).repeat([0.6, 1, D * 2], [15, 1, 1]),
    box([W * 1.5, 0.1, 0.035]).repeat([W * 2, 1, 0.6], [1, 1, 13]),
  ).color("#c6bac0");
  const top = box([W, 0.2, D], 0.01).move(0, -0.1, 0).paint(lines);
  const rim = box([W + 0.4, 0.35, D + 0.4], 0.04).move(0, -0.225, 0).color("#c58a72");
  return union(top, rim);
}

/** Back wall (along X) with the shop window and awning, and the left wall (along Z) with a flower window. */
function walls(): Shape {
  const t = 0.22;
  const backWin = { x: 1.0, y0: 0.9, y1: 2.15, w: 1.7 };
  const leftWin = { z: -1.6, y0: 1.2, y1: 2.3, w: 1.2 };
  const back = subtract(
    box([W, H, t]).move(0, H / 2, backZ - t / 2 + 0.0),
    box([backWin.w, backWin.y1 - backWin.y0, 1]).move(backWin.x, (backWin.y0 + backWin.y1) / 2, backZ),
  );
  const left = subtract(
    box([t, H, D + t]).move(leftX - t / 2, H / 2, -t / 2),
    box([1, leftWin.y1 - leftWin.y0, leftWin.w]).move(leftX, (leftWin.y0 + leftWin.y1) / 2, leftWin.z),
  );
  const trim = union(
    box([W + 0.06, 0.12, t + 0.08], 0.02).move(0, H, backZ - t / 2),
    box([t + 0.08, 0.12, D + t + 0.06], 0.02).move(leftX - t / 2, H, -t / 2),
  ).material(woodTop);
  const skirting = union(
    box([W, 0.12, 0.03]).move(0, 0.06, backZ + 0.015),
    box([0.03, 0.12, D]).move(leftX + 0.015, 0.06, 0),
  ).color("#b98a6e");
  const wallS = union(back, left).material(wallM)
    .paint(union(box([W * 2, 0.04, 0.6]).repeat([1, 0.25, 1], [1, 12, 1]).move(0, 0.12, backZ), box([0.6, 0.04, D * 2]).repeat([1, 0.25, 1], [1, 12, 1]).move(leftX, 0.12, 0)).color("#ead0c2"));
  const frame = (w: number, h: number) => union(
    subtract(box([w + 0.1, h + 0.1, 0.08], 0.01), box([w - 0.04, h - 0.04, 1])),
    box([0.05, h, 0.05]), box([w, 0.05, 0.05]),
  ).color("#5d6b6a");
  const backWindow = union(
    frame(backWin.w, backWin.y1 - backWin.y0),
    box([backWin.w, backWin.y1 - backWin.y0, 0.024]).material(glass),
    box([backWin.w + 0.2, 0.05, 0.2], 0.01).move(0, -(backWin.y1 - backWin.y0) / 2 - 0.05, 0.08).material(woodTop),
  ).move(backWin.x, (backWin.y0 + backWin.y1) / 2, backZ - t / 2);
  const leftWindow = union(
    frame(leftWin.w, leftWin.y1 - leftWin.y0),
    box([leftWin.w, leftWin.y1 - leftWin.y0, 0.024]).material(glass),
  ).rotate(0, 90, 0).move(leftX - t / 2, (leftWin.y0 + leftWin.y1) / 2, leftWin.z);
  // green trees seen through the windows
  const r2 = random(5);
  const bushes = (n: number, w: number) => U(...Array.from({ length: n }, (_, i) => sphere(r2(0.25, 0.4)).move(-w / 2 + (w * i) / (n - 1), r2(-0.2, 0.3), r2(-0.1, 0.1)))).color("#8cc06a");
  const outsideBack = union(box([2.4, 1.8, 0.05]).move(0, 0, 0).color("#cfe8c0"), bushes(6, 2.0).move(0, -0.2, 0.15)).move(backWin.x, 1.5, backZ - 0.75);
  const outsideLeft = union(box([0.05, 1.6, 1.8]).color("#cfe8c0"), bushes(5, 1.4).rotate(0, 90, 0).move(0.15, -0.2, 0)).move(leftX - 0.75, 1.75, leftWin.z);
  // awning: tilted plate with stripes and a scalloped edge
  const aw = { w: 2.1, d: 0.75 };
  const stripes = box([0.15, 1, 2]).repeat([0.3, 4, 4], [8, 1, 1]).color("#d9403a");
  const scallop = (c: string, off: number) => cylinder(0.075, 0.03).rotate(90, 0, 0).repeat([0.3, 1, 1], [7, 1, 1]).move(off, 0, 0).color(c);
  const awning = union(
    box([aw.w, 0.03, aw.d]).paint(stripes).color("#fbf6ee"),
    subtract(union(scallop("#d9403a", 0), scallop("#fbf6ee", 0.15)), box([3, 0.2, 0.2]).move(0, 0.1, 0)).move(0, 0, aw.d / 2 - 0.02).slice([1, 0, 0], aw.w / 2).slice([-1, 0, 0], aw.w / 2),
  ).rotate(28, 0, 0).move(backWin.x, backWin.y1 + 0.25, backZ + aw.d / 2 - 0.05);
  const shopSign = union(
    box([2.0, 0.6, 0.08], 0.05).color("#6b4230"),
    subtract(box([2.08, 0.68, 0.06], 0.06), box([1.96, 0.56, 1])).move(0, 0, 0.01).color("#e0a356"),
    text("Mein\nKiez-Laden", { height: 0.17, weight: 0.16, depth: 0.02 }).move(0, 0.06, 0.04).color(cream),
  ).rotate(0, 0, 0).move(backWin.x, 2.85, backZ + 0.08);
  const lamp = (x: number) => union(
    tube([[0, 0, 0], [0, 0.25, 0.05], [0, 0.3, 0.3], [0, 0.18, 0.42]], 0.015, { smooth: true }).color("#2e2e33"),
    cone(0.1, 0.03, 0.12).move(0, 0.12, 0.42).color("#2e2e33"),
    sphere(0.045).move(0, 0.06, 0.42).material(glow),
  ).move(x, 3.0, backZ + 0.02);
  return union(wallS, trim, skirting, backWindow, leftWindow, outsideBack, outsideLeft, awning, shopSign, lamp(backWin.x - 0.6), lamp(backWin.x + 0.6));
}

// ---------- scene ----------
const fine = 0.008, small = 0.012;
const shelfH = 2.1, shelfD = 0.42;
const levels = [0.35, 0.8, 1.25, 1.7];

export default scene(
  group("room",
    object("floor", floorSlab()).material(floorM).voxelSize(0.02),
    object("walls", walls()).voxelSize(0.012),
    object("hanging_ivy", hangingIvy(1.0, 3)).position(leftX + 0.45, 2.75, backZ + 0.45).voxelSize(fine),
    object("flower_box", flowerBox(1.1)).rotation(0, 90, 0).position(leftX + 0.13, 1.18, -1.6).against("walls", [-1, 0, 0]).voxelSize(fine),
    object("doormat", box([1.1, 0.03, 0.7], 0.01).move(0, 0.015, 0).color("#6b5a55")
      .paint(box([1.0, 0.1, 0.6]).repeat([0.1, 1, 1], [1, 1, 1]).color("#7d6a63"))).material(cloth).position(1.9, 0, 2.45).voxelSize(small),
  ),
  group("shelves",
    object("dry_goods", union(shelf(1.4, shelfH, shelfD, levels, dryGoods), sign("Trockensortiment", 1.45, 0.24, 0.09).move(0, shelfH + 0.14, 0.05)))
      .rotation(0, 90, 0).position(leftX + 0.23, 0, 2.2).against("walls", [-1, 0, 0]).voxelSize(small),
    object("drinks", union(shelf(1.4, shelfH, shelfD, levels, drinks), sign("Getraenke", 1.1, 0.24, 0.1).move(0, shelfH + 0.14, 0.05)))
      .rotation(0, 90, 0).position(leftX + 0.23, 0, 0.6).against("walls", [-1, 0, 0]).voxelSize(small),
    object("bakery", union(shelf(1.7, 1.75, 0.5, [0.1, 0.5, 0.9, 1.3], breads), sign("Brot und Backwaren", 1.75, 0.24, 0.085).move(0, 1.89, 0.05)))
      .position(-1.3, 0, backZ + 0.27).against("walls", [0, 0, -1]).voxelSize(small),
    object("household", union(shelf(1.4, shelfH, shelfD, levels, household), sign("Haushaltswaren", 1.45, 0.24, 0.09).move(0, shelfH + 0.14, 0.05)))
      .position(3.0, 0, backZ + 0.23).against("walls", [0, 0, -1]).voxelSize(small),
    object("fridge", fridge()).rotation(0, 70, 0).position(-3.0, 0, 1.4).voxelSize(small),
  ),
  group("produce",
    object("stand", produceStand()).rotation(0, 45, 0).position(-2.2, 0, 2.7).voxelSize(fine),
    object("chalkboard", chalkboard()).rotation(0, 45, 0).position(-0.9, 0, 3.35).drop().voxelSize(0.006),
  ),
  group("counters",
    object("info_desk", infoDesk()).rotation(0, 30, 0).position(-0.9, 0, -0.9).voxelSize(0.008),
    object("checkout", checkout()).position(2.4, 0, 0.9).voxelSize(0.008),
    object("bread_basket", union(
      subtract(cylinder(0.3, 0.2, 0.03), cylinder(0.27, 0.3).move(0, 0.2, 0)).move(0, 0.1, 0).color("#b98a50"),
      grid(0.4, 0.3, 4, 3, () => sphere(0.055).scale([1, 0.75, 1]).color(pick(["#d8964c", "#c27c38"]))).move(0, 0.17, 0),
    )).position(-0.1, 0, backZ + 0.75).voxelSize(fine),
    // A few apples left on the info desk, spread at random, none on top of another.
    object("apple", sphere(0.04).scale([1, 0.9, 1]).color("#c8352b")).scatter({ count: 4, on: "info_desk", gap: 0.02, seed: 3 }).voxelSize(fine),
  ),
  group("plants",
    object("plant_front_left", pottedPlant(0.2, 0.9, 11)).position(leftX + 0.45, 0, 3.25).apart("walls").voxelSize(fine),
    object("plant_corner", pottedPlant(0.2, 1.1, 12)).position(leftX + 0.45, 0, backZ + 0.5).apart("walls").voxelSize(fine),
    object("plant_right", pottedPlant(0.18, 0.8, 13)).position(3.85, 0, 1.6).voxelSize(fine),
    object("plant_window", pottedPlant(0.12, 0.6, 14)).position(2.15, 0, backZ + 0.4).apart(["walls", "household"]).voxelSize(fine),
  ),
  group("people",
    object("boy", boy()).scale(1.15).rotation(0, 130, 0).position(0.45, 0, 1.75).material(cloth).voxelSize(0.006),
    object("cashier", cashier()).scale(1.1).rotation(0, -35, 0).position(2.5, 0, 0.1).drop().material(cloth).voxelSize(0.006),
    object("shopkeeper", oldMan()).scale(1.1).rotation(0, 30, 0).position(-1.25, 0, -1.55).apart("info_desk", { gap: 0.02 }).drop().material(cloth).voxelSize(0.006),
  ),
  // Stock under the back window: a box pushed against the wall, one dropped on top
  // of it, and one put down at a slant that tips over and comes to rest.
  group("stock",
    object("carton_1", shippingBox(0.5, 0.4, 0.4)).position(0.75, 0.3, backZ + 0.6).against("walls", [0, 0, -1], { gap: 0.01 }).drop().voxelSize(small),
    object("carton_2", shippingBox(0.42, 0.32, 0.36)).rotation(0, 12, 0).position(0.78, 0.9, backZ + 0.32).drop().voxelSize(small),
    object("carton_3", shippingBox(0.4, 0.3, 0.3)).rotation(20, 30, 35).position(1.35, 0.6, backZ + 0.45).settle().voxelSize(small),
  ),
);
