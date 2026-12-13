// Carousel horse: an antique carved wooden horse in a leap, cream paint with chipped
// wear, a golden carved mane and tail, a red saddle and saddle cloth with gold trim,
// and a teal bridle and breast collar with gold rosettes. About 1.6 m long, facing +Z.
// The left side (-X) is the show side, as in the reference picture (`render --views left`).
//
// Points are traced from the reference picture (reference.png, 806 x 726 pixels):
// p(u, v, x) turns a pixel (u right, v down) into meters, 2.6 mm per pixel.
import {
  around, capsule, crevices, cylinder, drawing, edges, ellipsoid, extrude, curve, material, noise,
  object, random, scene, smoothIntersect, smoothSubtract, smoothUnion, sphere, sticker, subtract, tube, union, box, cone,
  type Shape, type Vec3,
} from "codeto3d";

const S = 0.0026;
const p = (u: number, v: number, x = 0): Vec3 => [x, (700 - v) * S, (u - 400) * S];
/** a side-view outline (pixels) as [z, y] points for extrude(..., "x") */
const side = (pts: [number, number][]) => pts.map(([u, v]) => [(u - 400) * S, (700 - v) * S] as [number, number]);

// ---------- materials ----------
const ivory = material({
  name: "ivory_paint", color: "#ecdcbc", roughness: 0.55,
  pattern: { kind: "grain", color2: "#dcc7a0", scale: 0.01, bump: 0.4 },
  wear: { color: "#b8823a", roughness: 0.6, width: 0.015, amount: 0.6, chipSize: 0.01 },
  dirt: { color: "#7a5a32", width: 0.02, amount: 0.7 },
  layers: [
    { name: "spots", color: "#c98c36", mask: noise({ scale: 0.02, amount: 0.015, softness: 0.05, seed: 3 }) },
    { name: "flecks", color: "#b27a2e", mask: noise({ scale: 0.006, amount: 0.012, softness: 0, seed: 9 }) },
  ],
});
const hairMat = material({
  name: "carved_hair", color: "#d8ae6a", roughness: 0.5,
  pattern: { kind: "brushed", color2: "#c39a5c", scale: 0.004, axis: "y" },
  dirt: { color: "#6a3f12", width: 0.028, amount: 1 },
  wear: { color: "#f1dcae", width: 0.004, amount: 0.4, chips: 0 },
});
const hoofMat = material({
  name: "hoof", color: "#6a3f20", roughness: 0.4,
  wear: { color: "#a8743e", width: 0.008, amount: 0.5, chips: 0 },
});
const red = material({
  name: "saddle_red", color: "#b23a1f", roughness: 0.55,
  pattern: { kind: "grain", color2: "#8f2a15", scale: 0.01, bump: 0.6 },
  dirt: { color: "#4a1608", width: 0.02, amount: 0.8 },
  wear: { color: "#d77a3a", width: 0.005, amount: 0.3, chips: 0.3 },
});
const gold = material({
  name: "gold", color: "#d4a23a", metallic: 0.75, roughness: 0.38,
  dirt: { color: "#5c3e12", width: 0.012, amount: 0.8 },
});
const teal = material({
  name: "teal_leather", color: "#6f9c8c", roughness: 0.6,
  wear: { color: "#c9a24a", width: 0.004, amount: 0.4 },
  dirt: { color: "#2e4a40", width: 0.01, amount: 0.6 },
});
const eyeMat = material({ name: "eye", color: "#3b200f", roughness: 0.12 });
const lidMat = material({ name: "eyelid", color: "#5a3a22", roughness: 0.5 });
const mouthMat = material({ name: "mouth", color: "#8c3a24", roughness: 0.45 });
const nostrilMat = material({ name: "nostril", color: "#4a2a16", roughness: 0.6 });

const rnd = random(7);

// ---------- helpers ----------
/** a limb segment: a tapered capsule between two pixel points */
const seg = (a: [number, number], b: [number, number], x: number, ra: number, rb: number) =>
  capsule(p(a[0], a[1], x), p(b[0], b[1], x), ra, rb);

