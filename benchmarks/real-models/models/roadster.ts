// A classic red roadster with white racing stripes, driven by a laughing monkey
// in an aviator cap. Meters, Y up, the car faces +Z, right-hand drive (driver at -X).
import {
  box, capsule, crevices, curve, edges, exposed, noise, random, cylinder, drawing, ellipsoid, extrude, font, group, intersect, material, object,
  roundRect, scene, smoothIntersect, smoothSubtract, smoothUnion, sphere, subtract, torus, tube,
  union, type Shape, type Vec3,
} from "codeto3d";

const U = (...s: Shape[]): Shape => (s.length === 1 ? s[0] : union(...s));

// ---------- materials ----------
const carPaint = material({
  name: "car_paint", color: "#c3150f", roughness: 0.12, metallic: 0.15,
  layers: [{ name: "flake", pattern: { kind: "grain", scale: 0.002, bump: 0.15, amount: 0.3 } }],
});
const stripeWhite = material({ name: "stripe", color: "#f3f1ea", roughness: 0.14 });
const chrome = material({ name: "chrome", color: "#f2f4f7", metallic: 1, roughness: 0.06 });
const steel = material({ name: "wheel_steel", color: "#c9ccd1", metallic: 0.9, roughness: 0.25 });
const rubber = material({ name: "rubber", color: "#1c1c1e", roughness: 0.85 });
const blackTrim = material({ name: "black_trim", color: "#141416", roughness: 0.5 });
const leatherSeat = material({ name: "seat_leather", color: "#1b1a1a", roughness: 0.45, pattern: { kind: "grain", scale: 0.004, bump: 0.4 } });
const glass = material({ name: "glass", color: "#dfeff7", roughness: 0.02, opacity: 0.18 });
const lampGlass = material({ name: "headlamp", color: "#fff3cf", roughness: 0.05, emissive: "#ffe7a6", emissiveStrength: 0.6 });
const amber = material({ name: "indicator", color: "#ff9a1f", roughness: 0.1, emissive: "#ff8a00", emissiveStrength: 0.3 });
const tailRed = material({ name: "tail_light", color: "#b3000c", roughness: 0.1, emissive: "#ff1a1a", emissiveStrength: 0.2 });
const plateBlack = material({ name: "plate", color: "#121212", roughness: 0.4 });
const banana = material({ name: "banana", color: "#f6c81e", roughness: 0.35 });
const dash = material({ name: "dash", color: "#2a1d16", roughness: 0.5 });

// ---------- dimensions ----------
const WB = 1.15;        // wheel centers at z = ±WB
const TRACK = 0.66;     // wheel centers at x = ±TRACK
const WR = 0.33;        // tire radius
const NOSE = 1.98;

// ---------- body ----------
// Side outline [z, y] and floor plan [x, z], intersected, then fenders blended on.
const sideOutline = curve([
  [NOSE, 0.4], [1.94, 0.56], [1.78, 0.68], [1.3, 0.75], [0.6, 0.78], [0.0, 0.79],
  [-0.9, 0.79], [-1.45, 0.77], [-1.82, 0.68], [-1.97, 0.52], [-1.96, 0.3], [-1.85, 0.2],
  [1.85, 0.2], [1.96, 0.28],
]);
const plan = curve([
  [0.5, NOSE + 0.02], [0.72, 1.75], [0.78, 1.0], [0.79, -0.6], [0.77, -1.6], [0.62, -1.98],
  [-0.62, -1.98], [-0.77, -1.6], [-0.79, -0.6], [-0.78, 1.0], [-0.72, 1.75], [-0.5, NOSE + 0.02],
]);
const core = smoothIntersect(0.06, extrude(sideOutline, 1.6, 0.05, "x"), extrude(plan, 2, 0, "y").move(0, 0.5, 0));

const fenders = union(
  ellipsoid([0.25, 0.33, 0.8]).move(0.6, 0.56, WB),
  ellipsoid([0.27, 0.36, 0.86]).move(0.6, 0.55, -WB),
).mirror("x");
// headlight pods pushed forward out of the front fenders
const pods = cylinder(0.135, 0.34, 0.03).rotate(90, 0, 0).move(0.6, 0.6, 1.83).mirror("x");

let body: Shape = smoothUnion(0.16, core, fenders);
body = smoothUnion(0.07, body, pods);
// wheel wells, cockpit, grille mouth, then cut flat underneath
const wells = cylinder(WR + 0.06, 0.6).rotate(0, 0, 90).move(TRACK + 0.12, WR, WB).mirror("xz");
const cockpit = box([1.26, 0.7, 1.15], 0.14).move(0, 0.83, -0.3);
const mouth = extrude(roundRect(0.7, 0.28, 0.13), 0.4).move(0, 0.4, NOSE + 0.08);
body = smoothSubtract(0.02, body, wells, mouth);
body = smoothSubtract(0.05, body, cockpit);
body = body.slice([0, -1, 0], -0.2);

// paint: twin white stripes over hood and rear deck, dark wheel wells and cockpit tub
const stripes = union(
  box([0.2, 2, 2]).move(0.12, 1.3, 1.3),
  box([0.2, 2, 1.3]).move(0.12, 1.3, -1.6),
).mirror("x");
const doorGap = union(
  box([0.004, 0.42, 2]).move(0, 0.5, 0).rotate(0, 0, 0).move(0.8, 0, 0.27),
).mirror("x");
const doorLines = union(
  box([0.3, 0.42, 0.006]).move(0.78, 0.47, 0.27),
  box([0.3, 0.42, 0.006]).move(0.78, 0.47, -0.62),
  box([0.3, 0.006, 0.9]).move(0.78, 0.27, -0.175),
).mirror("x");
// the bonnet's shut lines: a thin outline cut into the paint around the hood
const bonnet = subtract(
  extrude(roundRect(1.02, 1.36, 0.25), 2, 0, "y").move(0, 1, 1.22),
  extrude(roundRect(1.0, 1.34, 0.24), 3, 0, "y").move(0, 1, 1.22),
).slice([0, -1, 0], -0.6);
const paintedBody = body.material(carPaint)
  .paint(bonnet.color("#4a0604"))
  .paint(stripes.material(stripeWhite))
  .paint(doorLines.color("#5a0805"))
  .paint(cylinder(WR + 0.065, 0.62).rotate(0, 0, 90).move(TRACK + 0.12, WR, WB).mirror("xz").material(blackTrim))
  .paint(box([1.24, 0.3, 1.13]).move(0, 0.55, -0.3).material(blackTrim));

