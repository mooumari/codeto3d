// Film-style stylized head: "Mara", a curious 10-year-old girl. Head, neck and top of shoulders.
// Faces +Z, +X is her left. Built around the middle of the skull (HC).
import {
  box, capsule, cylinder, drawing, group, ellipsoid, extrude, intersect, material, object, scene, smoothIntersect, smoothSubtract,
  smoothUnion, sphere, subtract, torus, tube, union, wedge, random,
  type Shape, type Vec3,
} from "codeto3d";

// ---------- materials ----------
// The film look lives in the materials (no hand work in Blender): skin lets light under it
// (subsurface, red goes farthest) with a soft shine and a faint varnish; the cornea is a
// clear, light-bending shell (transmission, ior); hair and cloth catch a soft sheen.
const skin = material({
  name: "skin", color: "#f2c3a2", roughness: 0.46, specular: 0.84, clearcoat: 0.06, clearcoatRoughness: 0.35,
  subsurface: 0.38, subsurfaceColor: "#ffa27c", subsurfaceRadius: 0.006,
});
const eyeWhite = material({ name: "eye", color: "#efe7df", roughness: 0.3, subsurface: 0.15, subsurfaceColor: "#ffbcaa", subsurfaceRadius: 0.002 });
const corneaMat = material({ name: "cornea", color: "#ffffff", roughness: 0, transmission: 1, ior: 1.376 });
const lashMat = material({ name: "lashes", color: "#2b1810", roughness: 0.65, sheenColor: "#959595", sheenRoughness: 0.5 });
const browMat = material({ name: "brows", color: "#4c2617", roughness: 0.65, sheenColor: "#959595", sheenRoughness: 0.5 });
const knit = { roughness: 0.85, specular: 0.6, sheenColor: "#aaaaaa", sheenRoughness: 0.5 } as const;
const topMat = material({ name: "shirt", color: "#4a8a86", ...knit, pattern: { kind: "fabric", scale: 0.0012, bump: 0.3, amount: 0.25 } });

// ---------- helpers ----------
const HC: Vec3 = [0, 0.265, 0];
const h = (x: number, y: number, z: number): Vec3 => [HC[0] + x, HC[1] + y, HC[2] + z];
const add = (a: Vec3, b: Vec3, k = 1): Vec3 => [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k];
const neg = (v: Vec3): Vec3 => [-v[0], -v[1], -v[2]];
const D2R = Math.PI / 180;
/** the side of the plane through `at` that `n` points to */
const halfSpace = (n: Vec3, at: Vec3) => box(2).move(0, 1, 0).aim(at, add(at, n));
/** a point on a sphere of radius r: `az` degrees around from +Z toward +X, `el` degrees up */
const sph = (r: number, az: number, el: number): Vec3 =>
  [r * Math.cos(el * D2R) * Math.sin(az * D2R), r * Math.sin(el * D2R), r * Math.cos(el * D2R) * Math.cos(az * D2R)];

// ---------- big forms ----------
// key heights (from the skull middle): crown +0.10, brow 0, eyes -0.022, nose tip -0.053, mouth -0.076, chin -0.112
const cranium = ellipsoid([0.089, 0.096, 0.098]).move(...h(0, 0.006, -0.012));
const faceEgg = ellipsoid([0.064, 0.074, 0.066]).move(...h(0, -0.036, 0.022));
const forehead = ellipsoid([0.07, 0.046, 0.05]).move(...h(0, 0.008, 0.042));
const cheeks = sphere(0.03).move(...h(0.035, -0.05, 0.047)).mirror("x");
const mouthMass = ellipsoid([0.034, 0.024, 0.03]).move(...h(0, -0.074, 0.056));
const chin = ellipsoid([0.017, 0.013, 0.013]).move(...h(0, -0.1, 0.06));
const jaw = ellipsoid([0.04, 0.03, 0.045]).move(...h(0, -0.088, 0.028));
const underEyes = ellipsoid([0.018, 0.01, 0.011]).rotate(0, 0, -8).move(...h(0.035, -0.046, 0.064)).mirror("x");
const smileCheeks = sphere(0.011).move(...h(0.026, -0.068, 0.072)).mirror("x");
const face = smoothUnion(0.026, cranium, faceEgg, forehead, cheeks, mouthMass, chin, jaw, underEyes);

