// Dining corner: a round wooden table with a sage linen tablecloth draped over it (folds
// falling over the edge), two plates and two cups on the cloth, and a chair with a
// towel hung over its back. Tests the cloth: draping a square cloth on a round top,
// a towel over a thin rail, and things standing on the cloth after it has fallen.
import { box, cylinder, material, object, revolve, scene, subtract, torus, union } from "codeto3d";

// ---- Materials -------------------------------------------------------------------
const walnut = (axis: "x" | "y" | "z") =>
  material({
    name: `walnut_${axis}`,
    color: "#8a5a34",
    roughness: 0.45,
    pattern: { kind: "wood", color2: "#55331b", axis, scale: 0.007 },
  });
const woods = { x: walnut("x"), y: walnut("y"), z: walnut("z") };
const linen = material({
  name: "tablecloth",
  color: "#a9b89a",
  roughness: 0.9,
  pattern: { kind: "fabric", color2: "#7f906f", scale: 0.004, bump: 0.6 },
});
const towelCloth = material({
  name: "towel",
  color: "#4f7fa6",
  roughness: 0.95,
  pattern: { kind: "fabric", color2: "#2f5878", scale: 0.006, bump: 0.8 },
});
const porcelain = material({ name: "porcelain", color: "#f7f6f2", roughness: 0.08 });
const blueGlaze = material({ name: "blue_glaze", color: "#2c5d8a", roughness: 0.1 });

// ---- Table: round top on four legs with an apron ring ----------------------------
const topY = 0.75; // top surface height
const topR = 0.45;
const topT = 0.03;
const tableTop = cylinder(topR, topT, 0.006).move(0, topY - topT / 2, 0).material(woods.x);
const apron = subtract(
  cylinder(topR - 0.06, 0.08),
  cylinder(topR - 0.08, 0.1),
)
  .move(0, topY - topT - 0.04, 0)
  .material(woods.y);
const legH = topY - topT;
const leg = cylinder(0.025, legH, 0.004).move(0, legH / 2, 0).material(woods.y);
const legR = topR - 0.07;
const table = union(
  tableTop,
  apron,
  leg.move(legR * 0.7071, 0, legR * 0.7071),
  leg.move(-legR * 0.7071, 0, legR * 0.7071),
  leg.move(legR * 0.7071, 0, -legR * 0.7071),
  leg.move(-legR * 0.7071, 0, -legR * 0.7071),
);

// ---- Chair: seat, four legs, a back with a top rail (the towel hangs on it) -------
const seatY = 0.46;
const cw = 0.42; // seat width (x)
const cd = 0.42; // seat depth (z)
const chairLeg = (h: number) => box([0.036, h, 0.036], 0.003).move(0, h / 2, 0);
const backH = 0.9;
const chairFrame = union(
  chairLeg(seatY).move(cw / 2 - 0.02, 0, cd / 2 - 0.02),
  chairLeg(seatY).move(-cw / 2 + 0.02, 0, cd / 2 - 0.02),
  chairLeg(backH).move(cw / 2 - 0.02, 0, -cd / 2 + 0.02),
  chairLeg(backH).move(-cw / 2 + 0.02, 0, -cd / 2 + 0.02),
).material(woods.y);
const chairSeat = box([cw, 0.03, cd], 0.004).move(0, seatY - 0.015, 0).material(woods.x);
const chairRails = union(
  box([cw - 0.04, 0.06, 0.022], 0.002).move(0, seatY - 0.06, cd / 2 - 0.02),
  box([cw - 0.04, 0.06, 0.022], 0.002).move(0, seatY - 0.06, -cd / 2 + 0.02),
  box([cw - 0.04, 0.07, 0.03], 0.008).move(0, backH - 0.035, -cd / 2 + 0.02), // top rail
  box([cw - 0.04, 0.04, 0.02], 0.003).move(0, 0.66, -cd / 2 + 0.02),
).material(woods.x);
const chairSides = union(
  box([0.022, 0.06, cd - 0.04], 0.002).move(cw / 2 - 0.02, seatY - 0.06, 0),
  box([0.022, 0.06, cd - 0.04], 0.002).move(-cw / 2 + 0.02, seatY - 0.06, 0),
).material(woods.z);
const chair = union(chairFrame, chairSeat, chairRails, chairSides);

// ---- Dishes ----------------------------------------------------------------------
const plate = revolve(
  [
    [0, 0],
    [0.07, 0],
    [0.075, 0.004],
    [0.1, 0.012],
    [0.13, 0.02],
    [0.132, 0.024],
    [0.128, 0.025],
    [0.098, 0.016],
    [0.07, 0.008],
    [0, 0.008],
  ],
);
const cupBody = subtract(
  revolve([
    [0, 0],
    [0.03, 0],
    [0.034, 0.005],
    [0.042, 0.08],
    [0, 0.08],
  ]),
  revolve([
    [0, 0.008],
    [0.03, 0.008],
    [0.037, 0.085],
    [0, 0.085],
  ]),
);
// A loop on the +x side: the arc starts centered on +z, turned to +x, then stood up.
const handle = torus(0.022, 0.005, 260).rotate(0, 90, 0).rotate(90, 0, 0).move(0.052, 0.045, 0);
const cup = union(cupBody, handle);

// ---- Scene -----------------------------------------------------------------------
export default scene(
  object("table", table).voxelSize(0.003),
  object("chair", chair).voxelSize(0.003).position(0.24, 0, -0.98).rotation(0, 20, 0),
  object("tablecloth").cloth({ size: [1.4, 1.4], at: [0, topY + 0.0032, 0], turn: 20, friction: 0.5 }).material(linen),
  object("towel").cloth({ size: [0.35, 0.6], at: [0.175, backH + 0.03, -1.159], turn: 20, friction: 0.7 }).material(towelCloth),
  object("plate1", plate).position(0, 0, 0.2).onTop("tablecloth").material(porcelain),
  object("plate2", plate).position(-0.05, 0, -0.22).onTop("tablecloth").material(porcelain),
  object("cup1", cup).position(0.2, 0, 0.18).rotation(0, -30, 0).onTop("tablecloth").material(blueGlaze),
  object("cup2", cup).position(0.16, 0, -0.18).rotation(0, 40, 0).onTop("tablecloth").material(blueGlaze),
);
