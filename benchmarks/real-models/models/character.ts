// Character: an adult man standing relaxed in casual clothes (button shirt, chinos, sneakers),
// about 1.75 m tall, feet on y = 0, facing +Z, weight on his right leg. A clean, stylized-realistic game look:
// a real face (nose, eyes with whites and irises, lids, brows, lips, ears), shaped hair,
// hands with fingers, collar, cuffs, buttons, belt, seams and shoe soles.
import {
  box, capsule, cone, curve, cylinder, drawing, ellipsoid, extrude, group, intersect, material, object, scene,
  smoothSubtract, smoothUnion, sphere, subtract, torus, tube, union,
  type Shape, type Vec3,
} from "codeto3d";

// ---------- materials ----------
const skin = material({ name: "skin", color: "#d9a27f", roughness: 0.55 });
const blushMat = material({ name: "skin_blush", color: "#d99a80", roughness: 0.55 });
const lips = material({ name: "lips", color: "#b4685c", roughness: 0.45 });
const eyeWhite = material({ name: "eye_white", color: "#f2eee8", roughness: 0.15 });
const iris = material({ name: "iris", color: "#4d6a3a", roughness: 0.15 });
const pupil = material({ name: "pupil", color: "#111111", roughness: 0.1 });
const hairMat = material({
  name: "hair", color: "#3b2619", roughness: 0.5,
  pattern: { kind: "hair", color2: "#1e120a", scale: 0.005, axis: [0, 1, -0.35] },
});
const browMat = material({ name: "brows", color: "#2e1d12", roughness: 0.7 });
const shirtMat = material({
  name: "shirt", color: "#7b9bb8", roughness: 0.85,
  pattern: { kind: "fabric", color2: "#5f7f9c", scale: 0.003, bump: 0.6 },
});
const buttonMat = material({ name: "button", color: "#ece6da", roughness: 0.35 });
const chinoMat = material({
  name: "chinos", color: "#5e5546", roughness: 0.85,
  pattern: { kind: "fabric", color2: "#4b4337", scale: 0.003, bump: 0.6 },
});
const seamMat = material({ name: "seam", color: "#463f33", roughness: 0.9 });
const beltMat = material({
  name: "belt", color: "#4a2e1c", roughness: 0.5,
  pattern: { kind: "grain", scale: 0.002, bump: 0.4 },
});
const brass = material({ name: "buckle", color: "#c2a46a", metallic: 1, roughness: 0.3 });
const shoeUpper = material({
  name: "shoe_upper", color: "#e6e2da", roughness: 0.6,
  pattern: { kind: "grain", scale: 0.002, bump: 0.3 },
});
const shoeSole = material({ name: "shoe_sole", color: "#f4f3ef", roughness: 0.7 });
const shoeAccent = material({ name: "shoe_accent", color: "#2f4b6e", roughness: 0.6 });

// ---------- head (built around its own middle, then moved up) ----------
const HEAD_Y = 1.635;
// the head turns a little to its left and tilts a touch, around the middle of the neck
const NECK: Vec3 = [0, 1.5, -0.02];
const HEAD_TURN: Vec3 = [0, 6, -2];

