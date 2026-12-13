// Saber-tooth cat skeleton (Smilodon-like) on a museum base, in a low stalking pose.
// About 1.9 m long. Faces +Z, the base stands on y = 0. Every bone is built from simple
// shapes: long bones are capsules with knobby ends, vertebrae follow one curved spine,
// ribs are tubes that hang from it.
import {
  box, capsule, crevices, curve, ellipsoid, extrude, group, material, noise, object, scene,
  smoothSubtract, smoothUnion, sphere, tube, union,
  type Shape, type Vec3,
} from "codeto3d";

// ---------- materials ----------
const boneLayers = [
  { name: "stain", color: "#9a6430", opacity: 0.5, mask: noise({ scale: 0.06, amount: 0.4, softness: 0.9, seed: 3 }) },
  { name: "speck", color: "#8a5a2a", opacity: 0.6, mask: noise({ scale: 0.0035, amount: 0.07, softness: 0.3, seed: 9 }) },
  { name: "grime", color: "#8c6234", blend: "multiply" as const, opacity: 0.8, mask: crevices({ width: 0.012, amount: 0.7 }) },
];
const boneMat = material({
  name: "bone", color: "#d8a964", roughness: 0.55,
  pattern: { kind: "stone", color2: "#bf8c4c", scale: 0.015, bump: 0.5 },
  layers: boneLayers,
});
const toothMat = material({
  name: "tooth", color: "#ecd6a4", roughness: 0.35,
  layers: [{ name: "root", color: "#b88a4c", opacity: 0.5, mask: noise({ scale: 0.03, amount: 0.3, seed: 5 }) }],
});
const woodMat = material({
  name: "base", color: "#4a2a20", roughness: 0.65,
  pattern: { kind: "grain", color2: "#3a2018", scale: 0.01, bump: 0.3 },
});
const rodMat = material({ name: "rod", color: "#1b1816", metallic: 0.7, roughness: 0.45 });

// ---------- vector helpers ----------
const add = (a: Vec3, b: Vec3): Vec3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const sub = (a: Vec3, b: Vec3): Vec3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const mul = (a: Vec3, s: number): Vec3 => [a[0] * s, a[1] * s, a[2] * s];
const len = (a: Vec3) => Math.hypot(a[0], a[1], a[2]);
const norm = (a: Vec3): Vec3 => mul(a, 1 / len(a));
const lerp = (a: Vec3, b: Vec3, t: number): Vec3 => add(a, mul(sub(b, a), t));
const flipX = (a: Vec3): Vec3 => [-a[0], a[1], a[2]];

/** A long bone: a shaft with knobby ends (heads and condyles). */
function longBone(a: Vec3, b: Vec3, r: number, endA = r * 1.6, endB = r * 1.5, twinB = false): Shape {
  const d = norm(sub(b, a));
  const parts: Shape[] = [
    capsule(a, b, r),
    sphere(endA).move(...add(a, mul(d, endA * 0.4))),
  ];
  if (twinB) {
    // two condyles side by side, like the bottom of a femur or humerus
    const c = add(b, mul(d, -endB * 0.4));
    parts.push(sphere(endB * 0.8).move(c[0] + endB * 0.55, c[1], c[2]));
    parts.push(sphere(endB * 0.8).move(c[0] - endB * 0.55, c[1], c[2]));
  } else {
    parts.push(sphere(endB).move(...add(b, mul(d, -endB * 0.4))));
  }
  return smoothUnion(r * 0.9, ...parts);
}

/** A curved claw starting at `p`, pointing along `f` (flat direction) and hooking down. */
function claw(p: Vec3, f: Vec3, size: number): Shape {
  const a = add(p, add(mul(f, size * 0.5), [0, size * 0.25, 0]));
  const b = add(p, add(mul(f, size * 0.95), [0, -size * 0.2, 0]));
  const c = add(p, add(mul(f, size * 1.1), [0, -size * 0.75, 0]));
  return tube([p, a, b, c], size * 0.22, { radiusEnd: size * 0.03, smooth: true });
}

/**
 * A paw. `w` is the wrist (or hock), `f` the forward direction on the floor, `inner` +1 or
 * -1 (the side toward the body's middle), `digits` 5 for a front paw (with a dewclaw), 4
 * for a hind paw. `meta` is how long the palm bones are.
 */