// ---------- eyes: opening, lids, crease ----------
const EYE_R = 0.0235;
const EYE_C = h(0.036, -0.022, 0.066);
const EYE_TURN = 7; // degrees each eye turns outward
const R = EYE_R;
// eye-local frame: origin at the eye's middle, looking along +Z, +X outward
const UP_N: Vec3 = [0.14, 1, -0.72];
const UP_AT: Vec3 = [0, R * 0.43, R * 0.9];
const LO_N: Vec3 = [0.12, -1, -0.34];
const LO_AT: Vec3 = [0, -R * 0.55, R * 0.83];
const inEye = (s: Shape) => s.rotate(0, EYE_TURN, 0).move(...EYE_C).mirror("x");
const opening = inEye(intersect(
  sphere(R + 0.007),
  halfSpace(neg(UP_N), UP_AT), halfSpace(neg(LO_N), LO_AT), halfSpace([0, 0, 1], [0, 0, R * 0.1]),
));
const socket = sphere(R + 0.0006).move(...EYE_C).mirror("x");
const UP_T = 0.0048, LO_T = 0.0028;
const lidShell = (t: number) => subtract(sphere(R + 0.0006 + t), sphere(R + 0.0006));
const frontHalf = halfSpace([0, 0, 1], [0, 0, -R * 0.2]);
const upperLid = smoothIntersect(0.0014, lidShell(UP_T), halfSpace(UP_N, UP_AT), frontHalf);
const lowerLid = smoothIntersect(0.0014, lidShell(LO_T), halfSpace(LO_N, LO_AT), frontHalf);
const lids = inEye(union(upperLid, lowerLid));
// the fold above the upper lid
const CREASE = [[-62, 22], [-40, 44], [-10, 53], [20, 52], [48, 42], [70, 22]].map(([az, el]) => sph(R + UP_T + 0.0014, az, el));
const crease = inEye(tube(CREASE, 0.0015, { smooth: true, radiusEnd: 0.0007 }));
// the soft bag under the lower lid (kept subtle on a child)
const underEye = inEye(tube([-50, -20, 10, 40].map((az) => sph(R + LO_T + 0.0016, az, -40 + Math.abs(az) * 0.15)), 0.0009, { smooth: true }));

// ---------- nose ----------
// small and a little upturned: a narrow bridge, a round tip, soft wings, nostrils seen from below
const noseShape = smoothUnion(0.005,
  capsule(h(0, -0.016, 0.084), h(0, -0.045, 0.0985), 0.0058, 0.0052),
  sphere(0.0066).move(...h(0, -0.0488, 0.0978)),                                     // tip
  ellipsoid([0.0046, 0.0042, 0.0056]).move(...h(0.0089, -0.053, 0.0905)).mirror("x"), // wings
);
const nostrils = ellipsoid([0.002, 0.001, 0.003]).rotate(-6, 24, 0).move(...h(0.005, -0.0551, 0.0925)).mirror("x");
const alarGroove = tube([h(0.0105, -0.0478, 0.093), h(0.0136, -0.0515, 0.0885), h(0.0128, -0.0566, 0.0868)], 0.00075, { smooth: true, radiusEnd: 0.0005 }).mirror("x");

// ---------- mouth ----------
// Drawn as outlines seen from the front (x across, y up), then raised off the face itself, so the
// lips follow the face: a soft closed smile, her left corner (+X) a little higher.
const MY = HC[1] - 0.077; // the mouth line's middle
const MW = 0.0198;        // half the mouth's width
const lineY = (x: number) => MY + 0.0003 + 10.5 * x * x + 0.045 * x;
const bump = (x: number, at: number, w: number) => Math.exp(-(((x - at) / w) ** 2));
const upperT = (x: number) => {
  const a = Math.abs(x) / MW;
  return Math.max(0, 0.0029 * (1 - a ** 2.4) + 0.0007 * bump(Math.abs(x), 0.0056, 0.003) - 0.0005 * bump(x, 0, 0.0018));
};
const LW = 0.0172;
const lowerT = (x: number) => { const a = Math.min(1, Math.abs(x) / LW); return 0.0041 * (1 - a * a) ** 0.75; };
const N = 28;
const xs = (w: number) => Array.from({ length: N + 1 }, (_, i) => -w + (2 * w * i) / N);
const upperOutline: [number, number][] = [...xs(MW).map((x) => [x, lineY(x) + upperT(x)] as [number, number]), ...xs(MW).reverse().slice(1, -1).map((x) => [x, lineY(x) - 0.0002] as [number, number])];
const lowerOutline: [number, number][] = [...xs(LW).map((x) => [x, lineY(x) + 0.0002] as [number, number]), ...xs(LW).reverse().slice(1, -1).map((x) => [x, lineY(x) - lowerT(x)] as [number, number])];
const lipPlate = (outline: [number, number][], grow: number) =>
  smoothIntersect(0.0016, face.round(grow), extrude(outline, 0.06).move(0, 0, 0.09));