function head(): Shape {
  const cranium = ellipsoid([0.075, 0.092, 0.096]).move(0, 0.02, -0.012);
  const face = ellipsoid([0.062, 0.07, 0.064]).move(0, -0.022, 0.02);
  const jaw = ellipsoid([0.048, 0.026, 0.05]).move(0, -0.066, 0.012);
  const chin = ellipsoid([0.025, 0.017, 0.018]).move(0, -0.085, 0.062);
  const muzzle = ellipsoid([0.029, 0.027, 0.024]).move(0, -0.046, 0.07);  // the curve over the teeth
  const cheeks = smoothUnion(0.01,
    ellipsoid([0.024, 0.013, 0.02]).move(0.043, -0.006, 0.055),      // cheekbone
    ellipsoid([0.023, 0.024, 0.024]).move(0.031, -0.036, 0.054),     // soft lower cheek
  ).mirror("x");
  const browRidge = ellipsoid([0.054, 0.011, 0.018]).move(0, 0.026, 0.078);
  // nose: a straight bridge, a defined tip and small wings, blended into one piece
  const nose = smoothUnion(0.008,
    capsule([0, 0.014, 0.089], [0, -0.018, 0.106], 0.005, 0.0062).scale([1.1, 1, 1]),
    ellipsoid([0.0072, 0.007, 0.0075]).move(0, -0.022, 0.105),
    ellipsoid([0.0046, 0.0042, 0.005]).move(0.008, -0.026, 0.098).mirror("x"),
  );
  const ears = smoothSubtract(0.003,
    smoothUnion(0.004,
      ellipsoid([0.008, 0.027, 0.016]).rotate(-12, -20, 0).move(0.076, -0.008, -0.01),
      ellipsoid([0.007, 0.01, 0.009]).move(0.074, -0.03, -0.006),
    ),
    ellipsoid([0.005, 0.017, 0.009]).rotate(-12, -20, 0).move(0.082, -0.006, -0.006),
  ).mirror("x");
  const sockets = ellipsoid([0.014, 0.01, 0.009]).move(0.029, 0.011, 0.085).mirror("x");
  const upperLip = ellipsoid([0.0175, 0.0034, 0.0045]).move(0, -0.0475, 0.0885);
  const lowerLip = ellipsoid([0.0148, 0.0042, 0.0048]).move(0, -0.0555, 0.0865);
  const mouthLine = capsule([-0.018, -0.0515, 0.099], [0.018, -0.0515, 0.099], 0.001);
  const neck = capsule([0, -0.06, -0.022], [0, -0.21, -0.02], 0.049);

  const skull = smoothSubtract(0.008,
    smoothUnion(0.028, cranium, face, jaw, chin, muzzle, cheeks, browRidge),
    sockets,
  );
  const base = smoothSubtract(0.0015,
    smoothUnion(0.004,
      smoothUnion(0.008, skull, neck),
      nose, ears, upperLip, lowerLip),
    mouthLine,
  );

  // painted details on the front of the face: lip color, brows
  const lipPaint = drawing().fill(curve([
    [0, -0.0452], [0.005, -0.0443], [0.013, -0.0478], [0.019, -0.0515], [0.01, -0.0578],
    [0, -0.0592], [-0.01, -0.0578], [-0.019, -0.0515], [-0.013, -0.0478], [-0.005, -0.0443],
  ])).shape(0.05).move(0, 0, 0.093);
  const browHalf = drawing()
    .line([[0.012, 0.026], [0.024, 0.0305], [0.038, 0.0315], [0.052, 0.026]], 0.0048, { smooth: true, widthEnd: 0.0018 });
  const brows = browHalf.add(browHalf.flip("x")).shape(0.05).move(0, 0, 0.08);
  // short sideburns and a faded nape, painted on the skin below the hair's edge
  const sideburns = union(
    ellipsoid([0.014, 0.026, 0.008]).move(0.072, 0.02, 0.024).mirror("x"),
    intersect(ellipsoid([0.085, 0.05, 0.1]).move(0, -0.005, -0.03), box([0.3, 0.3, 0.2]).move(0, 0, -0.1)),
  );
  const blush = ellipsoid([0.02, 0.014, 0.03]).move(0.042, -0.02, 0.07).mirror("x");
  const headS = base.material(skin)
    .paint(blush.material(blushMat), 0.02)
    .paint(sideburns.material(hairMat), 0.008)
    .paint(lipPaint.material(lips), 0.0015)
    .paint(brows.material(browMat), 0.0008);

  // eyes: a white ball with an iris and pupil painted on, under skin lids
  const R = 0.0122;
  const ball = sphere(R).material(eyeWhite)
    .paint(cylinder(0.0057, 0.01).rotate(90, 0, 0).move(0, 0, R).material(iris), 0.0006)
    .paint(cylinder(0.0024, 0.01).rotate(90, 0, 0).move(0, 0, R).material(pupil))
    .paint(sphere(0.0012).move(0.002, 0.002, R).color("#ffffff"));
  const lidShell = subtract(sphere(R + 0.0024), sphere(R - 0.0006));
  const upperLid = intersect(lidShell, box([0.05, 0.05, 0.05]).rotate(-18, 0, 0).move(0, 0.0295, 0.008));
  const lowerLid = intersect(lidShell, box([0.05, 0.05, 0.05]).rotate(14, 0, 0).move(0, -0.0342, 0.008));
  const lids = union(upperLid, lowerLid).material(skin)
    .paint(box([0.05, 0.0016, 0.05]).rotate(-18, 0, 0).move(0, 0.0045, 0.008).material(browMat));
  const eye = union(ball, lids).rotate(0, 6, 0).move(0.031, 0.007, 0.0745).mirror("x");

  return union(headS, eye);
}