// ---------- front ----------
const grille = union(
  // chrome surround
  subtract(extrude(roundRect(0.76, 0.33, 0.16), 0.05), extrude(roundRect(0.68, 0.26, 0.12), 0.2)),
  // bars inside
  intersect(
    union(
      box([0.7, 0.012, 0.025]).repeat([1, 0.032, 1], [1, 9, 1]),
      box([0.008, 0.3, 0.02]).repeat([0.1, 1, 1], [7, 1, 1]),
    ),
    extrude(roundRect(0.7, 0.28, 0.13), 0.1),
  ).move(0, 0, -0.03),
).material(chrome).move(0, 0.4, NOSE - 0.04);
const grilleBack = extrude(roundRect(0.72, 0.3, 0.14), 0.03).move(0, 0.4, NOSE - 0.12).material(blackTrim);

const headlight = union(
  torus(0.122, 0.02).rotate(90, 0, 0).material(chrome),
  sphere(0.115).scale([1, 1, 0.45]).move(0, 0, -0.005).material(lampGlass),
  cylinder(0.105, 0.04).rotate(90, 0, 0).move(0, 0, -0.03).color("#e9dcae").material(steel),
).move(0.6, 0.6, 2.0).mirror("x");
const indicators = union(
  cylinder(0.03, 0.03, 0.01).rotate(90, 0, 0).material(chrome),
  sphere(0.026).scale([1, 1, 0.6]).move(0, 0, 0.015).material(amber),
).move(0.56, 0.4, 1.97).mirror("x");

const bumperPath: Vec3[] = [[-0.78, 0.33, 1.72], [-0.66, 0.33, 1.98], [-0.35, 0.33, 2.07], [0, 0.33, 2.09], [0.35, 0.33, 2.07], [0.66, 0.33, 1.98], [0.78, 0.33, 1.72]];
const frontBumper = union(
  tube(bumperPath, 0.032, { smooth: true }).scale([1, 1.25, 1]).move(0, -0.08, 0),
  capsule([0.3, 0.2, 2.08], [0.3, 0.5, 2.04], 0.036, 0.03).mirror("x"),
).material(chrome);

const bananaArt = drawing()
  .fill(curve([[-0.07, 0.01], [-0.04, -0.025], [0.0, -0.035], [0.05, -0.022], [0.075, 0.012], [0.065, 0.015], [0.035, -0.005], [0.0, -0.012], [-0.045, -0.005], [-0.065, 0.02]]))
  .line([[0.073, 0.012], [0.082, 0.03]], 0.008);
const plate = union(
  box([0.44, 0.14, 0.012], 0.006).material(plateBlack)
    .paint(subtract(box([0.46, 0.16, 0.1]), box([0.42, 0.12, 0.2])).material(chrome))
    .paint(bananaArt.shape(0.04).move(0, -0.002, 0.006).material(banana)),
  box([0.06, 0.06, 0.03]).move(0, 0.06, -0.02).material(blackTrim),
).move(0, 0.24, 2.115);

// ---------- rear ----------
const rearBumper = union(
  tube([[-0.74, 0.33, -1.7], [-0.6, 0.33, -1.99], [0, 0.33, -2.07], [0.6, 0.33, -1.99], [0.74, 0.33, -1.7]], 0.03, { smooth: true }),
  capsule([0.35, 0.22, -2.05], [0.35, 0.46, -2.01], 0.032).mirror("x"),
).material(chrome).move(0, -0.06, 0);
const tailLights = union(
  cylinder(0.045, 0.04).rotate(90, 0, 0).material(chrome),
  sphere(0.04).scale([1, 1, 0.5]).move(0, 0, -0.02).material(tailRed),
).move(0.6, 0.55, -1.95).mirror("x");

// ---------- cockpit ----------
const windshield = (() => {
  const w = 1.3, h = 0.36;
  const outline = roundRect(w, h, 0.07);
  const frame = tube(outline.map(([x, y]) => [x, y, 0] as Vec3), 0.013, { closed: true });
  const pane = extrude(roundRect(w - 0.01, h - 0.01, 0.065), 0.008).material(glass);
  const posts = capsule([0.64, -0.18, 0], [0.64, -0.3, 0.03], 0.016).mirror("x");
  return union(frame.material(chrome), pane, posts.material(chrome)).rotate(-22, 0, 0).move(0, 1.0, 0.33);
})();
const wipers = capsule([0.0, 0.8, 0.42], [0.35, 0.81, 0.36], 0.007).mirror("x").material(blackTrim);
const mirrorUnit = union(
  capsule([0, 0, 0], [0, 0.09, 0], 0.012),
  sphere(0.06).scale([1, 0.9, 0.35]).move(0, 0.13, 0),
).material(chrome);
const mirrors = union(
  mirrorUnit.rotate(0, 20, 0).move(-0.62, 0.8, 0.62),
  mirrorUnit.rotate(0, -25, 0).move(-0.82, 0.74, 0.05),
);