function paw(w: Vec3, f: Vec3, inner: number, digits: 4 | 5, meta: number): Shape {
  const parts: Shape[] = [];
  const side: Vec3 = [1, 0, 0];
  // carpals / tarsals: a cluster of small knobs
  parts.push(ellipsoid([0.026, 0.02, 0.022]).move(...w));
  parts.push(sphere(0.012).move(...add(w, [0.012, -0.012, 0.012])));
  parts.push(sphere(0.012).move(...add(w, [-0.012, -0.012, 0.012])));
  const lat = [0.024, 0.008, -0.008, -0.024];
  const reach = [0.88, 1, 1, 0.9];
  for (let k = 0; k < 4; k++) {
    const o = lat[k] * inner;
    const m0 = add(w, add(mul(side, o * 0.45), add(mul(f, 0.008), [0, -0.018, 0])));
    const knuckle: Vec3 = add([w[0], 0.02, w[2]], add(mul(side, o), mul(f, meta * reach[k])));
    parts.push(longBone(m0, knuckle, 0.0065, 0.009, 0.0085));
    const spread = mul(side, o * 0.35);
    const p1 = add(knuckle, add(add(mul(f, 0.03), spread), [0, -0.005, 0]));
    parts.push(longBone(knuckle, p1, 0.0055, 0.007, 0.007));
    const p2 = add(p1, add(mul(f, 0.017), [0, -0.002, 0]));
    parts.push(longBone(p1, p2, 0.005, 0.0065, 0.0065));
    parts.push(claw(add(p2, [0, 0.002, 0]), f, 0.03));
  }
  if (digits === 5) {
    // the dewclaw: a short inner toe up on the side of the paw
    const o = 0.032 * inner;
    const m0 = add(w, [o * 0.6, -0.012, 0.005]);
    const k1 = add(w, add([o, -0.03, 0], mul(f, 0.02)));
    parts.push(longBone(m0, k1, 0.005, 0.007, 0.0065));
    const p1 = add(k1, add(mul(f, 0.02), [0, -0.008, 0]));
    parts.push(longBone(k1, p1, 0.004, 0.0055, 0.005));
    parts.push(claw(p1, f, 0.02));
  }
  return union(...parts);
}

// ---------- the spine: one curve from the skull to the tail tip ----------
// [y, z] control points, head to tail
const SPINE_CTRL: [number, number][] = [
  [0.585, 0.6], [0.63, 0.52], [0.7, 0.44], [0.77, 0.36], [0.82, 0.24], [0.845, 0.1],
  [0.85, -0.05], [0.84, -0.22], [0.83, -0.4], [0.815, -0.55], [0.795, -0.67],
  [0.77, -0.79], [0.72, -0.9], [0.65, -0.99], [0.58, -1.06],
];
function catmull(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: number): Vec3 {
  const t2 = t * t, t3 = t2 * t;
  return [0, 1, 2].map((i) =>
    0.5 * (2 * p1[i] + (-p0[i] + p2[i]) * t + (2 * p0[i] - 5 * p1[i] + 4 * p2[i] - p3[i]) * t2 +
      (-p0[i] + 3 * p1[i] - 3 * p2[i] + p3[i]) * t3)) as Vec3;
}
const ctrl: Vec3[] = SPINE_CTRL.map(([y, z]) => [0, y, z]);
const dense: Vec3[] = [];
for (let i = 0; i < ctrl.length - 1; i++) {
  const p0 = ctrl[Math.max(i - 1, 0)], p1 = ctrl[i], p2 = ctrl[i + 1], p3 = ctrl[Math.min(i + 2, ctrl.length - 1)];
  for (let s = 0; s < 20; s++) dense.push(catmull(p0, p1, p2, p3, s / 20));
}
dense.push(ctrl[ctrl.length - 1]);
const cum: number[] = [0];
for (let i = 1; i < dense.length; i++) cum.push(cum[i - 1] + len(sub(dense[i], dense[i - 1])));
const SPINE_LEN = cum[cum.length - 1];
/** Position and tangent (pointing toward the tail) at arc length s. */
function spineAt(s: number): { p: Vec3; t: Vec3; up: Vec3 } {
  s = Math.min(Math.max(s, 0), SPINE_LEN - 1e-6);
  let i = 1;
  while (cum[i] < s) i++;
  const u = (s - cum[i - 1]) / (cum[i] - cum[i - 1]);
  const p = lerp(dense[i - 1], dense[i], u);
  const t = norm(sub(dense[i], dense[i - 1]));
  const up: Vec3 = norm([0, -t[2], t[1]]);
  return { p, t, up };
}