const upperLip = lipPlate(upperOutline, 0.0011);
const lowerLip = lipPlate(lowerOutline, 0.0016);
const lips = union(upperLip, lowerLip);
const mz = (x: number) => 0.091 - 10 * x * x; // the face's front at mouth height, by x (measured)
const mp = (x: number, dy: number, dz = 0): Vec3 => [x, MY + dy, mz(x) + dz];
const MOUTH_LINE = xs(MW + 0.0004).filter((_, i) => i % 2 === 0).map((x) => [x, lineY(x), mz(x) + 0.0006] as Vec3);
const mouthLine = tube(MOUTH_LINE, 0.0005, { smooth: true });
const corners = union(...[-1, 1].map((sx) => sphere(0.0014).move(sx * (MW + 0.0004), lineY(sx * MW) + 0.0003, mz(MW) - 0.0008)));
const philtrum = ellipsoid([0.0028, 0.0045, 0.0011]).move(...mp(0, 0.0095, 0.0006));
const chinFold = ellipsoid([0.011, 0.0022, 0.003]).move(...mp(0, -0.0112, 0.0008));

// ---------- ears ----------
function earLocal(): Shape {
  // built facing +X (its outer side), up +Y, front +Z
  const disk = ellipsoid([0.0055, 0.022, 0.0145]);
  const helix = torus(0.0128, 0.0026, 290).rotate(0, 180, 0).rotate(0, 0, 90).scale([1, 1.32, 1]).move(0.002, 0.0015, -0.001);
  const lobe = ellipsoid([0.004, 0.0065, 0.0058]).move(0.0005, -0.0175, 0.003);
  const outer = smoothUnion(0.003, disk, helix, lobe);
  const concha = ellipsoid([0.005, 0.0085, 0.006]).move(0.0055, -0.004, 0.003);
  const scapha = ellipsoid([0.003, 0.012, 0.0072]).move(0.005, 0.006, -0.002);
  const tragus = sphere(0.0028).move(0.002, -0.006, 0.0115);
  return smoothUnion(0.002, smoothSubtract(0.0022, outer, concha, scapha), tragus);
}
const ears = earLocal().rotate(-12, -24, 0).move(...h(0.083, -0.034, -0.006)).mirror("x");

// ---------- head ----------
const faceAndNose = smoothUnion(0.009, face, noseShape);
const faceCut = smoothSubtract(0.003, faceAndNose, union(opening, socket));
const withLids = smoothUnion(0.0024, faceCut, lids);
const withMouth = smoothSubtract(0.0022,
  smoothSubtract(0.001, smoothUnion(0.0012, withLids, lips), mouthLine),
  corners);
const carved = smoothSubtract(0.0024,
  smoothSubtract(0.0012, withMouth, nostrils),
  philtrum, chinFold, crease);
const headShape = smoothUnion(0.004, carved, ears);

// ---------- neck and shoulders ----------
const neck = capsule(h(0, -0.06, -0.035), [0, 0.1, -0.035], 0.031);
const traps = smoothUnion(0.045,
  capsule([0.012, 0.135, -0.055], [0.11, 0.07, -0.035], 0.02, 0.03).mirror("x"),
  ellipsoid([0.11, 0.06, 0.062]).move(0, 0.04, -0.034),
);
const torso = smoothUnion(0.035, neck, traps).slice([0, -1, 0], -0.0);