const dashboard = union(
  box([1.2, 0.22, 0.14], 0.03).move(0, 0.72, 0.2).material(dash),
  ...[-0.42, -0.24, -0.06].map((x) =>
    union(torus(0.04, 0.007).rotate(90, 0, 0).material(chrome), cylinder(0.038, 0.01).rotate(90, 0, 0).color("#f4efe2").material(chrome))
      .move(x, 0.74, 0.13)),
);
const seat = (x: number) => union(
  box([0.46, 0.14, 0.46], 0.06).move(0, 0.55, -0.45),
  box([0.46, 0.5, 0.12], 0.06).rotate(-12, 0, 0).move(0, 0.78, -0.72),
  capsule([-0.2, 0.62, -0.68], [-0.2, 0.98, -0.75], 0.05).mirror("x"),   // bolsters
).material(leatherSeat).move(x, 0, 0);
const steering = (() => {
  const rim = torus(0.19, 0.016).material(rubber);
  const spokes = union(
    ...[0, 120, 240].map((a) => capsule([0, 0, 0], [0.18, 0, 0], 0.008).rotate(0, a + 90, 0)),
    cylinder(0.04, 0.03, 0.01),
  ).material(chrome);
  return union(rim, spokes).rotate(-62, 0, 0).move(-0.32, 0.88, -0.02);
})();
const column = capsule([-0.32, 0.86, 0.0], [-0.32, 0.7, 0.25], 0.02).material(blackTrim);
// padded black leather roll around the cockpit opening
const cockpitRoll = tube(roundRect(1.22, 1.1, 0.16).map(([x, z]) => [x, 0.79, -z - 0.3] as Vec3), 0.024, { closed: true }).material(leatherSeat);
const doorHandles = capsule([0.0, 0, 0], [0.0, 0, -0.08], 0.01).move(-0.8, 0.68, 0.18).material(chrome).mirror("x");

// ---------- wheels ----------
function wheel(): Shape {
  const tire = subtract(
    cylinder(WR, 0.21, 0.07),
    cylinder(WR - 0.1, 0.4),
  ).material(rubber);
  const rim = subtract(
    union(cylinder(WR - 0.095, 0.19, 0.01), cylinder(WR - 0.13, 0.2, 0.02).move(0, 0.015, 0)),
    cylinder(0.03, 0.4).move(0.15, 0, 0).radialRepeat(8).rotate(0, 22.5, 0).move(0, 0.12, 0),
    cylinder(WR - 0.12, 0.2).move(0, -0.12, 0),
  ).material(steel);
  const hub = union(
    sphere(0.06).scale([1, 0.6, 1]).move(0, 0.115, 0),
    cylinder(0.075, 0.015, 0.005).move(0, 0.105, 0),
    ...[0, 72, 144, 216, 288].map((a) => sphere(0.011).move(0.055, 0.115, 0).rotate(0, a, 0)),
  ).material(chrome);
  // built with its axis along Y and the face toward +Y: turn the face to +X
  return union(tire, rim, hub).rotate(0, 0, -90);
}
const wheelR = wheel();
const wheels = union(
  wheelR.move(TRACK, WR, WB), wheelR.move(TRACK, WR, -WB),
  wheelR.rotate(0, 180, 0).move(-TRACK, WR, WB), wheelR.rotate(0, 180, 0).move(-TRACK, WR, -WB),
);


// ---------- the monkey ----------
const rndM = random(42);
const fur = material({ name: "fur", color: "#5a3820", roughness: 0.85, pattern: { kind: "brushed", axis: "y", scale: 0.0015, bump: 0.6, color2: "#3f2614", amount: 0.45 } });
const furTips = material({ name: "fur_tips", color: "#6e4628", roughness: 0.9, pattern: { kind: "brushed", axis: "y", scale: 0.0012, bump: 0.8, color2: "#4a2d17", amount: 0.5 } });
const skinLayers = [
  { name: "wrinkles", color: "#9c5f45", blend: "multiply" as const, mask: crevices({ width: 0.004, amount: 0.6 }) },
  { name: "flush", color: "#d98a6e", opacity: 0.55, mask: exposed({ width: 0.02 }) },
];
const faceSkin = material({ name: "monkey_skin", color: "#e2aa82", roughness: 0.55, pattern: { kind: "grain", scale: 0.0012, bump: 0.5 }, layers: skinLayers });
const lidSkin = material({ name: "lid_skin", color: "#c98b6a", roughness: 0.55, layers: skinLayers });
const lipSkin = material({ name: "lip_skin", color: "#b9705c", roughness: 0.4, layers: skinLayers });
const handSkin = material({ name: "hand_skin", color: "#d49a76", roughness: 0.6, pattern: { kind: "grain", scale: 0.0015, bump: 0.6 }, layers: skinLayers });
const nail = material({ name: "nail", color: "#e9c3a8", roughness: 0.3 });
const eyeWhite = material({ name: "eye_white", color: "#fbf8f2", roughness: 0.05 });
const iris = material({ name: "iris", color: "#7a3e16", roughness: 0.08, pattern: { kind: "spun", axis: "z", scale: 0.0008, color2: "#4a2209", amount: 0.5 } });
const limbal = material({ name: "iris_ring", color: "#2a1407", roughness: 0.1 });
const pupil = material({ name: "pupil", color: "#0d0907", roughness: 0.05 });
const mouthDark = material({ name: "mouth", color: "#4a1312", roughness: 0.6 });
const gum = material({ name: "gum", color: "#c45c66", roughness: 0.4 });
const tongue = material({ name: "tongue", color: "#e46a78", roughness: 0.35, pattern: { kind: "grain", scale: 0.001, bump: 0.6 } });
const teeth = material({ name: "teeth", color: "#fbf6ea", roughness: 0.15 });
const capLeather = material({
  name: "cap_leather", color: "#8a5229", roughness: 0.5, pattern: { kind: "grain", scale: 0.003, bump: 0.6 },
  layers: [
    { name: "seams", color: "#5c3418", blend: "multiply", mask: crevices({ width: 0.003 }) },
    { name: "worn", color: "#a8703f", opacity: 0.5, mask: exposed({ width: 0.03 }).and(noise({ scale: 0.02, amount: 0.5 })) },
  ],
});
const jacketLeather = material({
  name: "jacket_leather", color: "#6a3b1d", roughness: 0.42, pattern: { kind: "grain", scale: 0.004, bump: 0.8, color2: "#55301a" },
  layers: [
    { name: "creases", color: "#3a1f0e", blend: "multiply", mask: crevices({ width: 0.012, amount: 0.9 }) },
    { name: "rubbed", color: "#8f5a32", opacity: 0.55, mask: edges({ width: 0.006, chips: 0 }).or(exposed({ width: 0.015 })) },
  ],
});
const knit = material({ name: "knit", color: "#4b2a15", roughness: 0.9, pattern: { kind: "fabric", scale: 0.0025, bump: 0.8 }, layers: [{ name: "rib_shadow", color: "#2c170a", blend: "multiply", mask: crevices({ width: 0.004 }) }] });
const shearling = material({ name: "shearling", color: "#efe2c8", roughness: 0.95, pattern: { kind: "fabric", scale: 0.003, bump: 1 }, layers: [{ name: "tufts_shadow", color: "#b9a888", blend: "multiply", mask: crevices({ width: 0.006, amount: 0.8 }) }] });
const scarfRed = material({ name: "scarf", color: "#d01d17", roughness: 0.8, pattern: { kind: "fabric", scale: 0.0025, bump: 0.7, color2: "#a8120e" }, layers: [{ name: "folds", color: "#7a0a08", blend: "multiply", mask: crevices({ width: 0.012, amount: 0.8 }) }] });
const brass = material({ name: "goggle_frame", color: "#cfd2d6", metallic: 1, roughness: 0.12 });
const snap = material({ name: "snap", color: "#b8924a", metallic: 1, roughness: 0.25 });
const lens = material({ name: "goggle_lens", color: "#9fc7e0", metallic: 0.6, roughness: 0.02 });
const strap = material({ name: "strap", color: "#3a2414", roughness: 0.6 });
const zipMetal = material({ name: "zip", color: "#a9a59b", metallic: 1, roughness: 0.3 });