/** a leg from its joints: [u, v, radius] from the top down; ends at the coronet */
function leg(joints: [number, number, number][], x: number, k = 0.03): Shape {
  const parts: Shape[] = [];
  for (let i = 0; i < joints.length - 1; i++) {
    const [u0, v0, r0] = joints[i];
    const [u1, v1, r1] = joints[i + 1];
    parts.push(seg([u0, v0], [u1, v1], x, r0, r1));
  }
  return smoothUnion(k, ...parts);
}

/** a hoof: a tapered cone from the coronet to the sole, built standing and aimed */
function hoof(coronet: [number, number], sole: [number, number], x: number): Shape {
  const a = p(coronet[0], coronet[1], x);
  const b = p(sole[0], sole[1], x);
  const len = Math.hypot(a[1] - b[1], a[2] - b[2]);
  const h = cone(0.036, 0.027, len).move(0, len / 2, 0)
    .slice([0, 1, 0.25], len * 0.95); // a slanted top at the hair line
  return h.aim(b, a);
}

/** a strap: a slab crossing all of x along a line in the side view, `w` wide */
function band(a: [number, number], b: [number, number], w: number, depth = 1): Shape {
  const pa = p(a[0], a[1]);
  const pb = p(b[0], b[1]);
  const dz = pb[2] - pa[2];
  const dy = pb[1] - pa[1];
  const len = Math.hypot(dz, dy);
  const ang = (Math.atan2(dy, dz) * 180) / Math.PI;
  return box([depth, w, len + w]).rotate(-ang, 0, 0)
    .move(0, (pa[1] + pb[1]) / 2, (pa[2] + pb[2]) / 2);
}

/** a carved gold rosette, its face toward +Y, about `r` across */
function rosette(r: number): Shape {
  const petal = ellipsoid([r * 0.2, r * 0.16, r * 0.42]).move(0, 0, r * 0.55);
  return union(
    cylinder(r * 0.95, r * 0.25, r * 0.08),
    around(petal, 10).move(0, r * 0.12, 0),
    sphere(r * 0.32).scale([1, 0.6, 1]).move(0, r * 0.25, 0),
  ).material(gold);
}

// ---------- body ----------
const torso = smoothUnion(0.07,
  ellipsoid([0.17, 0.215, 0.34]).rotate(-6, 0, 0).move(...p(395, 393)),   // barrel
  ellipsoid([0.15, 0.17, 0.15]).move(...p(548, 352)),                    // chest + shoulders
  ellipsoid([0.155, 0.16, 0.17]).move(...p(262, 402)),                   // hindquarters
  ellipsoid([0.1, 0.13, 0.14]).rotate(30, 0, 0).move(...p(255, 448, 0.075)).mirror("x"), // thighs
  ellipsoid([0.08, 0.1, 0.1]).rotate(-30, 0, 0).move(...p(575, 395, 0.07)).mirror("x"), // forearm tops
  ellipsoid([0.08, 0.06, 0.12]).rotate(-25, 0, 0).move(...p(480, 305)),  // withers
).name("torso");

// neck: thick at the chest, thinner at the head, a crest along the top
const neck = smoothUnion(0.06,
  capsule(p(548, 330), p(590, 190), 0.105, 0.06).scale([0.85, 1, 1]),
  capsule(p(505, 290), p(582, 145), 0.06, 0.04).scale([0.9, 1, 1]), // crest
  ellipsoid([0.08, 0.1, 0.07]).move(...p(590, 300)),                   // throat to chest front
).name("neck");