type VKind = "atlas" | "axis" | "cervical" | "thoracic" | "lumbar" | "sacral" | "caudal";
interface Vert { kind: VKind; s: number; size: number; spine: number; tilt: number; span: number }

/** One vertebra at arc length s along the spine. */
function vertebra(v: Vert): Shape {
  const { p, t, up } = spineAt(v.s);
  const r = v.size;
  const half = v.span * 0.4;
  const parts: Shape[] = [capsule(add(p, mul(t, -half)), add(p, mul(t, half)), r)];
  const x: Vec3 = [1, 0, 0];
  if (v.kind === "atlas") {
    // wide wings
    parts.push(ellipsoid([r * 3.2, r * 0.7, r * 1.3]).move(...add(p, mul(up, r * 0.5))));
  } else if (v.kind !== "caudal" || v.spine > 0) {
    // neural arch
    parts.push(capsule(add(p, mul(up, r * 0.5)), add(p, mul(up, r * 1.6)), r * 0.65));
    // the spinous process, leaning back (tilt > 0) or forward
    if (v.spine > 0) {
      const top = add(add(p, mul(up, r * 1.4 + v.spine)), mul(t, v.tilt * v.spine));
      if (v.kind === "axis") {
        // the axis has a long low crest instead of a spike
        parts.push(capsule(add(add(p, mul(up, r * 1.8)), mul(t, -half * 1.4)), add(top, mul(t, half)), r * 0.4));
      } else {
        parts.push(capsule(add(p, mul(up, r * 1.3)), top, r * 0.36, r * 0.25));
      }
    }
    // transverse processes
    if (v.kind === "cervical" || v.kind === "axis") {
      for (const sx of [1, -1]) {
        const a = add(p, add(mul(x, sx * r * 0.6), mul(up, -r * 0.1)));
        const b = add(add(p, mul(x, sx * r * 2.2)), add(mul(up, -r * 0.6), mul(t, -r * 0.6)));
        parts.push(capsule(a, b, r * 0.45, r * 0.3));
      }
    } else if (v.kind === "lumbar") {
      for (const sx of [1, -1]) {
        const a = add(p, mul(x, sx * r * 0.6));
        const b = add(add(p, mul(x, sx * r * 2.8)), add(mul(up, -r * 0.7), mul(t, -r * 1.0)));
        parts.push(capsule(a, b, r * 0.3, r * 0.2));
      }
    } else if (v.kind === "thoracic") {
      for (const sx of [1, -1]) {
        parts.push(capsule(add(p, mul(up, r * 0.6)), add(p, add(mul(x, sx * r * 1.5), mul(up, r * 0.9))), r * 0.35));
      }
    } else if (v.kind === "sacral") {
      parts.push(ellipsoid([r * 2.6, r * 0.9, v.span * 0.7]).move(...add(p, mul(up, r * 0.3))));
    } else if (v.kind === "caudal") {
      for (const sx of [1, -1]) {
        parts.push(capsule(p, add(p, mul(x, sx * r * 1.6)), r * 0.3, r * 0.2));
      }
    }
  }
  return smoothUnion(r * 0.35, ...parts);
}

// vertebrae list, head to tail
const verts: Vert[] = [];
{
  let s = 0.03;
  const step = (kind: VKind, n: number, gap: number, size: (i: number) => number,
    spine: (i: number) => number, tilt: (i: number) => number) => {
    for (let i = 0; i < n; i++) {
      verts.push({ kind, s, size: size(i), spine: spine(i), tilt: tilt(i), span: gap });
      s += gap;
    }
  };
  step("atlas", 1, 0.04, () => 0.017, () => 0, () => 0);
  step("axis", 1, 0.055, () => 0.017, () => 0.03, () => 0.4);
  step("cervical", 5, 0.048, (i) => 0.019 + i * 0.0006, (i) => 0.012 + i * 0.008, () => 0.1);
  // thoracic: tall spines at the withers, shorter toward the back
  step("thoracic", 13, 0.045, (i) => 0.019 + i * 0.0005,
    (i) => (i < 9 ? 0.1 - i * 0.006 : 0.05 - (i - 9) * 0.005), (i) => (i < 10 ? 0.55 - i * 0.05 : -0.1));
  step("lumbar", 7, 0.047, (i) => 0.023 + Math.min(i, 4) * 0.0008, () => 0.042, () => -0.35);
  step("sacral", 1, 0.075, () => 0.02, () => 0.025, () => 0.3);
  step("caudal", 13, 0, () => 0, () => 0, () => 0); // placed below with shrinking gaps
  verts.length -= 13;
  for (let i = 0; i < 11; i++) {
    const g = 0.034 - i * 0.0012;
    verts.push({ kind: "caudal", s, size: 0.0125 - i * 0.0006, spine: i < 4 ? 0.012 - i * 0.003 : 0, tilt: 0.5, span: g });
    s += g;
  }
}
const thoracic = verts.filter((v) => v.kind === "thoracic");