// warm variation: redder cheeks, nose tip and ears, pinker lids; freckles over the nose and cheeks
const rnd = random(7);
const freckleAt = (cx: number, cy: number, rx: number, ry: number) => {
  const x = cx + rnd(-rx, rx), y = cy + rnd(-ry, ry);
  return cylinder(rnd(0.0004, 0.0007), 0.05).rotate(90, 0, 0).move(x, y, 0.09);
};
const freckles = union(
  ...Array.from({ length: 10 }, () => freckleAt(0.036, HC[1] - 0.048, 0.014, 0.006)),
  ...Array.from({ length: 10 }, () => freckleAt(-0.036, HC[1] - 0.048, 0.014, 0.006)),
  ...Array.from({ length: 6 }, () => freckleAt(0, HC[1] - 0.038, 0.008, 0.005)),
);
const skinTones = skin;
// the head turns a little to her left, tilts, and dips its chin: all head parts turn round the neck
const PIV: Vec3 = [0, 0.19, -0.03];
const TURN = 9, TILT = -5, NOD = 3;
const turnHead = (sh: Shape) => sh.rotateAround(PIV, NOD, 0, 0).rotateAround(PIV, 0, TURN, 0).rotateAround(PIV, 0, 0, TILT);
const headPainted = headShape.material(skinTones)
  .paint(ellipsoid([0.024, 0.016, 0.03]).move(...h(0.044, -0.054, 0.06)).mirror("x").color("#efb29b"), 0.016)  // cheeks
  .paint(sphere(0.008).move(...h(0, -0.05, 0.1)).color("#f1b6a0"), 0.008)                                     // nose tip
  .paint(ellipsoid([0.014, 0.03, 0.025]).rotate(-12, -24, 0).move(...h(0.088, -0.034, -0.006)).mirror("x").color("#eea793"), 0.008) // ears
  .paint(sphere(R + 0.007).move(...EYE_C).mirror("x").color("#eebba3"), 0.006)                                // lids
  .paint(union(extrude(upperOutline, 0.06), extrude(lowerOutline, 0.06)).move(0, 0, 0.09).color("#d48a7c"), 0.0009)
  .paint(mouthLine.round(0.0002).color("#a65a50"), 0.0006)
  .paint(sphere(0.0026).move(...inEyeL(sph(R + 0.0042, -62, -8))).color("#e09a8c"), 0.0022)  // tear duct
  .paint(sphere(0.0026).move(...inEyeR(sph(R + 0.0042, -62, -8))).color("#e09a8c"), 0.0022)
  .paint(freckles.color("#dc9f80"), 0.0004);
const body = smoothUnion(0.02, turnHead(headPainted), torso.material(skinTones));

function inEyeR(p: Vec3): Vec3 { const q = inEyeL(p); return [-q[0], q[1], q[2]]; }
function inEyeL(p: Vec3): Vec3 {
  const a = EYE_TURN * D2R;
  return add(EYE_C, [p[0] * Math.cos(a) + p[2] * Math.sin(a), p[1], -p[0] * Math.sin(a) + p[2] * Math.cos(a)]);
}

// ---------- eyeballs and corneas ----------
const IRIS_R = 0.0124;
const IRIS_Z = Math.sqrt(R * R - IRIS_R * IRIS_R); // where the iris disc sits
const along = (r: number) => cylinder(r, 0.03).rotate(90, 0, 0).move(0, 0, 0.015);
const streaks = union(...Array.from({ length: 18 }, (_, i) => wedge(5, 0.02, 0.03).rotate(90, 0, 0).rotate(0, 0, i * 20 + (i % 3) * 4).move(0, 0, 0.02)));
const eyeball = smoothSubtract(0.0006, sphere(R), halfSpace([0, 0, 1], [0, 0, IRIS_Z - 0.0004])).material(eyeWhite)
  .paint(along(IRIS_R + 0.0004).color("#26301c"), 0.0008)    // dark ring at the iris' edge
  .paint(along(IRIS_R - 0.0012).color("#577a3c"), 0.0022)
  .paint(intersect(along(IRIS_R - 0.0016), streaks).color("#7f9e52"), 0.0007)
  .paint(along(0.0064).color("#8c7436"), 0.0026)             // warm hazel ring round the pupil
  .paint(along(0.005).color("#0a0705"), 0.0003);
const CORNEA_C = 0.00937 * (R / 0.0235);
const cornea = intersect(sphere(0.0159 * (R / 0.0235)).move(0, 0, CORNEA_C), halfSpace([0, 0, 1], [0, 0, IRIS_Z - 0.0012]))
  .material(corneaMat);

// ---------- lashes: a dark rim along the upper lid's edge, flicked out at the corner ----------
const lashBand = intersect(
  subtract(sphere(R + 0.0006 + UP_T + 0.0004), sphere(R + 0.0004)),
  halfSpace(UP_N, add(UP_AT, UP_N, -0.0005 / Math.hypot(...UP_N))),
  halfSpace(neg(UP_N), add(UP_AT, UP_N, 0.0007 / Math.hypot(...UP_N))),
  halfSpace([0, 0, 1], [0, 0, 0]),
);
// where the upper lid's edge crosses the sphere of radius r at `az` degrees round: its elevation
const lidEdgeEl = (r: number, az: number) => {
  let lo = -60, hi = 80;
  const side = (el: number) => { const p = sph(r, az, el); return (p[0] - UP_AT[0]) * UP_N[0] + (p[1] - UP_AT[1]) * UP_N[1] + (p[2] - UP_AT[2]) * UP_N[2]; };
  for (let i = 0; i < 40; i++) { const m = (lo + hi) / 2; if (side(m) > 0) hi = m; else lo = m; }
  return (lo + hi) / 2;
};
const LR = R + 0.0006 + UP_T;
const wingPts: Vec3[] = [30, 45, 58].map((az) => sph(LR, az, lidEdgeEl(LR, az)));
const wingEnd = add(sph(LR, 70, lidEdgeEl(LR, 62) + 6), [0.0012, 0.0009, -0.001]);
const wing = tube([...wingPts, wingEnd], 0.00065, { radiusEnd: 0.0002, smooth: true });
const lashes = inEye(smoothUnion(0.0008, lashBand, wing)).material(lashMat);