// ---------- head ----------
const EYE_X = 0.066;
// the head's side outline, traced from the picture, and its width seen from above
const HEAD_SIDE = side([
  [583, 150], [592, 122], [612, 112], [640, 118], [658, 136], [670, 160], [682, 190], [694, 212], [700, 230],
  [695, 248], [684, 258], [668, 258], [656, 248], [650, 254], [656, 266], [650, 275], [638, 268], [626, 252],
  [610, 240], [594, 236], [580, 222], [572, 190],
]);
const zz = (u: number) => (u - 400) * S;
const HEAD_TOP: [number, number][] = [
  [-0.07, zz(560)], [0.07, zz(560)], [0.075, zz(615)], [0.06, zz(655)], [0.05, zz(705)],
  [-0.05, zz(705)], [-0.06, zz(655)], [-0.075, zz(615)],
];
const headBase = smoothUnion(0.02,
  smoothIntersect(0.03, extrude(curve(HEAD_SIDE, { step: 6 }), 0.2, 0.06, "x"), extrude(HEAD_TOP, 4, 0, "y")),
  ellipsoid([0.025, 0.045, 0.05]).rotate(-35, 0, 0).move(...p(608, 205, 0.042)).mirror("x"),   // cheek muscles
  ellipsoid([0.02, 0.016, 0.028]).rotate(-20, 0, 0).move(...p(634, 152, EYE_X - 0.012)).mirror("x"), // brow
  ellipsoid([0.018, 0.02, 0.022]).move(...p(684, 230, 0.03)).mirror("x"),                       // nostril rims
);
const head = smoothSubtract(0.008,
  headBase,
  ellipsoid([0.04, 0.01, 0.03]).rotate(-25, 0, 0).move(...p(652, 252)),         // open mouth
  ellipsoid([0.012, 0.014, 0.011]).move(...p(686, 232, 0.042)).mirror("x"),     // nostrils
).paint(ellipsoid([0.05, 0.016, 0.034]).rotate(-30, 0, 0).move(...p(652, 252)).material(mouthMat))
  .paint(ellipsoid([0.016, 0.02, 0.016]).move(...p(686, 232, 0.042)).mirror("x").material(nostrilMat))
  .name("head");

const ear = (x: number) => {
  const base = p(x > 0 ? 642 : 612, x > 0 ? 118 : 112, x * 0.035);
  const tip = p(x > 0 ? 652 : 625, x > 0 ? 85 : 75, x * 0.05);
  const outer = capsule(base, tip, 0.022, 0.004).scale([1, 1, 1]);
  const hollow = capsule(base, tip, 0.014, 0.002).move(x * 0.012, 0.004, 0.006);
  return smoothSubtract(0.004, outer, hollow);
};
const ears = union(ear(-1), ear(1)).name("ears");

const eyes = union(
  ellipsoid([0.012, 0.016, 0.021]).rotate(-20, 0, 0).move(...p(628, 162, EYE_X)).material(eyeMat),
).mirror("x").name("eyes");
const lids = tube([p(616, 160, EYE_X - 0.002), p(627, 153, EYE_X + 0.004), p(640, 162, EYE_X - 0.004)], 0.005, { smooth: true })
  .mirror("x").material(lidMat);

// ---------- legs ----------
// near (show side, -X) and far (+X); [u, v, radius] from the top down to the coronet
const FRONT_NEAR: [number, number, number][] = [[585, 395, 0.06], [632, 382, 0.045], [698, 360, 0.034], [712, 410, 0.026], [715, 448, 0.029], [706, 468, 0.026]];
const FRONT_FAR: [number, number, number][] = [[565, 420, 0.058], [610, 440, 0.044], [645, 450, 0.033], [622, 485, 0.025], [602, 515, 0.028], [582, 530, 0.025]];
const HIND_FAR: [number, number, number][] = [[255, 455, 0.075], [205, 505, 0.05], [152, 545, 0.034], [133, 560, 0.025], [117, 575, 0.028], [107, 590, 0.025]];
const HIND_NEAR: [number, number, number][] = [[285, 470, 0.075], [228, 528, 0.05], [180, 583, 0.034], [158, 605, 0.025], [140, 622, 0.028], [128, 640, 0.025]];
const NEAR = -0.085;
const FAR = 0.085;