const neckShape = union(...verts.filter((v) => ["atlas", "axis", "cervical"].includes(v.kind)).map(vertebra));
const backShape = union(...verts.filter((v) => ["thoracic", "lumbar", "sacral"].includes(v.kind)).map(vertebra));
const tailShape = union(...verts.filter((v) => v.kind === "caudal").map(vertebra));

// ---------- ribs and sternum ----------
const STERNUM: Vec3[] = [[0, 0.47, 0.35], [0, 0.415, 0.27], [0, 0.375, 0.17], [0, 0.355, 0.07], [0, 0.36, -0.02]];
const ribParts: Shape[] = [];
thoracic.forEach((v, i) => {
  const { p } = spineAt(v.s);
  const w = 0.1 + 0.075 * Math.sin(Math.min(i / 8, 1) * Math.PI * 0.5) - (i > 9 ? (i - 9) * 0.008 : 0);
  const depth = i < 6 ? 0.34 + i * 0.024 : 0.48 - (i - 6) * 0.035;
  const sweep = 0.02 + i * 0.008;
  const trueRib = i < 9;
  for (const sx of [1, -1]) {
    const p0: Vec3 = add(p, [sx * 0.018, 0.012, 0]);
    const p1: Vec3 = [sx * w * 0.75, p[1] + 0.005, p[2] - 0.012];
    const p2: Vec3 = [sx * w, p[1] - depth * 0.35, p[2] - 0.03 - sweep * 0.3];
    const p3: Vec3 = [sx * w * 0.85, p[1] - depth * 0.72, p[2] - 0.035 - sweep * 0.65];
    const p4: Vec3 = [sx * w * 0.5, p[1] - depth * 0.93, p[2] - 0.02 - sweep];
    const pts = trueRib ? [p0, p1, p2, p3, p4] : [p0, p1, p2, lerp(p2, p3, 0.8)];
    ribParts.push(tube(pts, 0.0095, { radiusEnd: 0.0075, smooth: true }));
    if (trueRib) {
      // costal cartilage to the sternum
      const st = lerp(STERNUM[0], STERNUM[STERNUM.length - 1], Math.min(i / 8, 1));
      ribParts.push(tube([p4, lerp(p4, st, 0.5), add(st, [sx * 0.008, 0, 0])], 0.0055, { smooth: true }));
    }
  }
});
for (let i = 0; i < STERNUM.length - 1; i++) {
  ribParts.push(longBone(STERNUM[i], lerp(STERNUM[i], STERNUM[i + 1], 0.85), 0.009, 0.012, 0.011));
}
const ribcage = union(...ribParts);

// ---------- shoulder blades ----------
function scapula(sx: number): Shape {
  // outline in [z, y], seen from the side
  const blade = extrude(curve([
    [0.37, 0.62], [0.34, 0.66], [0.26, 0.82], [0.25, 0.88], [0.3, 0.92], [0.37, 0.915], [0.42, 0.87], [0.415, 0.7],
  ]), 0.009, 0.004, "x");
  const ridge = extrude([[0.38, 0.64], [0.355, 0.68], [0.325, 0.9], [0.34, 0.9], [0.39, 0.67]], 0.022, 0.004, "x")
    .move(sx * 0.011, 0, 0);
  const glenoid = sphere(0.022).move(sx * 0.004, 0.6, 0.375);
  return smoothUnion(0.008, blade, ridge, glenoid)
    .rotateAround([0, 0.62, 0.37], 0, 0, sx * 14) // top leans in toward the spine
    .move(sx * 0.145, 0, 0);
}