const DX = -0.32; // driver's seat, x

// z of the face surface at (x, y), from the ellipsoids it is built of (head frame, before scaling)
const ellZ = (x: number, y: number, c: Vec3, r: Vec3) => {
  const q = 1 - ((x - c[0]) / r[0]) ** 2 - ((y - c[1]) / r[1]) ** 2;
  return q > 0 ? c[2] + r[2] * Math.sqrt(q) : -1;
};
const FACE: [Vec3, Vec3][] = [
  [[0, 0, 0], [0.17, 0.165, 0.16]],
  [[0, 0.0, 0.108], [0.118, 0.088, 0.072]],
  [[0, -0.085, 0.124], [0.106, 0.088, 0.102]],
  [[0, -0.165, 0.108], [0.082, 0.052, 0.078]],
];
const faceZ = (x: number, y: number) => Math.max(...FACE.map(([c, r]) => ellZ(x, y, c, r)));
const onFace = (x: number, y: number, dz = 0): Vec3 => [x, y, faceZ(x, y) + dz];

// mouth opening: an ellipse with its corners turned up
const MC: [number, number] = [0, -0.115], MRX = 0.082, MRY = 0.05;
const mouthTop = (x: number) => MC[1] + MRY * Math.sqrt(Math.max(0, 1 - (x / MRX) ** 2));
const mouthBot = (x: number) => MC[1] - MRY * Math.sqrt(Math.max(0, 1 - (x / MRX) ** 2));