const legs = union(
  leg(FRONT_NEAR, NEAR),
  leg(FRONT_FAR, FAR),
  leg(HIND_FAR, FAR + 0.01),
  leg(HIND_NEAR, NEAR - 0.01),
  // knee and hock knobs, fetlock tufts
  ellipsoid([0.03, 0.03, 0.035]).move(...p(700, 362, NEAR)),
  ellipsoid([0.03, 0.03, 0.035]).move(...p(645, 452, FAR)),
  capsule(p(152, 545, FAR + 0.01), p(160, 528, FAR + 0.01), 0.03, 0.02),
  capsule(p(180, 583, NEAR - 0.01), p(190, 565, NEAR - 0.01), 0.03, 0.02),
).name("legs");

const form = smoothUnion(0.05, torso, neck, smoothUnion(0.03, head, ears), legs);
const body = form.material(ivory);

const hooves = union(
  hoof([706, 468], [684, 500], NEAR),
  hoof([582, 530], [552, 548], FAR),
  hoof([107, 590], [92, 608], FAR + 0.01),
  hoof([128, 640], [116, 660], NEAR - 0.01),
).material(hoofMat).name("hooves");

// ---------- mane ----------
const CREST: [number, number][] = [[602, 108], [578, 118], [556, 145], [536, 185], [515, 230], [495, 270], [478, 298]];
function crestAt(t: number): [number, number] {
  const f = Math.min(Math.max(t, 0), 0.9999) * (CREST.length - 1);
  const i = Math.floor(f);
  const s = f - i;
  return [CREST[i][0] + (CREST[i + 1][0] - CREST[i][0]) * s, CREST[i][1] + (CREST[i + 1][1] - CREST[i][1]) * s];
}
function strand(root: Vec3, dirs: Vec3[], r: number): Shape {
  const pts: Vec3[] = [root];
  let cur = root;
  for (const d of dirs) {
    cur = [cur[0] + d[0], cur[1] + d[1], cur[2] + d[2]];
    pts.push(cur);
  }
  return tube(pts, r, { radiusEnd: r * 0.3, smooth: true });
}
const maneParts: Shape[] = [];
// a core along the crest so the strands grow out of one carved mass
maneParts.push(tube(CREST.map(([u, v]) => p(u - 6, v + 4)), 0.04, { radiusEnd: 0.03, smooth: true }).scale([1.1, 1, 1]));
const MANE_N = 22;
for (let i = 0; i < MANE_N; i++) {
  const t = (i + 0.5) / MANE_N;
  const [u, v] = crestAt(t);
  for (const sideX of [-1, 1]) {
    if (sideX > 0 && i % 3 === 1) continue; // the far side has fewer locks
    const len = (0.75 + 0.45 * Math.sin(t * Math.PI)) * rnd(0.85, 1.15);
    const root = p(u - 2, v + 4, sideX * rnd(0.025, 0.045));
    const o = sideX * rnd(0.012, 0.022);
    const lift = rnd(0.6, 1.3);
    const tipUp = rnd(0.5, 1.4);
    maneParts.push(strand(root, [
      [o, 0.005 * lift, -0.04],
      [o * 1.2, -0.02, -0.055 * len],
      [o, -0.05 * len, -0.05 * len],
      [o * 0.6, -0.04 * len, -0.06 * len],
      [o * 0.3, 0.012 * tipUp, -0.045 * len],
    ], rnd(0.026, 0.038)));
  }
}
// forelock over the brow
maneParts.push(strand(p(608, 112, -0.01), [[-0.02, -0.01, 0.03], [-0.025, -0.02, 0.025], [-0.005, -0.015, 0.0]], 0.014));
maneParts.push(strand(p(600, 108, 0.01), [[0.02, -0.005, 0.03], [0.02, -0.025, 0.02]], 0.012));
const mane = smoothUnion(0.005, ...maneParts).material(hairMat).name("mane");

