// Clean product: a running sneaker (one right shoe, toe toward +Z, sole on the floor).
// Tests a shaped sole made of two materials with tread cut in the bottom, a soft knit
// upper with raised overlays, laces crossing over a tongue, small eyelets, and printed
// marks that must follow a curved side.
import { sticker,
  box,
  curve,
  drawing,
  extrude,
  font,
  intersect,
  material,
  object,
  roundRect,
  scene,
  smoothIntersect,
  subtract,
  torus,
  tube,
  union,
  type Vec2,
  type Vec3,
} from "codeto3d";

// ---------- materials ----------
const rubber = material({
  name: "rubber",
  color: "#2a2c30",
  roughness: 0.85,
  pattern: { kind: "grain", scale: 0.0015, bump: 0.4 },
});
const foam = material({
  name: "foam",
  color: "#f3f1ec",
  roughness: 0.75,
  pattern: { kind: "grain", scale: 0.003, bump: 0.15, color2: "#e9e6df" },
});
const knit = material({
  name: "knit",
  color: "#3b6db4",
  roughness: 0.9,
  pattern: { kind: "fabric", color2: "#30609f", scale: 0.0018, bump: 0.5 },
});
const tongueMesh = material({
  name: "tongue",
  color: "#2b3a55",
  roughness: 0.9,
  pattern: { kind: "fabric", color2: "#222f47", scale: 0.0018, bump: 0.5 },
});
const lining = material({ name: "lining", color: "#1c2232", roughness: 0.9 });
const synthetic = material({ name: "overlay", color: "#e8eaee", roughness: 0.45 });
const heelSynth = material({ name: "heel_counter", color: "#20242c", roughness: 0.4 });
const accent = material({ name: "accent", color: "#ff6a2b", roughness: 0.5 });
const laceMat = material({ name: "lace", color: "#f6f6f4", roughness: 0.85 });
const eyeletMat = material({ name: "eyelet", color: "#9ea3ab", metallic: 1, roughness: 0.35 });

const bold = font("arialbd");
// Smooth outlines; 6 degrees per point is plenty at this size and builds twice as fast.
const smooth = (pts: Vec2[]) => curve(pts, { step: 6 });

// ---------- outlines ----------
// Footprint of a right shoe seen from above, points [x, z]: big toe and arch on +X.
const foot: Vec2[] = [
  [0, -0.14],
  [0.028, -0.134],
  [0.039, -0.112],
  [0.038, -0.07],
  [0.035, -0.03],
  [0.042, 0.01],
  [0.05, 0.05],
  [0.051, 0.085],
  [0.045, 0.115],
  [0.03, 0.135],
  [0.01, 0.143],
  [-0.012, 0.14],
  [-0.033, 0.125],
  [-0.045, 0.095],
  [-0.047, 0.055],
  [-0.043, 0.01],
  [-0.04, -0.03],
  [-0.041, -0.07],
  [-0.04, -0.112],
  [-0.03, -0.134],
];
const scaled = (pts: Vec2[], sx: number, sz: number) => pts.map(([x, z]) => [x * sx, z * sz] as Vec2);

// ---------- sole ----------
// Side profile, points [z, y]: a little toe spring, thicker under the heel.
const soleSide = smooth([
  [-0.147, 0.008],
  [-0.141, 0.001],
  [-0.12, 0.0],
  [-0.06, 0.0],
  [0.0, 0.0],
  [0.06, 0.0],
  [0.11, 0.004],
  [0.14, 0.014],
  [0.15, 0.026],
  [0.14, 0.031],
  [0.09, 0.024],
  [0.03, 0.025],
  [-0.05, 0.032],
  [-0.12, 0.038],
  [-0.147, 0.036],
]);
// The smooth curve swings a little below its points: cut it flat at the floor.
const soleBody = smoothIntersect(
  0.004,
  extrude(smooth(foot), 0.2, 0, "y").move(0, 0.05, 0),
  extrude(soleSide, 0.2, 0, "x"),
).slice([0, -1, 0]);

// The bottom 6 mm is rubber; it wraps up the toe.
const outsoleZone = extrude(
  smooth([
    [-0.16, -0.01],
    [0.16, -0.01],
    [0.16, 0.03],
    [0.14, 0.021],
    [0.1, 0.009],
    [0.0, 0.0065],
    [-0.13, 0.0075],
    [-0.16, 0.012],
  ]),
  0.2,
  0,
  "x",
);
// A thin orange line along the foam, rising toward the heel.
const soleLine = extrude(
  smooth([
    [-0.16, 0.0225],
    [-0.06, 0.0175],
    [0.04, 0.0125],
    [0.12, 0.014],
    [0.12, 0.017],
    [0.04, 0.0155],
    [-0.06, 0.0205],
    [-0.16, 0.0255],
  ]),
  0.2,
  0,
  "x",
);