// ---------- brows ----------
const browOf = (sx: number, lift: number, arch: number) => drawing().line(
  [[0.0135, 0.0102 + lift * 0.4], [0.027, 0.0156 + lift * 0.9 + arch], [0.042, 0.0174 + lift + arch], [0.056, 0.0126 + lift * 0.7]].map(([x, y]) => [sx * x, HC[1] + y] as [number, number]),
  0.0068, { smooth: true, widthEnd: 0.0026 });
const browDrawing = browOf(1, 0.0034, 0.0008).add(browOf(-1, 0, 0));
const brows = smoothIntersect(0.0008, face.round(0.0009), browDrawing.shape(0.2).move(0, 0, 0.1)).material(browMat);

// ---------- hair ----------
// Pulled back into a high ponytail, with a side-swept fringe. The hair is strands (see "hair
// strands" below) grown out of a thin base layer that hugs the skull.
const CC = h(0, 0.006, -0.012);                 // the skull's middle
const RAD: Vec3 = [0.089, 0.096, 0.098];
const unit = (v: Vec3): Vec3 => { const l = Math.hypot(...v); return [v[0] / l, v[1] / l, v[2] / l]; };
const dirOf = (az: number, el: number): Vec3 => sph(1, az, el);
const slerpDir = (a: Vec3, b: Vec3, t: number): Vec3 => unit(add(a, b, 0).map((_, i) => a[i] * (1 - t) + b[i] * t) as Vec3);
/** a point on the skull along unit direction u, `out` times the skull's radii */
const onSkull = (u: Vec3, out: number): Vec3 => add(CC, [u[0] * RAD[0] * out, u[1] * RAD[1] * out, u[2] * RAD[2] * out]);

// the ponytail's root: high on the back of the head
const PT_DIR = dirOf(180, 38);
const PT = onSkull(PT_DIR, 1.06);
const skullBase = smoothUnion(0.026, cranium, forehead);
const earHoles = ellipsoid([0.03, 0.03, 0.024]).move(...h(0.088, -0.034, -0.004)).mirror("x");

/** points from direction u0 to u1 over the skull, `out(t)` times its radii, plus `end` bent in at the tip */
function overSkull(u0: Vec3, u1: Vec3, out: (t: number) => number, n = 10, end?: Vec3): Vec3[] {
  const pts: Vec3[] = [];
  for (let i = 0; i <= n; i++) {
    const t = i / n;
    let p = onSkull(slerpDir(u0, u1, t), out(t));
    if (end && t > 0.6) p = add(p, end, ((t - 0.6) / 0.4) ** 2);
    pts.push(p);
  }
  return pts;
}
/** a Catmull-Rom curve through the points, `per` samples per span */
function smoothPath(p: Vec3[], per: number): Vec3[] {
  const out: Vec3[] = [];
  const at = (i: number) => p[Math.max(0, Math.min(p.length - 1, i))];
  for (let i = 0; i < p.length - 1; i++) {
    const p0 = at(i - 1), p1 = at(i), p2 = at(i + 1), p3 = at(i + 2);
    for (let k = 0; k < per; k++) {
      const t = k / per, t2 = t * t, t3 = t2 * t;
      out.push([0, 1, 2].map((c) => 0.5 * (2 * p1[c] + (-p0[c] + p2[c]) * t + (2 * p0[c] - 5 * p1[c] + 4 * p2[c] - p3[c]) * t2 + (-p0[c] + 3 * p1[c] - 3 * p2[c] + p3[c]) * t3)) as Vec3);
    }
  }
  out.push(p[p.length - 1]);
  return out;
}
// The hairline: how far down the hair reaches at each angle round the head (az, el).
const HAIRLINE: [number, number][] = [[0, 46], [10, 44], [36, 36], [58, 19], [78, 0], [104, -16], [130, -32], [158, -44], [180, -50]];
const hairlineEl = (az: number) => {
  const a = Math.min(180, Math.abs(az));
  for (let i = 1; i < HAIRLINE.length; i++) {
    const [a0, e0] = HAIRLINE[i - 1], [a1, e1] = HAIRLINE[i];
    if (a <= a1) return e0 + ((a - a0) / (a1 - a0)) * (e1 - e0);
  }
  return HAIRLINE[HAIRLINE.length - 1][1];
};
// the fringe: a part on her right, the hair sweeping across the forehead to her left
const PART = (t: number) => dirOf(-30 + t * 8, 60 - t * 6);