// ---------- tail ----------
const TAIL_CORE: [number, number][] = [[238, 345], [215, 318], [178, 318], [145, 340], [120, 378], [105, 420], [100, 470], [110, 515]];
const tailParts: Shape[] = [tube(TAIL_CORE.slice(0, 5).map(([u, v]) => p(u, v)), 0.06, { radiusEnd: 0.045, smooth: true })];
// the tail's carved mass, traced from the picture; the locks lie over it
tailParts.push(extrude(curve(side([
  [240, 350], [228, 322], [198, 310], [160, 316], [126, 336], [100, 366], [82, 402], [74, 440], [84, 482],
  [98, 522], [114, 498], [126, 462], [142, 425], [166, 392], [194, 370], [222, 372],
]), { step: 6 }), 0.07, 0.03, "x"));
const TAIL_N = 20;
for (let i = 0; i < TAIL_N; i++) {
  const s = i / (TAIL_N - 1);         // 0: upper locks, 1: lower locks
  const x = (rnd() - 0.5) * 0.14;
  const startAt = 1 + Math.floor(s * 3);
  const pts: Vec3[] = [];
  for (let k = 0; k < TAIL_CORE.length; k++) {
    if (k < startAt - 1) continue;
    const [u, v] = TAIL_CORE[k];
    const spread = Math.max(0, k - startAt + 1) / (TAIL_CORE.length - startAt);
    const du = (s - 0.5) * 60 * spread + Math.sin(k * 1.3 + i) * 10 * spread;
    const dv = (0.5 - s) * 30 * spread - (k === TAIL_CORE.length - 1 ? (s - 0.3) * 30 : 0);
    pts.push(p(u + du, v + dv, x * (0.4 + spread)));
  }
  // a little curl at the tip
  const last = pts[pts.length - 1];
  const prev = pts[pts.length - 2];
  pts.push([last[0], last[1] + (last[1] - prev[1]) * 0.3 + 0.012, last[2] + 0.02]);
  tailParts.push(tube(pts, rnd(0.032, 0.044), { radiusEnd: 0.008, smooth: true }));
}
const tail = smoothUnion(0.006, ...tailParts).material(hairMat).name("tail");

// ---------- saddle cloth (blanket) ----------
const scallops: [number, number][] = [];
for (let u = 478; u >= 282; u -= 14) {
  scallops.push([u, 452], [u - 7, 460]);
}
const CLOTH = [
  [292, 345], [470, 352], [505, 342], [530, 372], [562, 376], [556, 396], [512, 418], [488, 448],
  ...scallops,
  [268, 440], [230, 450], [216, 452], [214, 443], [240, 427], [278, 408], [290, 385],
] as [number, number][];
const clothRegion = extrude(side(CLOTH), 1, 0, "x");
const cloth = form.round(0.004).shell(0.007).intersect(clothRegion);

const art = drawing()
  .line(side(CLOTH).map(([z, y]) => [z, y]), 0.018, { closed: true })
  .line(side([[300, 362], [462, 366], [495, 360], [512, 384], [492, 410], [474, 438], [300, 438], [300, 362]]), 0.006)
  // a carved shell fan low in the middle
  .add(...Array.from({ length: 9 }, (_, i) => drawing().leaf([0, 0], [0, 0.07], 0.018).rotate(-80 + i * 20)
    .move((420 - 400) * S, (700 - 445) * S)))
  // scrolls either side of it
  .spiral([(355 - 400) * S, (700 - 410) * S], 0.035, 1.6, 0.006, { widthEnd: 0.003 })
  .spiral([(470 - 400) * S, (700 - 405) * S], 0.03, 1.6, 0.006, { widthEnd: 0.003, clockwise: true })
  .line(side([[322, 430], [345, 400], [380, 392], [405, 405]]), 0.006, { smooth: true, widthEnd: 0.003 })
  .line(side([[440, 405], [465, 388], [490, 398]]), 0.006, { smooth: true, widthEnd: 0.003 })
  .line(side([[215, 448], [240, 437], [262, 428]]), 0.005, { smooth: true })
  // a gold fringe band above the scallops, a bead in each scallop
  .line(side([[282, 446], [478, 446]]), 0.008)
  .add(...scallops.filter((_, i) => i % 2 === 1).map(([u, v]) => drawing().dot(side([[u, v - 4]])[0], 0.012)))
  // leafy scroll vines along the cloth
  .add(...[330, 380, 440].map((u) => drawing()
    .leaf(side([[u, 425]])[0], side([[u - 14, 412]])[0], 0.012)
    .leaf(side([[u, 425]])[0], side([[u + 14, 412]])[0], 0.012)
    .dot(side([[u, 427]])[0], 0.01)));