// ---------- pelvis ----------
function pelvisSide(sx: number): Shape {
  const ilium = extrude(curve([[-0.53, 0.865], [-0.56, 0.815], [-0.68, 0.72], [-0.73, 0.715], [-0.735, 0.74], [-0.63, 0.87]]), 0.014, 0.006, "x")
    .rotateAround([0, 0.72, -0.72], 0, sx * -12, 0)
    .move(sx * 0.085, 0, 0);
  // ischium and pubis: a plate with an oval hole, below and behind the hip joint
  const plate = smoothSubtract(0.004,
    extrude(curve([[-0.7, 0.715], [-0.83, 0.71], [-0.865, 0.685], [-0.855, 0.645], [-0.8, 0.625], [-0.74, 0.628], [-0.705, 0.665]]), 0.013, 0.006, "x"),
    ellipsoid([0.02, 0.011, 0.022]).move(0, 0.667, -0.79),
  ).rotateAround([0, 0.7, -0.72], 0, sx * 8, 0).move(sx * 0.075, 0, 0);
  const loop = plate;
  const cup = sphere(0.025).move(sx * 0.1, 0.71, -0.72);
  return smoothUnion(0.012, ilium, loop, cup);
}

// ---------- legs ----------
interface Fore { shoulder: Vec3; elbow: Vec3; wrist: Vec3; dir: Vec3 }
function foreLeg(sx: number, L: Fore): Shape {
  const humerus = longBone(L.shoulder, L.elbow, 0.023, 0.034, 0.028, true);
  // ulna with the elbow point (olecranon) sticking up behind the elbow
  const ole = add(L.elbow, [0, 0.03, -0.03]);
  const ulna = longBone(ole, add(L.wrist, [-sx * 0.008, 0.012, -0.006]), 0.013, 0.019, 0.015);
  const radius = longBone(add(L.elbow, [sx * 0.012, -0.018, 0.012]), add(L.wrist, [sx * 0.008, 0.012, 0.006]), 0.014, 0.017, 0.019);
  return union(humerus, ulna, radius, paw(L.wrist, L.dir, -sx, 5, 0.06));
}
interface Hind { hip: Vec3; knee: Vec3; hock: Vec3; dir: Vec3 }
function hindLeg(sx: number, L: Hind): Shape {
  const femur = longBone(L.hip, L.knee, 0.021, 0.03, 0.027, true);
  const patella = ellipsoid([0.01, 0.016, 0.009]).move(...add(L.knee, [0, 0.008, 0.024]));
  const tibia = longBone(add(L.knee, [0, -0.01, 0]), L.hock, 0.019, 0.028, 0.022);
  const fibula = capsule(add(L.knee, [sx * 0.02, -0.02, -0.01]), add(L.hock, [sx * 0.016, 0.02, 0]), 0.0055);
  // heel bone sticking up and back
  const heel = capsule(add(L.hock, [0, -0.01, 0.005]), add(L.hock, [0, 0.03, -0.045]), 0.011, 0.013);
  return union(femur, patella, tibia, fibula, heel, paw(add(L.hock, [0, -0.02, 0.01]), L.dir, -sx, 4, 0.13));
}

// Each leg in the stalking pose (x of the near side is negative: the cat's right).
const FORE_R: Fore = { shoulder: [-0.16, 0.59, 0.37], elbow: [-0.16, 0.33, 0.215], wrist: [-0.13, 0.07, 0.37], dir: norm([0.08, 0, 1]) };
const FORE_L: Fore = { shoulder: [0.16, 0.59, 0.37], elbow: [0.165, 0.34, 0.25], wrist: [0.135, 0.075, 0.48], dir: norm([-0.05, 0, 1]) };
const HIND_R: Hind = { hip: [-0.115, 0.71, -0.72], knee: [-0.14, 0.43, -0.55], hock: [-0.125, 0.18, -0.78], dir: norm([0.05, 0, 1]) };
const HIND_L: Hind = { hip: [0.115, 0.71, -0.72], knee: [0.14, 0.45, -0.6], hock: [0.125, 0.185, -0.88], dir: norm([-0.05, 0, 1]) };

// ---------- the skull (local: origin at the back of the skull, +Z forward) ----------
const SKULL_AT: Vec3 = [0, 0.585, 0.615];
const SKULL_PITCH = 16;
const JAW_OPEN = 40;
const HINGE: Vec3 = [0, -0.032, 0.085];