function hair(): Shape {
  // a shell a little bigger than the skull, set up and back so that it sinks under the skin
  // along a soft hairline at the forehead and temples
  const capShape = smoothUnion(0.03,
    ellipsoid([0.081, 0.09, 0.1]).move(0, 0.043, -0.03),
    ellipsoid([0.074, 0.07, 0.066]).move(0, -0.01, -0.05),   // down the back of the head
  );
  const temples = sphere(0.02).move(0.046, 0.078, 0.062).mirror("x");
  const earCut = ellipsoid([0.04, 0.045, 0.04]).move(0.085, -0.025, 0.0).mirror("x");
  const napeCut = box([0.3, 0.2, 0.3]).rotate(-20, 0, 0).move(0, -0.14, -0.06);
  const cap = smoothSubtract(0.012, capShape, earCut, napeCut, temples);
  // locks combed up and back from the forehead, parted on the model's right
  const locks: Shape[] = [];
  for (let i = 0; i < 6; i++) {
    const x = -0.032 + i * 0.013;
    const lift = 0.01 * Math.sin(((i + 0.5) / 6) * Math.PI);
    locks.push(tube([
      [x, 0.072, 0.06],
      [x + 0.004, 0.097 + lift, 0.058],
      [x + 0.008, 0.116 + lift * 0.6, 0.02],
      [x + 0.01, 0.12, -0.04],
    ], 0.011, { radiusEnd: 0.008, smooth: true }));
  }
  const partLine = capsule([-0.036, 0.13, 0.07], [-0.04, 0.135, -0.03], 0.003);
  return smoothSubtract(0.002, smoothUnion(0.012, cap, ...locks), partLine).material(hairMat);
}

// ---------- hands ----------
// One hand built at the wrist (origin), hanging down -Y, palm toward -X, thumb toward +Z.
function hand(): Shape {
  const palm = box([0.03, 0.08, 0.08], 0.013).move(0, -0.048, 0.002);
  // relaxed fingers: each one curls a little toward the palm, more toward the little finger
  const fingers = [
    { z: 0.026, len: 0.066, r: 0.0088, curl: 0.016 },
    { z: 0.008, len: 0.074, r: 0.009, curl: 0.021 },
    { z: -0.01, len: 0.07, r: 0.0087, curl: 0.025 },
    { z: -0.027, len: 0.056, r: 0.008, curl: 0.028 },
  ].map(({ z, len, r, curl }) => {
    const y0 = -0.08;
    return tube([
      [0.0, y0, z],
      [-curl * 0.15, y0 - len * 0.42, z * 0.97],
      [-curl * 0.5, y0 - len * 0.76, z * 0.93],
      [-curl, y0 - len * 0.95, z * 0.9],
    ], r, { radiusEnd: r * 0.82, smooth: true });
  });
  const thumb = tube([
    [-0.006, -0.02, 0.03],
    [-0.013, -0.045, 0.043],
    [-0.017, -0.066, 0.045],
    [-0.018, -0.082, 0.041],
  ], 0.011, { radiusEnd: 0.009, smooth: true });
  const wrist = capsule([0, 0.03, 0], [0, -0.02, 0.002], 0.026).scale([0.78, 1, 1]);
  const nails = union(...[0.026, 0.008, -0.01, -0.027].map((z) => sphere(0.0075).move(0.004, -0.135, z)));
  return smoothUnion(0.008, wrist, palm, thumb, ...fingers).material(skin)
    .paint(box([0.2, 0.2, 0.2]).move(-0.103, -0.1, 0).color("#e2b597"), 0.006) // lighter palm
    .paint(nails.color("#e6b8a2"), 0.002);
}