const clothArt = (dir: -1 | 1) => sticker(dir < 0 ? art : art.flip("x"), {
  from: [dir * 2, 0, 0], toward: [dir * 0.2, 0, 0], fade: 85,
}).material(gold);
const saddleCloth = cloth.material(red).paint(clothArt(-1)).paint(clothArt(1));

// ---------- saddle ----------
const SEAT = side([[284, 220], [476, 220], [480, 350], [284, 350]]);
const seat = form.round(0.03).intersect(extrude(SEAT, 0.5, 0.0, "x"));
const flap = form.round(0.012).shell(0.012).intersect(extrude(curve(side([[292, 330], [470, 335], [478, 380], [440, 392], [380, 386], [320, 392], [292, 382]])), 1, 0, "x"));
const cantle = tube([p(294, 334, -0.15), p(289, 318, -0.08), p(288, 315, 0), p(289, 318, 0.08), p(294, 334, 0.15)], 0.036, { smooth: true });
const pommel = tube([p(468, 326, -0.13), p(472, 310, -0.06), p(473, 306, 0), p(472, 310, 0.06), p(468, 326, 0.13)], 0.026, { smooth: true });
const piping = form.round(0.029).shell(0.006).intersect(
  subtract(extrude(curve(side([[288, 326], [474, 331], [482, 384], [440, 397], [380, 391], [320, 397], [288, 386]])), 1, 0, "x"),
    extrude(curve(side([[298, 334], [466, 339], [472, 377], [440, 387], [380, 381], [320, 387], [298, 378]])), 1.2, 0, "x")));
const saddle = union(
  smoothUnion(0.02, seat, cantle, pommel, flap).material(red),
  piping.material(gold),
);

// ---------- straps ----------
const skin = (r: number, t: number) => form.round(r).shell(t);
const breastCollar = skin(0.008, 0.008).intersect(band([478, 318], [618, 378], 0.032)).material(teal);
const girth = skin(0.008, 0.008).intersect(band([492, 330], [500, 480], 0.03)).material(teal);
const bridle = skin(0.006, 0.006).intersect(union(
  band([588, 104], [652, 226], 0.022),  // cheek piece, behind the ear down to the noseband
  band([640, 220], [698, 196], 0.02),   // noseband
  band([600, 112], [592, 150], 0.02),   // crown piece behind the ears
)).material(teal);

// rosettes, pressed onto the straps from the show side and the far side
const onSide = (u: number, v: number, r: number, target: Shape) => [-1, 1].map((d) =>
  rosette(r).rotate(0, 0, -d * 90).move(d * 0.25, ...p(u, v).slice(1) as [number, number])
    .dropOnto(target, { dir: [-d, 0, 0], align: true, gap: -0.003 }));
const rosettes = union(
  ...onSide(583, 150, 0.022, form),
  ...onSide(642, 214, 0.02, form),
  ...onSide(562, 350, 0.03, form),
);

export default scene(
  object("horse", body).voxelSize(0.005),
  object("eyes", union(eyes, lids)).voxelSize(0.003).pieces(2),
  object("hooves", hooves).voxelSize(0.004).pieces(4),
  object("mane", mane).voxelSize(0.004),
  object("tail", tail).voxelSize(0.004),
  object("saddle_cloth", saddleCloth).voxelSize(0.003),
  object("saddle", saddle).voxelSize(0.003),
  object("bridle", bridle).voxelSize(0.003),
  object("breast_collar", union(breastCollar, girth)).voxelSize(0.004),
  object("rosettes", rosettes).voxelSize(0.002).pieces(6),
);