// Tread: grooves across the forefoot and heel and one along the middle, kept off the
// edge so the sole's sides stay closed.
const groove = box([0.12, 0.006, 0.0025]);
const tread = intersect(
  union(
    groove.repeat([1, 1, 0.011], [1, 1, 9]).move(0, 0, 0.065),
    groove.repeat([1, 1, 0.011], [1, 1, 6]).move(0, 0, -0.095),
    box([0.003, 0.006, 0.2]).move(0, 0, 0.0),
  ),
  extrude(smooth(scaled(foot, 0.8, 0.92)), 0.02, 0, "y"),
);

const sole = subtract(soleBody, tread)
  .material(foam)
  .paint(outsoleZone.material(rubber))
  .paint(soleLine.material(accent));

// ---------- upper ----------
// Side profile, points [z, y]: heel collar, the dip at the ankle, the instep, the toe.
const upperSide = smooth([
  [-0.138, 0.02],
  [-0.14, 0.06],
  [-0.137, 0.095],
  [-0.131, 0.114],
  [-0.112, 0.113],
  [-0.088, 0.096],
  [-0.062, 0.094],
  [-0.04, 0.1],
  [0.0, 0.088],
  [0.05, 0.068],
  [0.09, 0.054],
  [0.12, 0.044],
  [0.14, 0.03],
  [0.142, 0.02],
]);
// The side profile is bent so the top is a dome across the foot, not flat.
const upperBody = smoothIntersect(
  0.012,
  // From 1.5 cm up: the bent profile reaches below it near the sides.
  extrude(smooth(scaled(foot, 0.9, 0.965)), 0.2, 0, "y").move(0, 0.115, 0),
  extrude(upperSide, 0.2, 0, "x").bend(600),
);

// The opening for the foot (built around its own middle, then moved).
const openingOutline = smooth([
  [0, -0.038],
  [0.026, -0.027],
  [0.031, 0],
  [0.022, 0.03],
  [0, 0.039],
  [-0.022, 0.03],
  [-0.031, 0],
  [-0.026, -0.027],
]);
const openingAt = (s: number) => extrude(openingOutline, 0.1, 0, "y").scale([s, 1, s]).move(0, 0.11, -0.085);
const opening = openingAt(1);

// Height of the instep along the middle of the shoe (measured with `query --ray`).
const instepY = (z: number) => (z <= -0.03 ? 0.099 : 0.099 - (z + 0.03) * 0.378);

// A printed stripe sweeping up from the midfoot to the heel, on both sides.
const stripe = drawing()
  .line(
    [
      [0.05, 0.03],
      [0.0, 0.042],
      [-0.05, 0.058],
      [-0.088, 0.068],
    ],
    0.004,
    { widthEnd: 0.016, smooth: true },
  )
  .shape(0.03, "x");
const knitUpper = subtract(upperBody, opening)
  .material(knit)
  .paint(openingAt(1.08).move(0, -0.02, 0).material(lining))
  .paint(stripe.move(0.05, 0, 0).material(accent))
  .paint(stripe.move(-0.05, 0, 0).material(accent));

const notMiddle = (half: number) => subtract(box([0.2, 0.3, 0.4]), box([half * 2, 0.3, 0.4]));

// Eyestays: the strips along both sides of the lacing.
const eyestayZone = extrude(
  smooth([
    [-0.05, 0.13],
    [-0.05, instepY(-0.05) - 0.012],
    [0.0, instepY(0.0) - 0.011],
    [0.06, instepY(0.06) - 0.009],
    [0.072, instepY(0.072) - 0.002],
    [0.065, 0.09],
    [0.0, 0.13],
  ]),
  0.2,
  0,
  "x",
);


// Heel counter: a firm cup around the back of the heel.
const heelZone = extrude(
  smooth([
    [-0.2, 0.0],
    [-0.085, 0.0],
    [-0.088, 0.035],
    [-0.105, 0.07],
    [-0.125, 0.09],
    [-0.2, 0.1],
  ]),
  0.2,
  0,
  "x",
);


// Toe cap: a thin bumper over the front of the toe.
const toeZone = extrude(
  smooth([
    [0.2, 0.0],
    [0.105, 0.0],
    [0.11, 0.03],
    [0.13, 0.045],
    [0.2, 0.06],
  ]),
  0.2,
  0,
  "x",
);
// Padded collar around the opening.
const collarZone = openingAt(1.22);