function monkeyHead(): Shape {
  const [cranium, upperFace, muzzle, jaw] = FACE.map(([c, r]) => ellipsoid(r).move(...c));
  const brow = capsule([0.01, 0.05, 0.16], [0.09, 0.038, 0.13], 0.022, 0.015).mirror("x");
  const cheeks = ellipsoid([0.04, 0.03, 0.032]).move(0.074, -0.044, 0.142).mirror("x");
  const smileFolds = tube([onFace(0.03, -0.028, -0.004), onFace(0.06, -0.068, -0.004), onFace(0.085, -0.108, -0.006)], 0.009, { smooth: true, radiusEnd: 0.004 }).mirror("x");
  const philtrum = capsule(onFace(0.007, -0.047, -0.002), onFace(0.009, -0.063, -0.002), 0.004).mirror("x");
  const lipPts = (top: boolean) => Array.from({ length: 13 }, (_, i) => {
    const x = -0.074 + (i / 12) * 0.148;
    const y = top ? mouthTop(x) + 0.006 : mouthBot(x) - 0.005;
    return onFace(x, y, -0.006);
  });
  const lips = union(tube(lipPts(true), 0.0085, { smooth: true }), tube(lipPts(false), 0.008, { smooth: true }));
  const nose = smoothUnion(0.008,
    capsule([0, 0.0, 0.175], onFace(0, -0.025, -0.006), 0.009),                   // bridge
    ellipsoid([0.028, 0.016, 0.017]).move(...onFace(0, -0.034, -0.008)),          // flat chimp nose
    ellipsoid([0.012, 0.01, 0.012]).move(...onFace(0.017, -0.039, -0.007)).mirror("x"), // nostril wings
  );
  let head = smoothUnion(0.045, cranium, upperFace, muzzle, jaw);
  head = smoothUnion(0.012, head, brow, cheeks, smileFolds, philtrum, nose);
  head = smoothUnion(0.006, head, lips);

  const sockets = sphere(0.041).move(0.052, 0.006, 0.15).mirror("x");
  const mouthCut = smoothUnion(0.02,
    ellipsoid([MRX, MRY, 0.09]).move(MC[0], MC[1], 0.215),
    capsule([0.055, -0.105, 0.21], [0.085, -0.078, 0.19], 0.013).mirror("x"),
  );
  const nostrils = ellipsoid([0.0065, 0.004, 0.009]).rotate(25, 0, 0).move(...onFace(0.012, -0.044, 0.002)).mirror("x");
  // wrinkles: crow's feet, lines under the eyes, across the nose bridge
  const g = 0.0024;
  const crowsFeet = union(...[-18, 0, 20].map((a) => {
    const r0 = 0.05, r1 = 0.075, t = (a * Math.PI) / 180;
    return capsule(onFace(0.052 + r0 * Math.cos(t), 0.006 + r0 * Math.sin(t), -0.001), onFace(0.052 + r1 * Math.cos(t), 0.006 + r1 * Math.sin(t), -0.002), g);
  })).mirror("x");
  const underEye = tube([onFace(0.025, -0.032, -0.001), onFace(0.052, -0.04, -0.001), onFace(0.078, -0.03, -0.001)], g, { smooth: true }).mirror("x");
  const noseLines = union(...[0.03, 0.02].map((y) => capsule(onFace(-0.012, y, -0.001), onFace(0.012, y, -0.001), g * 0.9)));
  head = smoothSubtract(0.012, head, sockets);
  head = smoothSubtract(0.01, head, mouthCut);
  head = smoothSubtract(0.003, head, nostrils, crowsFeet, underEye, noseLines);

  // ears: a rim, the fold inside it and a deep hollow
  const ear = smoothSubtract(0.006,
    smoothUnion(0.006,
      subtract(ellipsoid([0.03, 0.075, 0.068]), ellipsoid([0.02, 0.058, 0.052]).move(0.02, -0.004, 0.004)),
      torus(0.05, 0.0065, 290).rotate(0, 0, 90).rotate(0, 0, 0).scale([1, 1.25, 1.1]).move(0.006, 0.0, 0.0),
      tube([[0.008, 0.035, -0.02], [0.012, 0.015, 0.018], [0.012, -0.02, 0.022], [0.01, -0.04, 0.0]], 0.0055, { smooth: true }),
    ),
    sphere(0.018).move(0.02, -0.012, 0.008),
  ).rotate(0, -20, 0).move(0.172, -0.01, -0.005);
  const ears = union(ear, ear.mirror("x"));

  // bare face; the rest is fur
  const faceRegion = intersect(
    smoothUnion(0.03, ellipsoid([0.125, 0.1, 0.2]).move(0, -0.01, 0.1), ellipsoid([0.115, 0.13, 0.2]).move(0, -0.1, 0.1)),
    box([1, 1, 1]).move(0, 0, 0.55),
  );
  const eyeShade = sphere(0.055).move(0.052, 0.006, 0.15).mirror("x");
  const lipRegion = union(tube(lipPts(true), 0.012, { smooth: true }), tube(lipPts(false), 0.012, { smooth: true }));
  const skinHead = head.material(fur)
    .paint(faceRegion.material(faceSkin))
    .paint(eyeShade.material(lidSkin), 0.015)
    .paint(lipRegion.material(lipSkin), 0.004)
    .paint(mouthCut.round(0.004).material(mouthDark))
    .paint(intersect(mouthCut.round(0.004), box([0.2, 0.02, 0.2]).move(0, mouthTop(0) - 0.004, 0.2)).material(gum));

  // eyes with lids (the laugh narrows them a little)
  const eyeball = union(
    sphere(0.034).material(eyeWhite),
    sphere(0.0255).move(0, 0, 0.0128).material(limbal),
    sphere(0.0245).move(0, 0, 0.0142).material(iris),
    sphere(0.0128).move(0, 0, 0.0257).material(pupil),
    sphere(0.0055).move(0.008, 0.01, 0.033).material(eyeWhite),
    sphere(0.0025).move(-0.006, -0.008, 0.0335).material(eyeWhite),
  );
  const lidShell = subtract(sphere(0.0375), sphere(0.032));
  const upperLid = intersect(lidShell, box([0.1, 0.1, 0.1]).rotate(-8, 0, 0).move(0, 0.077, 0.015));
  const lowerLid = intersect(lidShell, box([0.1, 0.1, 0.1]).rotate(10, 0, 0).move(0, -0.079, 0.015));
  const lids = union(upperLid, lowerLid).material(lidSkin)
    .paint(union(box([0.1, 0.004, 0.1]).rotate(-8, 0, 0).move(0, 0.0275, 0.015), box([0.1, 0.003, 0.1]).rotate(10, 0, 0).move(0, -0.029, 0.015)).color("#2b1610"));
  const eyeL = union(eyeball, lids).rotate(0, -4, 0).move(0.052, 0.006, 0.146);
  const eyeR = union(eyeball, lids).rotate(0, 4, 0).move(-0.052, 0.006, 0.146);

  // teeth one by one, following the lip line; gums above; a tongue with a groove
  const upperTeeth = union(...Array.from({ length: 8 }, (_, i) => {
    const x = (i - 3.5) * 0.0165;
    const y = mouthTop(x) - 0.01;
    const w = i === 3 || i === 4 ? 0.0178 : 0.0168;
    return box([w, 0.019, 0.011], 0.0035).rotate(0, -x * 450, 0).move(x, y, faceZ(x, y) - 0.017);
  })).material(teeth);
  const lowerTeeth = union(...Array.from({ length: 6 }, (_, i) => {
    const x = (i - 2.5) * 0.0135;
    const y = mouthBot(x) + 0.009;
    return box([0.0125, 0.014, 0.01], 0.0035).rotate(0, -x * 450, 0).move(x, y, faceZ(x, y) - 0.018);
  })).material(teeth);
  const tongueS = smoothSubtract(0.004,
    smoothUnion(0.01, ellipsoid([0.054, 0.024, 0.05]).move(0, -0.143, 0.158), ellipsoid([0.04, 0.02, 0.03]).move(0, -0.139, 0.184)),
    capsule([0, -0.118, 0.16], [0, -0.12, 0.225], 0.0035),
  ).material(tongue);

  // fur around the bare face: three rows of soft clumps lying back along the head
  const tufts: Shape[] = [];
  for (let row = 0; row < 3; row++) {
    for (let k = 0; k < 36; k++) {
      // the sides of the face only (from the temple down to the jaw), not under the chin
      const side = k < 18 ? 1 : -1, kk = k % 18;
      const th = ((side > 0 ? 55 + (kk / 17) * 85 : 305 - (kk / 17) * 85) + rndM(-3, 3) + row * 3) * Math.PI / 180;
      const ex = 0.124 + row * 0.016, ey = 0.142 + row * 0.014;
      const x = ex * Math.sin(th), y = -0.06 + ey * Math.cos(th);
      const z = Math.max(faceZ(x, y), 0.03) - 0.008 - row * 0.012;
      const out: Vec3 = [Math.sin(th) * 0.5, Math.cos(th) * 0.45 - 0.25, -0.85];
      const n = Math.hypot(...out);
      const len = rndM(0.022, 0.034);
      const tip: Vec3 = [x + (out[0] / n) * len, y + (out[1] / n) * len, z + (out[2] / n) * len];
      tufts.push(capsule([x - Math.sin(th) * 0.01, y, z - 0.01], tip, rndM(0.011, 0.014), 0.0045));
    }
  }
  const furTuftsS = U(...tufts).material(furTips);
  return union(skinHead, furTuftsS, ears.material(faceSkin), eyeL, eyeR, upperTeeth, lowerTeeth, tongueS);
}

