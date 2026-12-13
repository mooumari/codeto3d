// Furniture: a wooden dining chair with a fabric seat cushion. Tests wood grain that follows
// each part, many flat parts joined face to face, and a slightly tilted back.
import { box, material, object, scene, union } from "codeto3d";

const oak = (axis: "x" | "y" | "z") =>
  material({
    name: `oak_${axis}`,
    color: "#a8743f",
    roughness: 0.5,
    pattern: { kind: "wood", color2: "#6e4520", axis, scale: 0.006 },
  });
const oaks = { x: oak("x"), y: oak("y"), z: oak("z") };
const wood = (axis: "x" | "y" | "z") => oaks[axis];
const fabric = material({
  name: "fabric",
  color: "#3f5a73",
  roughness: 0.85,
  pattern: { kind: "fabric", scale: 0.003, bump: 0.6 },
});

const seatY = 0.45;
const legW = 0.036;
const hx = 0.2; // legs at +-hx, +-hz
const hz = 0.19;

const frontLeg = box([legW, seatY, legW], 0.003).move(0, seatY / 2, 0).material(wood("y"));
// Straight below the seat, leaning back above it.
const backLeg = union(
  box([legW, seatY + 0.01, legW], 0.003).move(0, (seatY + 0.01) / 2, 0),
  box([legW, 0.46, legW], 0.003).move(0, seatY + 0.23, 0).rotateAround([0, seatY, 0], -6, 0, 0),
).material(wood("y"));

const legs = union(
  frontLeg.move(hx, 0, hz),
  frontLeg.move(-hx, 0, hz),
  backLeg.move(hx, 0, -hz),
  backLeg.move(-hx, 0, -hz),
);

const apronX = box([2 * hx, 0.07, 0.022], 0.002).material(wood("x"));
const apronZ = box([0.022, 0.07, 2 * hz], 0.002).material(wood("z"));
const aprons = union(
  apronX.move(0, seatY - 0.05, hz),
  apronX.move(0, seatY - 0.05, -hz),
  apronZ.move(hx, seatY - 0.05, 0),
  apronZ.move(-hx, seatY - 0.05, 0),
);
const stretcher = box([0.02, 0.025, 2 * hz], 0.002).material(wood("z"));
const seat = box([2 * hx + 0.05, 0.028, 2 * hz + 0.06], 0.004).move(0, seatY - 0.002, 0).material(wood("x"));

// The back: a curved-looking top rail and three slats, tilted with the back legs.
const back = union(
  box([2 * hx, 0.08, 0.026], 0.006).move(0, 0.86, -hz),
  box([2 * hx, 0.035, 0.022], 0.003).move(0, 0.58, -hz),
  box([0.04, 0.26, 0.016], 0.003).move(0, 0.71, -hz),
  box([0.04, 0.26, 0.016], 0.003).move(0.1, 0.71, -hz),
  box([0.04, 0.26, 0.016], 0.003).move(-0.1, 0.71, -hz),
)
  .rotateAround([0, seatY, -hz], -6, 0, 0)
  .material(wood("x"));

const frame = union(legs, aprons, stretcher.move(hx, 0.15, 0), stretcher.move(-hx, 0.15, 0), seat, back);
const cushion = box([2 * hx - 0.02, 0.04, 2 * hz - 0.02], 0.015);

export default scene(
  object("chair", frame).voxelSize(0.002).add(
    object("cushion", cushion).position(0, seatY + 0.032, 0.01).material(fabric),
  ),
);