// Raised overlays: one skin, the knit grown 2 mm, cut to all the panels at once and
// painted per panel (one grown copy of the body instead of one per panel).
const overlays = subtract(
  intersect(
    upperBody.round(0.002),
    union(intersect(eyestayZone, notMiddle(0.0115)), heelZone, toeZone, collarZone),
  ),
  opening,
)
  .material(synthetic)
  .paint(heelZone.material(heelSynth))
  .paint(collarZone.material(lining));

// Tongue: a padded strip under the laces, sticking up out of the opening.
const tongue = smoothIntersect(
  0.003,
  extrude(
  smooth([
    [0.03, instepY(0.03) - 0.004],
    [-0.03, instepY(-0.03) - 0.004],
    [-0.058, 0.098],
    [-0.072, 0.114],
    [-0.074, 0.122],
    [-0.066, 0.124],
    [-0.05, 0.108],
    [-0.03, instepY(-0.03) + 0.004],
    [0.03, instepY(0.03) + 0.003],
  ]),
  0.2,
  0,
  "x",
  ).bend(600),
  box([0.046, 0.3, 0.4]),
).material(tongueMesh);
const tongueLabel = bold.text("VELO", { height: 0.007 }).shape(0.02, "z").rotate(-40, 0, 0).move(0, 0.106, -0.058);

// Pull tab: a loop standing up behind the heel collar.
const pullTab = subtract(
  extrude(roundRect(0.018, 0.028, 0.006), 0.004, 0.0012),
  extrude(roundRect(0.008, 0.014, 0.004), 0.01).move(0, 0.006, 0),
)
  .rotate(-20, 0, 0)
  .move(0, 0.11, -0.136)
  .material(heelSynth);

// Logo printed on the heel counter's back and both sides, as stickers: each lands on
// the first surface seen from its projector, reading the right way from there.
const sideLogo = bold.text("VELO", { height: 0.007 });

const heelArt = bold.text("VELO", { height: 0.009 });
const upper = union(knitUpper, overlays, tongue.paint(tongueLabel.material(synthetic)), pullTab)
  .paint(sticker(heelArt, { from: [0, 0.05, -1], toward: [0, 0.05, -0.14] }).material(synthetic))
  .paint(sticker(sideLogo, { from: [1, 0.046, -0.109], toward: [0, 0.046, -0.109] }).material(synthetic))
  .paint(sticker(sideLogo, { from: [-1, 0.046, -0.109], toward: [0, 0.046, -0.109] }).material(synthetic));

// ---------- laces and eyelets ----------
// Both sit on the upper: eyelets dropped onto it and turned to stand square on it,
// laces built on a flat floor (y = height above the surface) and laid on it.
const rows = [-0.036, -0.019, -0.002, 0.015, 0.032, 0.049];
const ex = 0.0195; // eyelets sit this far from the middle
const eyelet = (x: number, z: number) => torus(0.0028, 0.0009).move(x, 0.2, z).dropOnto(upper, { align: true, gap: -0.0006 });
const eyelets = union(...rows.flatMap((z) => [eyelet(ex, z), eyelet(-ex, z)])).material(eyeletMat);

const laceR = 0.0015;
const span = (z0: number, z1: number, x0: number, lift: number) =>
  tube(
    [
      [x0, 0.0015, z0],
      [0, 0.0035 + lift, (z0 + z1) / 2],
      [-x0, 0.0015, z1],
    ],
    laceR,
    { smooth: true },
  );
const laceParts = [span(rows[5], rows[5], ex, 0)];
for (let i = rows.length - 1; i > 0; i--) {
  laceParts.push(span(rows[i], rows[i - 1], ex, 0.0012), span(rows[i], rows[i - 1], -ex, 0));
}
// A bow at the top: two loops and two loose ends lying on the tongue.
const top = rows[0];
const knotY = 0.004;
const bowLoop = (side: number) =>
  torus(0.011, laceR)
    .scale([1, 1, 0.6])
    .rotate(0, 0, side * 20)
    .move(side * 0.012, knotY + 0.002, top - 0.002);
const lacesEnd = (side: number) =>
  tube(
    [
      [0, knotY, top],
      [side * 0.01, knotY - 0.001, top + 0.008],
      [side * 0.026, 0.002, top + 0.018],
      [side * 0.034, 0.0015, top + 0.022],
    ],
    laceR,
    { smooth: true },
  );
const laces = union(...laceParts, bowLoop(1), bowLoop(-1), lacesEnd(1), lacesEnd(-1)).onSurface(upper).material(laceMat);

export default scene(
  object("sole", sole),
  object("upper", upper),
  object("laces", laces).voxelSize(0.0005),
  object("eyelets", eyelets).voxelSize(0.0005).pieces(12),
).settings({ voxelSize: 0.001 });