function aviatorCap(): Shape {
  const shell = ellipsoid([0.184, 0.181, 0.177]).move(0, 0.008, -0.006);
  const above = box([1, 1, 1]).rotate(-24, 0, 0).move(0, 0.57, 0.02);
  const flaps = box([0.08, 0.17, 0.13], 0.03).move(0.165, -0.05, -0.075).mirror("x");
  // panel seams: one over the middle, one down each side
  const seamGroove = union(
    torus(0.183, 0.0028, 230).rotate(0, 0, 90).rotate(0, 90, 0).move(0, 0.008, -0.006),
    torus(0.183, 0.0028, 200).rotate(0, 0, 90).rotate(0, 90, 0).rotate(0, 0, 38).move(0, 0.008, -0.006),
    torus(0.183, 0.0028, 200).rotate(0, 0, 90).rotate(0, 90, 0).rotate(0, 0, -38).move(0, 0.008, -0.006),
  );
  const cap = smoothSubtract(0.002, intersect(shell, union(above, flaps)), seamGroove);
  const rim = intersect(torus(0.166, 0.013).rotate(-24, 0, 0).move(0, 0.07, -0.006), box([0.5, 0.5, 0.5]).move(0, 0, 0.25));
  const goggleEye = (x: number) => union(
    torus(0.044, 0.012).rotate(90, 0, 0).material(brass),
    ...Array.from({ length: 8 }, (_, i) => sphere(0.004).move(0.044, 0, 0.011).rotate(0, 0, i * 45)).map((r) => r.material(brass)),
    torus(0.046, 0.011).rotate(90, 0, 0).move(0, 0, -0.016).material(strap),                // leather cushion behind the frame
    sphere(0.042).scale([1, 1, 0.35]).move(0, 0, 0.004).material(lens),
  ).rotate(-38, x > 0 ? 8 : -8, 0).move(x, 0.118, 0.106);
  const goggles = union(
    goggleEye(0.056), goggleEye(-0.056),
    capsule([-0.02, 0.126, 0.13], [0.02, 0.126, 0.13], 0.01).material(brass),
  );
  const strapBand = box([1, 0.022, 1]).rotate(-38, 0, 0).move(0, 0.112, -0.01);
  return union(cap.material(capLeather).paint(strapBand.material(strap)), rim.material(capLeather), goggles);
}

function hand(): Shape {
  // a hand curled around a bar along X, built at the bar: fingers wrap from behind over the top
  const palm = ellipsoid([0.046, 0.034, 0.042]).move(0, -0.002, -0.036);
  const parts: Shape[] = [];
  const nails: Shape[] = [];
  [-0.027, -0.009, 0.009, 0.027].forEach((x, i) => {
    const l = i === 0 || i === 3 ? 0.92 : 1;
    const pts: Vec3[] = [[x, 0.02, -0.042], [x, 0.031, -0.006 * l], [x, 0.014, 0.026 * l], [x, -0.012 * l, 0.022 * l]];
    parts.push(tube(pts, 0.0102, { smooth: true, radiusEnd: 0.0085 }));
    parts.push(sphere(0.0115).move(...pts[1]), sphere(0.0105).move(...pts[2]));   // knuckles
    nails.push(ellipsoid([0.0075, 0.0035, 0.009]).rotate(-60, 0, 0).move(x, -0.011 * l, 0.03 * l));
  });
  const thumb = tube([[-0.04, -0.015, -0.042], [-0.047, -0.026, -0.006], [-0.03, -0.021, 0.018]], 0.0115, { smooth: true, radiusEnd: 0.009 });
  nails.push(ellipsoid([0.0075, 0.004, 0.009]).rotate(0, 40, 0).move(-0.027, -0.028, 0.024));
  // knuckle creases on the back of each finger
  const creases = union(...[-0.027, -0.009, 0.009, 0.027].flatMap((x) => [capsule([x - 0.007, 0.043, -0.006], [x + 0.007, 0.043, -0.006], 0.0016), capsule([x - 0.006, 0.026, 0.035], [x + 0.006, 0.026, 0.035], 0.0015)]));
  const backFur = U(...Array.from({ length: 7 }, (_, i) => capsule([-0.03 + i * 0.01, 0.02, -0.06], [-0.03 + i * 0.01 + rndM(-0.004, 0.004), 0.035, -0.02], 0.007, 0.0015))).material(furTips);
  const handS = smoothSubtract(0.002, smoothUnion(0.01, palm, thumb, ...parts), creases).material(handSkin);
  return union(handS, U(...nails).material(nail), backFur);
}

// wheel geometry (see steering): hands at about ten and two
const wheelC: Vec3 = [DX, 0.88, -0.02];
const tilt = -62;
const handAt = (deg: number): Vec3 => {
  const a = (deg * Math.PI) / 180, R = 0.19, t = (tilt * Math.PI) / 180;
  const lx = Math.sin(a) * R, lz = Math.cos(a) * R;
  return [wheelC[0] + lx, wheelC[1] - lz * Math.sin(t), wheelC[2] + lz * Math.cos(t)];
};
const handL = handAt(52), handR = handAt(-52);

/** A ribbed knit band around an axis (Y), centered at the origin: cuffs and waistband. */
function ribbed(r: number, h: number, ribs: number): Shape {
  return subtract(cylinder(r, h, h * 0.25), box([0.004, h * 2, r]).move(0, 0, r).radialRepeat(ribs)).material(knit);
}