function skullShape(): Shape {
  // a narrow braincase; the wide cheek arches stand clear of it
  const cranium = smoothUnion(0.02,
    ellipsoid([0.052, 0.05, 0.1]).move(0, 0.04, 0.07),
    ellipsoid([0.066, 0.05, 0.026]).move(0, 0.035, 0.0), // the back (occiput)
    extrude([[-0.012, 0.055], [-0.005, 0.085], [0.06, 0.1], [0.13, 0.105], [0.17, 0.09], [0.05, 0.05]], 0.006, 0.0025, "x"), // crest
  );
  const face = smoothUnion(0.018,
    box([0.084, 0.078, 0.08], 0.02).move(0, 0.024, 0.224),
    ellipsoid([0.042, 0.04, 0.08]).move(0, 0.07, 0.195),      // high nose bridge
    ellipsoid([0.034, 0.028, 0.035]).move(0.045, 0.075, 0.175), // brow over each eye
    ellipsoid([0.034, 0.028, 0.035]).move(-0.045, 0.075, 0.175),
    ellipsoid([0.022, 0.05, 0.032]).move(0.038, 0.0, 0.245),  // saber roots
    ellipsoid([0.022, 0.05, 0.032]).move(-0.038, 0.0, 0.245),
    ellipsoid([0.046, 0.022, 0.07]).move(0, -0.018, 0.15),    // palate
  );
  const arch = (sx: number) => tube(
    [[sx * 0.046, 0.004, 0.035], [sx * 0.094, -0.006, 0.09], [sx * 0.092, 0.01, 0.15], [sx * 0.052, 0.03, 0.195]],
    0.0105, { smooth: true }).scale([1, 1.6, 1]);
  const postOrbital = (sx: number) => capsule([sx * 0.064, 0.082, 0.15], [sx * 0.078, 0.052, 0.148], 0.0055, 0.004);
  const condyles = union(sphere(0.012).move(0.02, -0.004, -0.012), sphere(0.012).move(-0.02, -0.004, -0.012));
  const solid = smoothUnion(0.012, cranium, face, arch(1), arch(-1), postOrbital(1), postOrbital(-1), condyles);
  // eye sockets, the nose opening, and the deep hollows between braincase and cheek arches
  return smoothSubtract(0.005, solid,
    sphere(0.029).move(0.06, 0.05, 0.168), sphere(0.029).move(-0.06, 0.05, 0.168),
    ellipsoid([0.018, 0.022, 0.025]).move(0, 0.045, 0.272),
    ellipsoid([0.028, 0.026, 0.05]).move(0.078, 0.01, 0.095),
    ellipsoid([0.028, 0.026, 0.05]).move(-0.078, 0.01, 0.095),
    sphere(0.009).move(0.05, 0.02, 0.215), sphere(0.009).move(-0.05, 0.02, 0.215), // small holes below the eyes
  );
}

function upperTeeth(): Shape {
  const teeth: Shape[] = [];
  // the sabers: long, flat, curving back a little
  for (const sx of [1, -1]) {
    const saber = tube([[0, 0, 0], [0, -0.07, -0.004], [0, -0.13, -0.016], [0, -0.17, -0.034]], 0.014,
      { radiusEnd: 0.0015, smooth: true }).scale([0.5, 1, 1]).move(sx * 0.038, -0.01, 0.245);
    teeth.push(saber);
    // cheek teeth (blades)
    for (let k = 0; k < 3; k++) {
      teeth.push(capsule([0, 0, 0], [0, -0.016, 0.002], 0.0055, 0.0012).move(sx * (0.042 - k * 0.002), -0.025, 0.2 - k * 0.022));
    }
  }
  for (let k = 0; k < 6; k++) {
    const x = -0.022 + k * 0.0088;
    teeth.push(capsule([x, -0.02, 0.272 - Math.abs(x) * 0.25], [x, -0.04, 0.275 - Math.abs(x) * 0.25], 0.0042, 0.0018));
  }
  return union(...teeth);
}