// the ponytail: a scrunchie, then a tail falling in an S behind the head
const TAIL_DIR = unit([0.45, 0.55, -1]);
const SC = add(PT, TAIL_DIR, 0.008);
const scrunchie = smoothUnion(0.003, ...Array.from({ length: 9 }, (_, i) => torus(0.0172, 0.0068 + 0.0012 * (i % 2), 44).rotate(0, i * 40, 0))).aim(SC, add(SC, TAIL_DIR));
// the tail: rises a little out of the scrunchie, arcs back and falls in an S, the tip flicking out
const tailPath = (dx: number, dz: number, s: number): Vec3[] => [
  add(PT, [0, -0.002, 0.004]),
  add(PT, [0.004 + dx * 0.4, 0.014, -0.018 + dz * 0.4]),
  add(PT, [0.022 + dx * 0.8, 0.01, -0.042 + dz * 0.8]),
  add(PT, [0.05 + dx, -0.02, -0.05 + dz]),
  add(PT, [0.068 + dx * 0.9, -0.062 * s, -0.04 + dz * 0.9]),
  add(PT, [0.074 + dx * 0.9, -0.1 * s, -0.024 + dz * 0.9]),
  add(PT, [0.078 + dx * 1.0, -0.128 * s, -0.014 + dz * 1.0]),
  add(PT, [0.092 + dx * 1.0, -0.146 * s, -0.02 + dz * 1.0]),
];

// A thin base layer under the strands, the color of the hair's roots, so no skin shows
// between them. The strands grow from it.
const BASE_T = 0.0045;
const baseGrown = skullBase.round(BASE_T);
// where hair grows: the skull, kept only where a copy shifted up and back also reaches
const hairRegion = baseGrown.move(0, 0.01, -0.011);
// the base layer stops a little behind the hairline, so the first strands lie over its edge
const hairBase = smoothSubtract(0.004, smoothIntersect(0.006, baseGrown, baseGrown.move(0, 0.0135, -0.0155)), earHoles);
const scrunchieMat = material({ name: "scrunchie", color: "#e2a93a", ...knit });

// a soft knit top with a round neck and a ribbed band
const NECK_HOLE = ellipsoid([0.05, 0.07, 0.06]).rotate(-24, 0, 0).move(0, 0.128, -0.03);
const topCloth = subtract(intersect(torso.round(0.0035), box([0.5, 0.15, 0.4]).move(0, 0.075 - 0.0005, 0)), NECK_HOLE);
const neckBand = intersect(torso.round(0.0055), subtract(ellipsoid([0.058, 0.078, 0.068]).rotate(-24, 0, 0).move(0, 0.128, -0.03), NECK_HOLE), box([0.5, 0.15, 0.4]).move(0, 0.075, 0));
const top = smoothUnion(0.0015, topCloth, neckBand).material(topMat);