function monkeyBody(): Shape {
  const T: Vec3 = [DX, 0.85, -0.52], TR: Vec3 = [0.19, 0.24, 0.15];
  const torsoZ = (x: number, y: number) => Math.max(ellZ(x - DX, y - T[1], [0, 0, 0], TR) + T[2], ellZ(x - DX, y - 0.92, [0, 0, 0], [0.15, 0.1, 0.06]) - 0.42);
  const torso = smoothUnion(0.06,
    ellipsoid(TR).move(...T),
    ellipsoid([0.2, 0.1, 0.14]).move(DX, 1.0, -0.52),
    ellipsoid([0.15, 0.1, 0.06]).move(DX, 0.92, -0.42),       // chest
  );
  const elbowL: Vec3 = [handL[0] + 0.07, 0.84, -0.27], elbowR: Vec3 = [handR[0] - 0.07, 0.84, -0.27];
  const wristL: Vec3 = [handL[0] + 0.01, handL[1] - 0.03, handL[2] - 0.08], wristR: Vec3 = [handR[0] - 0.01, handR[1] - 0.03, handR[2] - 0.08];
  const shL: Vec3 = [DX + 0.18, 1.0, -0.5], shR: Vec3 = [DX - 0.18, 1.0, -0.5];
  const sleeve = (sh: Vec3, el: Vec3, wr: Vec3) => smoothUnion(0.02,
    capsule(sh, el, 0.068, 0.058), capsule(el, wr, 0.058, 0.05),
    sphere(0.062).move(...el),
  );
  const arms = union(sleeve(shL, elbowL, wristL), sleeve(shR, elbowR, wristR));
  // folds: rings of creases around the elbows and forearms, folds across the belly
  const along = (a: Vec3, b: Vec3, t: number): Vec3 => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
  const ringAt = (a: Vec3, b: Vec3, t: number, r: number, arc: number, roll: number) =>
    torus(r, 0.004, arc).rotate(0, roll, 0).aim(along(a, b, t), along(a, b, t + 0.01)).move(0, 0, 0);
  const sleeveFolds = union(
    ...[0.62, 0.78, 0.9].map((t, i) => torus(0.064, 0.0045, 200).rotate(0, 30 + i * 50, 0).aim(along(shL, elbowL, t), along(shL, elbowL, t + 0.05))),
    ...[0.62, 0.78, 0.9].map((t, i) => torus(0.064, 0.0045, 200).rotate(0, 200 + i * 40, 0).aim(along(shR, elbowR, t), along(shR, elbowR, t + 0.05))),
    ...[0.2, 0.45, 0.7].map((t, i) => torus(0.056, 0.004, 160).rotate(0, 90 + i * 70, 0).aim(along(elbowL, wristL, t), along(elbowL, wristL, t + 0.05))),
    ...[0.2, 0.45, 0.7].map((t, i) => torus(0.056, 0.004, 160).rotate(0, 250 + i * 60, 0).aim(along(elbowR, wristR, t), along(elbowR, wristR, t + 0.05))),
  );
  void ringAt;
  const bellyFolds = union(...[0.74, 0.7].map((y, i) =>
    tube([[DX - 0.13, y + 0.02, torsoZ(DX - 0.13, y) - 0.002], [DX + (i ? 0.04 : -0.03), y, torsoZ(DX, y) - 0.002], [DX + 0.14, y + 0.025, torsoZ(DX + 0.14, y) - 0.002]], 0.005, { smooth: true })));
  // seams: shoulder yokes and a seam across the chest
  const seams = union(
    tube([[DX - 0.17, 1.02, -0.43], [DX - 0.1, 1.0, torsoZ(DX - 0.1, 1.0) + 0.04], [DX + 0.1, 1.0, torsoZ(DX + 0.1, 1.0) + 0.04], [DX + 0.17, 1.02, -0.43]], 0.0028, { smooth: true }),
    torus(0.068, 0.003).rotate(0, 0, 90).rotate(0, 20, 0).move(...shL), torus(0.068, 0.003).rotate(0, 0, 90).rotate(0, -20, 0).move(...shR),
  );
  const zipLine = (t: number): Vec3 => { const y = 1.0 - t * 0.34; const x = DX - 0.02; return [x, y, Math.max(torsoZ(x, y), -0.44) + 0.012]; };
  let jacketS = smoothUnion(0.04, torso, arms);
  jacketS = smoothSubtract(0.003, jacketS, sleeveFolds, bellyFolds, seams);
  // a slightly raised front placket over the zip
  const placket = tube(Array.from({ length: 6 }, (_, i) => { const p = zipLine(i / 5); return [p[0] + 0.022, p[1], p[2] - 0.008] as Vec3; }), 0.012, { smooth: true });
  jacketS = smoothUnion(0.006, jacketS, placket);
  const jacket = jacketS.material(jacketLeather);

  // zip: teeth in a row down the front, a slider at the top
  const zip = union(
    ...Array.from({ length: 34 }, (_, i) => box([0.012, 0.004, 0.005], 0.0012).move(...zipLine(i / 33)).move((i % 2 ? 0.003 : -0.003), 0, 0)),
    box([0.016, 0.022, 0.01], 0.003).move(...zipLine(0.12)).move(0, 0, 0.004),
    box([0.008, 0.026, 0.004], 0.002).move(...zipLine(0.17)).move(0, 0, 0.009),
  ).material(zipMetal);
  // chest pockets: a flap with a snap
  const pocket = (x: number) => {
    const y = 0.8, z = torsoZ(x, y);
    const flap = extrude([[-0.05, 0.02], [0.05, 0.02], [0.045, -0.015], [0, -0.028], [-0.045, -0.015]], 0.012, 0.004)
      .rotate(-22, x > DX ? -18 : 18, 0).move(x, y, z + 0.004);
    const button = cylinder(0.008, 0.006, 0.002).rotate(90, 0, 0).rotate(-22, 0, 0).move(x, y - 0.016, z + 0.012);
    return union(flap.material(jacketLeather), button.material(snap));
  };
  // ribbed knit waistband and cuffs
  const waist = ribbed(0.2, 0.07, 90).scale([1, 1, 0.78]).move(DX, 0.66, -0.52);
  const dirL: Vec3 = [wristL[0] - elbowL[0], wristL[1] - elbowL[1], wristL[2] - elbowL[2]];
  const dirR: Vec3 = [wristR[0] - elbowR[0], wristR[1] - elbowR[1], wristR[2] - elbowR[2]];
  const cuff = (w: Vec3, d: Vec3) => { const n = Math.hypot(...d); const u: Vec3 = [d[0] / n, d[1] / n, d[2] / n];
    return ribbed(0.048, 0.045, 36).move(0, 0.0225, 0).aim([w[0] - u[0] * 0.02, w[1] - u[1] * 0.02, w[2] - u[2] * 0.02], [w[0] + u[0], w[1] + u[1], w[2] + u[2]]); };
  // thick sheepskin collar: a rolled ring and two big pointed collar flaps, all fluffy
  const flapOutline = curve([[0, 0], [0.07, 0.03], [0.1, -0.06], [0.07, -0.15], [0.02, -0.08]]);
  const collar = smoothUnion(0.02,
    torus(0.118, 0.048).scale([1, 0.72, 1]).move(DX, 1.07, -0.5),
    extrude(flapOutline, 0.03, 0.012).rotate(-16, -12, 0).move(DX + 0.02, 1.05, -0.38),
    extrude(flapOutline.map(([x, y]) => [-x, y] as [number, number]), 0.03, 0.012).rotate(-16, 12, 0).move(DX - 0.02, 1.05, -0.38),
  ).displace(0.006, 35, 3).displace(0.0025, 110, 9).material(shearling);
  // sheepskin lining showing along the open front
  const lining = tube(Array.from({ length: 5 }, (_, i) => { const p = zipLine(i / 4 * 0.35); return [p[0] - 0.03, p[1], p[2] - 0.004] as Vec3; }), 0.014, { smooth: true })
    .displace(0.003, 90, 4).material(shearling);
  const neck = cylinder(0.08, 0.16).move(DX, 1.15, -0.48).material(fur);
  const wristFur = U(...[wristL, wristR].flatMap((w) => Array.from({ length: 6 }, (_, i) =>
    capsule([w[0] + (i - 2.5) * 0.012, w[1] + 0.03, w[2] + 0.03], [w[0] + (i - 2.5) * 0.014, w[1] + 0.035, w[2] + 0.055], 0.008, 0.0015)))).material(furTips);
  const thighs = union(
    capsule([DX + 0.09, 0.62, -0.5], [DX + 0.1, 0.62, -0.08], 0.08),
    capsule([DX - 0.09, 0.62, -0.5], [DX - 0.1, 0.62, -0.08], 0.08),
  ).material(fur);
  return union(jacket, zip, pocket(DX + 0.1), pocket(DX - 0.14), waist, cuff(wristL, dirL), cuff(wristR, dirR), collar, lining, neck, wristFur, thighs);
}