// ---------- arms ----------
// A relaxed stance: the arms hang a little away from the body with soft elbows, the
// forearms swing slightly forward, and the two sides differ a little.
// Each arm is written for the +X side; the right arm is mirrored across.
const SHOULDER: Vec3 = [0.18, 1.415, -0.015];
const ARMS = {
  left: { elbow: [0.232, 1.136, -0.06] as Vec3, wrist: [0.246, 0.905, 0.06] as Vec3, pitch: -20, roll: 6 },
  right: { elbow: [0.228, 1.13, -0.052] as Vec3, wrist: [0.24, 0.886, 0.035] as Vec3, pitch: -14, roll: 7 },
};
// the right side: a shape built on +X, mirrored to -X (and the +X copy cut away)
const toRight = (s: Shape) => s.mirror("x").slice([1, 0, 0], 0);

function shirt(): Shape {
  const chest = ellipsoid([0.165, 0.17, 0.108]).move(0, 1.29, 0.008);
  const belly = ellipsoid([0.142, 0.23, 0.098]).move(0, 1.08, 0.0);
  const shoulders = capsule([0, 1.435, -0.018], [0.15, 1.395, -0.018], 0.056).mirror("x");
  const back = ellipsoid([0.155, 0.18, 0.09]).move(0, 1.27, -0.02);
  const arm = ({ elbow, wrist }: { elbow: Vec3; wrist: Vec3 }) =>
    smoothUnion(0.02, capsule(SHOULDER, elbow, 0.047, 0.042), capsule(elbow, wrist, 0.042, 0.034));
  const body = smoothUnion(0.04, chest, belly, shoulders, back);
  const sleeves = union(arm(ARMS.left), toRight(arm(ARMS.right)));
  const torso = smoothUnion(0.025, body, sleeves).slice([0, -1, 0], -0.9);

  // cuffs: a slightly wider band at the end of each sleeve, with a button
  const cuffOf = ({ elbow, wrist }: { elbow: Vec3; wrist: Vec3 }) => {
    const start = lerp(elbow, wrist, 0.78);
    return capsule(start, wrist, 0.038, 0.037).material(shirtMat)
      .paint(box([0.3, 0.003, 0.3]).rotate(0, 0, 6).move(0, start[1] + 0.005, 0).material(seamMat));
  };
  const cuff = union(cuffOf(ARMS.left), toRight(cuffOf(ARMS.right)));
  const cuffButtonOf = ({ wrist }: { wrist: Vec3 }) =>
    cylinder(0.005, 0.004, 0.0015).rotate(0, 0, 90).move(wrist[0] + 0.037, wrist[1] + 0.03, wrist[2]);
  const cuffButton = union(cuffButtonOf(ARMS.left), toRight(cuffButtonOf(ARMS.right)));

  // seams: around the armholes, down the sides and sleeves, the placket edges, the cuff edge
  const armholes = box([0.0025, 0.1, 0.2]).rotate(0, 0, -18).move(0.172, 1.4, -0.015).mirror("x");
  const sideSeams = box([0.36, 0.5, 0.0025]).move(0, 1.12, -0.012);
  const placketEdges = box([0.002, 0.6, 0.06]).move(0.015, 1.15, 0.11).mirror("x");
  const shirtBody = torso.material(shirtMat)
    .paint(union(armholes, sideSeams, placketEdges).material(seamMat));

  // collar: a band standing around the neck, open at the front, and two points lying on the chest
  const band = subtract(
    cone(0.068, 0.061, 0.034),
    cone(0.057, 0.05, 0.05),
    box([0.03, 0.1, 0.1]).move(0, 0, 0.07),
  ).rotate(14, 0, 0).move(0, 1.488, -0.022);
  const point = extrude(curve([[0, 0.004], [0.045, -0.004], [0.02, -0.058]], { step: 10 }), 0.005, 0.0015)
    .rotate(-30, 20, 0).move(0.009, 1.472, 0.04);
  const collar = union(band.round(0.002), point.mirror("x")).material(shirtMat)
    .paint(box([0.3, 0.003, 0.3]).rotate(14, 0, 0).move(0, 1.472, -0.022).material(seamMat));

  const buttons = union(
    ...[1.39, 1.3, 1.21, 1.12, 1.03].map((y) =>
      cylinder(0.0062, 0.004, 0.0015).rotate(90, 0, 0).move(0, y, frontZ(y))),
    cuffButton,
  ).material(buttonMat);

  return union(shirtBody, cuff, collar, buttons);
}

