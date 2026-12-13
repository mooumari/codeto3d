// Run with `npm test` (builds the TypeScript first).
import { test } from "node:test";
import assert from "node:assert/strict";
import { bone, capsule, object, piston, scene, skeleton, toIR, union } from "../dist/index.js";

const legShape = union(capsule([0, 2, 0], [0, 1, 0], 0.12).name("thigh"), capsule([0, 1, 0], [0, 0.15, 0], 0.1).name("shin"));
const rig = skeleton(bone("thigh", { head: [0, 2, 0], tail: [0, 1, 0], parts: ["thigh"] }, bone("shin", { head: [0, 1, 0], tail: [0, 0, 0], parts: ["shin"] }))).pose("kneel", {
  shin: { rotate: [90, 0, 0] },
});

test("a scene's pose is written to its settings, and must be a pose some skeleton has", () => {
  const leg = object("leg", legShape).skeleton(rig);
  assert.equal(toIR(scene(leg).pose("kneel")).settings.pose, "kneel");
  assert.equal(toIR(scene(leg).settings({ pose: "kneel", voxelSize: 0.02 })).settings.pose, "kneel");
  assert.throws(() => scene(leg).pose("sit"), /no skeleton has a pose "sit" \(poses: kneel\)/);
  assert.throws(() => scene(object("box", legShape)).pose("kneel"), /no skeleton in the scene has poses/);
});

test("piston makes two halves aimed at each other's bone", () => {
  const [body, rod] = piston("knee", { from: ["thigh", [0, 1.6, 0.2]], to: ["shin", [0, 0.5, 0.2]], radius: 0.04 });
  const ir = toIR(scene(object("leg", legShape).skeleton(rig).add(body, rod)));
  const [b, r] = ir.objects[0].children;
  assert.equal(b.name, "knee_body");
  assert.equal(b.attach, "thigh");
  assert.deepEqual(b.aim, { pivot: [0, 1.6, 0.2], bone: "shin", at: [0, 0.5, 0.2] });
  assert.equal(r.attach, "shin");
  assert.deepEqual(r.aim, { pivot: [0, 0.5, 0.2], bone: "thigh", at: [0, 1.6, 0.2] });
  assert.throws(() => piston("p", { from: ["thigh", [0, 1, 0]], to: ["shin", [0, 1, 0]] }), /from and to are the same point/);
  assert.throws(() => object("x", legShape).attach("thigh", { pivot: [0, 1, 0], aim: ["shin"] }), /aim must be \[bone, \[x, y, z\]\]/);
});

test("chainBlend and rope end bones are written and checked", () => {
  assert.equal(rig.chainBlend(0.5).toIR().chainBlend, 0.5);
  assert.throws(() => rig.chainBlend(2), /share must be from 0 to 1/);
  const hose = object("hose").rope({ from: [0, 0.4, 1], to: [0, 0.4, -0.3], toBone: "shin", length: 2.4, radius: 0.02 });
  const ir = toIR(scene(object("leg", legShape).skeleton(rig).add(hose)).pose("kneel"));
  assert.equal(ir.objects[0].children[0].rope.toBone, "shin");
  assert.equal(ir.objects[0].children[0].rope.fromBone, undefined);
});