// ---------- hair strands ----------
function local(sh: Shape) { return sh.move(-PIV[0], -PIV[1], -PIV[2]); }
// Four sets, each grown from guide curves that follow the sculpted locks the head first had:
// the hair pulled back into the ponytail, the side-swept fringe, the locks in front of the ears,
// and the ponytail itself. Guides are written in the head's frame (before it turns), then moved
// into the hair objects' frame (L).
const L = (p: Vec3): Vec3 => [p[0] - PIV[0], p[1] - PIV[1], p[2] - PIV[2]];
const Lpath = (ps: Vec3[]) => ps.map(L);
const hairStrandMat = material({
  name: "hair_strands", color: "#4a2314", roughness: 0.36,
  hair: { rootColor: "#2a130a", tipColor: "#4b2416", variation: 0.22, radialRoughness: 0.3 },
});
const hairBaseMat = material({ name: "hair_base", color: "#3f1f12", roughness: 0.7, specular: 0.4 });
// what the strands stay out of besides the base layer: the head (face and ears)
const headAvoid = local(smoothUnion(0.004, face, ears));
const onBase = local(hairBase);
/** the part of the scalp straight out from the skull's middle along u, `r` wide */
const around = (u: Vec3, r: number) => capsule(L(onSkull(u, 0.9)), L(onSkull(u, 1.5)), r);
function hairObjects() {
  // 1. pulled back: from all over the scalp to the ponytail's root, tips gathered there
  const backGuides: Vec3[][] = [];
  for (let az = -170; az <= 180; az += 17.5) {
    for (const f of [0, 0.3, 0.6]) {
      const u0 = slerpDir(dirOf(az, hairlineEl(az) + 2), PT_DIR, f);
      backGuides.push(Lpath(overSkull(u0, PT_DIR, (t) => 1.03 + 0.025 * Math.sin(t * Math.PI * 0.8) - 0.015 * t, 10)));
    }
  }
  const back = object("hair", local(hairBase)).material(hairBaseMat).voxelSize(0.001).tolerance(0.0001).strands({
    // grown from just above the skin; where the base layer is, they come out of its top
    on: local(skullBase.round(0.0008)), avoid: union(headAvoid, onBase),
    where: subtract(local(hairRegion), local(earHoles)), fade: 0.005,
    count: 50000, points: 14, width: [0.00011, 0.00004],
    guides: backGuides, gather: 1,
    clumps: [{ count: 1600, tightness: 0.55, shape: 0.6 }, { count: 120, tightness: 0.65, shape: 0.9 }],
    frizz: 0.0004, flyaways: { share: 0.006, amount: 0.006 },
    material: hairStrandMat, seed: 1,
  });

  // 2. the fringe: the hair in front of the part sweeps across the forehead to her left in
  // big chunky clumps. Hair from near the part lies on top of hair from near the hairline.
  const TIPS: [number, number][] = [[-10, 20], [2, 12], [22, 4], [43, 0], [62, -6], [72, -10]];
  const tipEl = (az: number) => {
    for (let i = 1; i < TIPS.length; i++) if (az <= TIPS[i][0]) {
      const [a0, e0] = TIPS[i - 1], [a1, e1] = TIPS[i];
      return e0 + ((az - a0) / (a1 - a0)) * (e1 - e0);
    }
    return TIPS[TIPS.length - 1][1];
  };
  const fringeRoots: [number, number, number][] = []; // az, el, 0 at the hairline .. 1 at the part
  for (const az of [-26, -14, -2, 10, 22, 34, 46]) {
    const low = hairlineEl(az) + 3, high = Math.min(62, 58 + az * 0.05);
    for (const f of [0, 0.5, 1]) fringeRoots.push([az, low + (high - low) * f, f]);
  }
  const fringeGuides = fringeRoots.map(([az, el, f]) => {
    const az1 = Math.min(70, az + 26 + 10 * f);
    const tip: Vec3 = [0.003, -0.008, 0.004];
    return Lpath(overSkull(dirOf(az, el), dirOf(az1, tipEl(az1)), (t) => 1.05 + 0.04 * f + 0.05 * Math.sin(t * Math.PI * 0.9), 14, tip));
  });
  const fringe = object("hair_fringe").strands({
    on: onBase, avoid: headAvoid,
    where: union(...fringeRoots.map(([az, el]) => around(dirOf(az, el), 0.012))),
    count: 16000, points: 18, width: [0.00013, 0.00004],
    guides: fringeGuides,
    clumps: [{ count: 300, tightness: 0.55 }, { count: 14, tightness: 0.85, shape: 0.55 }],
    frizz: 0.0005, flyaways: { share: 0.01, amount: 0.01 },
    material: hairStrandMat, seed: 2,
  });

  // 3. in front of the ears: a lock down each side, and loose wisps past the cheeks
  const sideGuides: Vec3[][] = [];
  for (const sx of [1, -1]) {
    sideGuides.push(Lpath(overSkull(dirOf(sx * 58, 34), dirOf(sx * 82, -12), () => 1.06, 8)));
    sideGuides.push(Lpath(overSkull(dirOf(sx * 50, 38), dirOf(sx * 76, -8), () => 1.07, 8)));
    sideGuides.push(Lpath(smoothPath([h(sx * 0.068, 0.03, 0.044), h(sx * 0.08, 0.0, 0.03), h(sx * 0.083, -0.035, 0.026), h(sx * 0.079, -0.064, 0.032), h(sx * 0.072, -0.08, 0.044)], 3)));
  }
  const sides = object("hair_sides").strands({
    on: onBase, avoid: headAvoid,
    where: union(...[1, -1].map((sx) => around(dirOf(sx * 57, 33), 0.017))),
    count: 5000, points: 16, width: [0.00011, 0.00003],
    guides: sideGuides,
    clumps: [{ count: 60, tightness: 0.6 }, { count: 6, tightness: 0.85, shape: 0.7 }],
    frizz: 0.0006, flyaways: { share: 0.03, amount: 0.008 },
    material: hairStrandMat, seed: 3,
  });

  // 4. the ponytail: from inside the scrunchie, falling in an S, in big clumps
  const SC2 = add(PT, TAIL_DIR, 0.006);
  const tailGuides: Vec3[][] = [];
  const across = unit([TAIL_DIR[2], 0, -TAIL_DIR[0]]);
  const across2 = unit([
    TAIL_DIR[1] * across[2] - TAIL_DIR[2] * across[1], TAIL_DIR[2] * across[0] - TAIL_DIR[0] * across[2], TAIL_DIR[0] * across[1] - TAIL_DIR[1] * across[0],
  ]);
  const ring = [[0, 0, 1], ...Array.from({ length: 7 }, (_, i) => [0.008, (i * 360) / 7, 0.94 - 0.03 * (i % 3)]), ...Array.from({ length: 9 }, (_, i) => [0.015, (i * 360) / 9 + 20, 0.86 + 0.05 * (i % 3)])];
  for (const [r, ang, s] of ring) {
    const a = (ang * Math.PI) / 180;
    const dx = r * Math.cos(a), dz = r * Math.sin(a);
    const off = add(add([0, 0, 0], across, dx), across2, dz);
    const path = smoothPath(tailPath(dx, dz, s), 4).slice(3);
    tailGuides.push(Lpath([add(SC2, off, 0.5), add(add(SC2, TAIL_DIR, 0.008), off, 0.7), ...path]));
  }
  const tail = object("hair_tail").strands({
    // a flat disc inside the scrunchie, facing along the tail: every strand starts out the same way
    on: local(cylinder(0.0105, 0.004, 0.001).aim(add(SC2, TAIL_DIR, -0.002), add(SC2, TAIL_DIR))), avoid: union(onBase, headAvoid),
    where: local(halfSpace(TAIL_DIR, add(SC2, TAIL_DIR, -0.0006))), gather: 0.5,
    count: 26000, points: 24, width: [0.00013, 0.00004], lengthRandom: 0.2,
    guides: tailGuides,
    clumps: [{ count: 320, tightness: 0.55 }, { count: 22, tightness: 0.85, shape: 0.7 }],
    curl: { radius: 0.0025, every: 0.06, flat: true },
    frizz: 0.0006, flyaways: { share: 0.01, amount: 0.012 },
    material: hairStrandMat, seed: 4,
  });
  return [back, fringe, sides, tail];
}