function jawShape(): Shape {
  const ramus = (sx: number) => smoothUnion(0.008,
    tube([[sx * 0.058, -0.034, 0.085], [sx * 0.045, -0.05, 0.16], [sx * 0.03, -0.054, 0.235], [sx * 0.016, -0.054, 0.27]],
      0.01, { smooth: true }),
    tube([[sx * 0.054, -0.05, 0.1], [sx * 0.044, -0.064, 0.16], [sx * 0.03, -0.068, 0.23]], 0.009, { smooth: true }),
  );
  const coronoid = (sx: number) => capsule([sx * 0.052, -0.04, 0.11], [sx * 0.056, -0.008, 0.1], 0.008, 0.005);
  const condyle = capsule([0.048, -0.032, 0.085], [-0.048, -0.032, 0.085], 0.009);
  const condyleCap = (sx: number) => sphere(0.011).move(sx * 0.068, -0.032, 0.085);
  // the flange on the chin that sits in front of the sabers
  const flange = smoothUnion(0.008,
    box([0.046, 0.04, 0.02], 0.008).move(0, -0.07, 0.266),
    ellipsoid([0.012, 0.03, 0.018]).move(0.024, -0.08, 0.256),
    ellipsoid([0.012, 0.03, 0.018]).move(-0.024, -0.08, 0.256),
  );
  return smoothUnion(0.012, ramus(1), ramus(-1), coronoid(1), coronoid(-1), condyle, condyleCap(1), condyleCap(-1), flange);
}
function lowerTeeth(): Shape {
  const teeth: Shape[] = [];
  for (const sx of [1, -1]) {
    teeth.push(capsule([sx * 0.021, -0.048, 0.266], [sx * 0.023, -0.024, 0.262], 0.0055, 0.0015)); // small canine
    for (let k = 0; k < 3; k++) {
      teeth.push(capsule([0, 0, 0], [0, 0.016, 0], 0.0055, 0.0012).move(sx * (0.04 - k * 0.003), -0.046, 0.165 + k * 0.024));
    }
  }
  for (let k = 0; k < 4; k++) {
    const x = -0.012 + k * 0.008;
    teeth.push(capsule([x, -0.05, 0.274], [x, -0.034, 0.276], 0.0035, 0.0016));
  }
  return union(...teeth);
}

/** Puts a shape built in the skull frame into the world. */
const SKULL_SCALE = 1.33;
const toWorld = (s: Shape) => s.scale(SKULL_SCALE).rotate(SKULL_PITCH, 0, 0).move(...SKULL_AT);
const openJaw = (s: Shape) => toWorld(s.rotateAround(HINGE, JAW_OPEN, 0, 0));

// ---------- base and rod ----------
const BASE_H = 0.14;
const base = smoothUnion(0.004,
  box([0.95, 0.12, 2.05], 0.006).move(0, 0.06, -0.06),
  box([0.9, 0.025, 2.0], 0.006).move(0, 0.1275, -0.06), // a smaller step on top
);
const rod = union(
  capsule([0, -0.02, 0.2], [0, 0.835, 0.2], 0.007),
  box([0.12, 0.004, 0.06], 0.001).move(0, 0.002, 0.2), // flat plate on the base
);

// ---------- scene ----------
const HIP_SHIFT = 0.1; // the back got shorter: hips and hind legs move forward this much
const bone = (name: string, s: Shape) => object(name, s.material(boneMat)).voxelSize(0.0025);

const skeleton = group("skeleton",
  object("skull", union(toWorld(skullShape()).material(boneMat), toWorld(upperTeeth()).material(toothMat))).voxelSize(0.002),
  object("jaw", union(openJaw(jawShape()).material(boneMat), openJaw(lowerTeeth()).material(toothMat))).voxelSize(0.002),
  bone("neck", neckShape),
  bone("spine", backShape),
  bone("tail", tailShape),
  bone("ribs", ribcage),
  bone("scapula_l", scapula(1)),
  bone("scapula_r", scapula(-1)),
  bone("pelvis", union(pelvisSide(1), pelvisSide(-1)).move(0, 0, HIP_SHIFT)),
  bone("foreleg_l", foreLeg(1, FORE_L)),
  bone("foreleg_r", foreLeg(-1, FORE_R)),
  bone("hindleg_l", hindLeg(1, HIND_L).move(0, 0, HIP_SHIFT)),
  bone("hindleg_r", hindLeg(-1, HIND_R).move(0, 0, HIP_SHIFT)),
).position(0, BASE_H, 0);

export default scene(
  object("base", base.material(woodMat)).voxelSize(0.006),
  object("rod", rod.material(rodMat)).position(0, BASE_H, 0).voxelSize(0.002),
  skeleton,
);