function lerp(a: Vec3, b: Vec3, t: number): Vec3 {
  return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
}

// the front of the shirt at height y (for placing buttons on it)
function frontZ(y: number): number {
  const c = (y - 1.29) / 0.17, b = (y - 1.08) / 0.23;
  const zc = Math.abs(c) < 1 ? 0.008 + 0.108 * Math.sqrt(1 - c * c) : 0;
  const zb = Math.abs(b) < 1 ? 0.098 * Math.sqrt(1 - b * b) : 0;
  return Math.max(zc, zb) + 0.0008;
}

// ---------- trousers and belt ----------
// where each ankle is, and how far each foot turns out
const FEET = {
  left: { at: [0.128, 0, 0.05] as Vec3, turn: 18 },
  right: { at: [-0.094, 0, -0.008] as Vec3, turn: 6 },
};

const WAIST = 0.995;
const hipsShape = ellipsoid([0.165, 0.17, 0.115]).move(0, 0.91, -0.005);

function trousers(): Shape {
  // weight on the right leg; the left foot steps a little out and forward
  const leg = union(
    smoothUnion(0.03,                                                   // a soft knee on the free leg
      capsule([0.088, 0.86, 0], [0.104, 0.48, 0.034], 0.077, 0.064),
      capsule([0.104, 0.48, 0.034], [FEET.left.at[0], 0.08, FEET.left.at[2]], 0.064, 0.056)),
    capsule([-0.088, 0.86, 0], [FEET.right.at[0], 0.08, FEET.right.at[2]], 0.077, 0.056),
  );
  const shape = smoothUnion(0.04, intersect(hipsShape, box([1, 1, 1]).move(0, 0.5, 0)), leg)
    .slice([0, 1, 0], WAIST)
    .slice([0, -1, 0], -0.075);
  const seams = union(
    box([0.5, 0.95, 0.003]).move(0, 0.5, 0.0),                       // outer and inner leg seams
    box([0.003, 0.12, 0.05]).move(0.014, 0.9, 0.12),                   // fly
    torus(0.065, 0.0017, 110).rotate(0, 90, 0).rotate(0, 0, -55).move(0.115, 1.0, 0.06).mirror("x"), // pockets
  );
  const hem = box([0.5, 0.003, 0.5]).move(0, 0.09, 0);
  return shape.material(chinoMat).paint(union(seams, hem).material(seamMat));
}