const GAZE_YAW = 7, GAZE_PITCH = -3; // she looks a little to her left and up
const eyeOf = (side: 1 | -1, s: Shape) => s.rotate(GAZE_PITCH, side * EYE_TURN * 0.6 + GAZE_YAW, 0);
const at = (p: Vec3): Vec3 => [p[0] - PIV[0], p[1] - PIV[1], p[2] - PIV[2]];
const EYE_CR: Vec3 = [-EYE_C[0], EYE_C[1], EYE_C[2]];
const headParts = group("head_tilt",
  group("head_turn",
    group("head_nod",
      object("eye_l", eyeOf(1, eyeball)).position(...at(EYE_C)).voxelSize(0.0004),
      object("eye_r", eyeOf(-1, eyeball)).position(...at(EYE_CR)).voxelSize(0.0004),
      object("cornea_l", eyeOf(1, cornea)).position(...at(EYE_C)).voxelSize(0.0004),
      object("cornea_r", eyeOf(-1, cornea)).position(...at(EYE_CR)).voxelSize(0.0004),
      object("lashes", local(lashes)).voxelSize(0.0003),
      object("brows", local(brows)).voxelSize(0.0006),
      ...hairObjects(),
      object("scrunchie", local(scrunchie.material(scrunchieMat))).voxelSize(0.001),
    ).rotation(NOD, 0, 0),
  ).rotation(0, TURN, 0),
).position(...PIV).rotation(0, 0, TILT);
export default scene(
  object("body", body).voxelSize(0.0009).tolerance(0.00006),
  headParts,
  object("top", top).voxelSize(0.0015),
).settings({ ground: false, textures: true });