function scarf(): Shape {
  // wrapped twice round the neck over the collar, with folds, knotted at the side
  const wrap = smoothUnion(0.015,
    torus(0.108, 0.04).scale([1, 0.85, 1]).rotate(8, 0, 4).move(DX, 1.13, -0.48),
    torus(0.104, 0.036).scale([1, 0.8, 1]).rotate(-4, 0, -6).move(DX, 1.18, -0.49),
  ).displace(0.007, 22, 5).displace(0.003, 60, 8);
  const knot = smoothUnion(0.02,
    ellipsoid([0.05, 0.042, 0.038]).move(DX - 0.085, 1.12, -0.4),
    ellipsoid([0.035, 0.05, 0.03]).rotate(0, 0, 30).move(DX - 0.1, 1.08, -0.4),
  ).displace(0.006, 35, 2);
  const hang = ellipsoid([0.045, 0.1, 0.018]).rotate(-12, 0, 18).displace(0.005, 30, 11).move(DX - 0.115, 1.01, -0.39);
  // the loose end flying back in the wind, with a fringe
  const n = 16, len = 1.0;
  const top: [number, number][] = [], bot: [number, number][] = [];
  for (let i = 0; i <= n; i++) {
    const t = i / n, z = -t * len;
    const wave = Math.sin(t * Math.PI * 2.4) * 0.06 * t;
    const half = 0.07 + 0.02 * t;
    top.push([z, wave + half - t * 0.06]);
    bot.push([z, wave - half - t * 0.06]);
  }
  const endZ = -len, endTop = top[n][1], endBot = bot[n][1];
  const fray: [number, number][] = [];
  for (let k = 1; k < 18; k++) fray.push([endZ - (k % 2 ? 0.06 : 0.0), endTop + ((endBot - endTop) * k) / 18]);
  const band = extrude([...top, ...fray, ...bot.reverse()], 0.016, 0.005, "x")
    .displace(0.004, 18, 7)
    .twist(25).rotate(0, 32, 0).move(DX - 0.07, 1.1, -0.56);
  return union(wrap, knot, hang, band).material(scarfRed);
}

const headPos: Vec3 = [DX, 1.36, -0.47];
const head = union(monkeyHead(), aviatorCap()).scale(1.2).rotate(-10, -16, 0).move(...headPos);

export const monkey = [
  object("monkey_head", head).voxelSize(0.0013),
  object("monkey_body", monkeyBody()).voxelSize(0.0022),
  object("monkey_hands", union(
    hand().rotate(tilt + 90, 0, 0).move(...handL),
    hand().rotate(tilt + 90, 0, 0).move(...handR),
  )).voxelSize(0.0013).pieces(2),
  object("scarf", scarf()).voxelSize(0.0025),
];

export const car = [
  object("body", union(paintedBody, grilleBack)).voxelSize(0.006),
  object("chrome_front", union(grille, headlight, indicators, frontBumper, plate)).voxelSize(0.003).pieces(6),
  object("chrome_rear", union(rearBumper, tailLights)).voxelSize(0.004).pieces(3),
  object("windshield", union(windshield, wipers, mirrors)).voxelSize(0.003).pieces(4),
  object("interior", union(dashboard, seat(-0.32), seat(0.32), steering, column, doorHandles, cockpitRoll)).voxelSize(0.004).pieces(3),
  object("wheels", wheels).voxelSize(0.004).pieces(4),
];

// The car is a cartoon: a little shorter and taller than a real one. The monkey keeps
// his own proportions and moves with the seat and the wheel.
const CAR_SCALE: Vec3 = [1.04, 1.07, 0.92];
export default scene(
  group("car", ...car).scale(CAR_SCALE),
  group("driver", ...monkey).position(DX * (CAR_SCALE[0] - 1), 0.88 * (CAR_SCALE[1] - 1), 0.0),
).settings({ textures: true });