function belt(): Shape {
  const band = intersect(hipsShape.round(0.005), box([0.6, 0.034, 0.6]).move(0, WAIST - 0.02, 0)).material(beltMat);
  const zFront = frontAt(hipsShape, WAIST - 0.02) + 0.005;
  const buckle = subtract(
    box([0.048, 0.04, 0.007], 0.003),
    box([0.034, 0.026, 0.03], 0.002),
  ).move(0, WAIST - 0.02, zFront).material(brass);
  const loops = box([0.012, 0.045, 0.012], 0.002).move(0.095, WAIST - 0.02, 0.085).mirror("x").material(chinoMat);
  return union(band, buckle, loops);
}

// where the front of the hips ellipsoid is at height y
function frontAt(_s: Shape, y: number): number {
  const t = (y - 0.91) / 0.17;
  return -0.005 + 0.115 * Math.sqrt(Math.max(0, 1 - t * t));
}

// ---------- shoes ----------
// a sneaker, ankle at the origin, toe toward +Z
function shoe(): Shape {
  const outline = curve([
    [0.0, -0.075], [0.036, -0.062], [0.043, 0.0], [0.048, 0.11], [0.036, 0.18], [0.004, 0.2],
    [-0.028, 0.185], [-0.038, 0.11], [-0.036, 0.02], [-0.034, -0.062],
  ]);
  const sole = extrude(outline, 0.028, 0.005, "y").move(0, 0.014, 0);
  const instepY = (z: number) => 0.03 + 0.062 * Math.sqrt(Math.max(0, 1 - ((z - 0.055) / 0.1) ** 2));
  const upper = smoothUnion(0.02,
    ellipsoid([0.043, 0.035, 0.07]).move(0.005, 0.028, 0.125),     // toe box
    ellipsoid([0.044, 0.062, 0.1]).move(0.003, 0.03, 0.055),       // instep
    ellipsoid([0.04, 0.07, 0.055]).move(0, 0.055, -0.025),          // heel
  ).slice([0, -1, 0], -0.02);
  const laces = union(
    ...[0.075, 0.095, 0.115, 0.135].map((z) =>
      capsule([-0.014, 0, 0], [0.014, 0, 0], 0.0026).rotate(0, 0, 0).move(0.003, instepY(z) + 0.001, z)),
  );
  const tongue = box([0.032, 0.06, 0.1]).move(0.003, instepY(0.1) + 0.02, 0.1);
  const sideLine = drawing()
    .line([[0.13, 0.03], [0.07, 0.045], [0.0, 0.072]], 0.012, { smooth: true, widthEnd: 0.006 })
    .shape(0.2, "x");
  const heelTab = box([0.2, 0.2, 0.05]).move(0, 0, -0.085);
  return union(
    sole.material(shoeSole).paint(box([0.2, 0.003, 0.4]).move(0, 0.022, 0).material(shoeAccent)),
    upper.material(shoeUpper)
      .paint(union(sideLine, heelTab).material(shoeAccent))
      .paint(tongue.material(shoeSole)),
    laces.material(shoeSole),
  );
}


export default scene(
  group("person",
    object("head", head().move(0, HEAD_Y, 0).rotateAround(NECK, HEAD_TURN)).voxelSize(0.001),
    object("hair", hair().move(0, HEAD_Y, 0).rotateAround(NECK, HEAD_TURN)).voxelSize(0.002),
    object("hands", union(
      hand().rotate(ARMS.left.pitch, 0, ARMS.left.roll).move(ARMS.left.wrist),
      toRight(hand().rotate(ARMS.right.pitch, 0, ARMS.right.roll).move(ARMS.right.wrist)),
    )).voxelSize(0.0015).pieces(2),
    object("shirt", shirt()).voxelSize(0.004),
    object("trousers", trousers()).voxelSize(0.004),
    object("belt", belt()).voxelSize(0.003),
    object("shoes", union(
      shoe().rotate(0, FEET.left.turn, 0).move(FEET.left.at),
      toRight(shoe().rotate(0, FEET.right.turn, 0).move(-FEET.right.at[0], 0, FEET.right.at[2])),
    )).voxelSize(0.0025).pieces(2),
  ),
);
