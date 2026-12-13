// Run with `npm test` (builds the TypeScript first).
import { test } from "node:test";
import assert from "node:assert/strict";
import { alongRope, box, material, object, scene, sphere, toIR } from "../dist/index.js";

const oak = () => material({ name: "oak", color: "#8a6a48", pattern: { kind: "wood", scale: 0.01, axis: "y" } });

test("a shape or object can turn its material's grain without a second material", () => {
  const wood = oak();
  const ir = toIR(
    scene(
      object("plank", box([1, 0.1, 0.1]).material(wood, { axis: "x" })),
      object("beam", box([0.1, 1, 0.1])).material(wood, { axis: "x" }),
      object("post", box([0.1, 1, 0.1])).material(wood),
    ),
  );
  assert.deepEqual(Object.keys(ir.materials).sort(), ["oak", "oak_axis-x"]);
  assert.deepEqual(ir.materials["oak_axis-x"].pattern.axis, [1, 0, 0]);
  assert.deepEqual(ir.materials.oak.pattern.axis, [0, 1, 0]);
  // The same change is the same material; no change is the material itself.
  assert.equal(wood.with({ axis: "x" }), wood.with({ axis: [1, 0, 0] }));
  assert.equal(wood.with({ axis: "y" }), wood);
  assert.throws(() => material({ color: "#ffffff" }).with({ axis: "x" }), /no pattern to change/);
  assert.throws(() => wood.with({ kind: "stone" }), /kind of pattern stays/);
});

test("bricks are a pattern kind with their own settings", () => {
  const brick = material({ name: "brick", pattern: { kind: "bricks", size: [0.22, 0.07], mortar: 0.01, offset: 0.5, jitter: 0.3, vary: 0.4, color2: "#cccccc" } });
  const ir = toIR(scene(object("wall", box([2, 1, 0.2])).material(brick)));
  assert.deepEqual(ir.materials.brick.pattern, { kind: "bricks", color2: "#cccccc", size: [0.22, 0.07], mortar: 0.01, offset: 0.5, jitter: 0.3, vary: 0.4 });
  assert.throws(() => material({ pattern: { kind: "bricks", scale: 0.1 } }), /not scale/);
  assert.throws(() => material({ pattern: { kind: "wood", mortar: 0.01 } }), /for kind "bricks" only/);
});

test("a gathered curtain hangs, and paint on cloth is written with its regions", () => {
  const ir = toIR(
    scene(
      object("curtain")
        .cloth({ size: [2, 2], at: [0, 2, 0], gather: { width: 1, pleats: 6 } })
        .paint(box([3, 0.1, 0.04]).move(0, -1.8, 0).color("#ffcc00")),
    ),
  );
  const c = ir.objects[0].cloth;
  assert.deepEqual(c.gather, { width: 1, pleats: 6 });
  assert.equal(c.hang, true);
  assert.equal(c.paint.length, 1);
  assert.equal(c.paint[0].region.op, "color");
  assert.throws(() => object("c").cloth({ size: [1, 1], at: [0, 2, 0], gather: { width: 1.5 } }), /less than the sheet's width/);
  assert.throws(() => object("c").cloth({ size: [1, 1], at: [0, 2, 0], pin: "back", gather: { width: 0.5 } }), /give no pin/);
  assert.throws(() => object("c", sphere(1)).paint(box([1, 1, 1])), /only a cloth object/);
});

test("things hang along a rope evenly", () => {
  const hung = alongRope("line", 3, (i) => object(`fish_${i}`, box([0.05, 0.2, 0.02])), { gap: 0.02 });
  const ir = toIR(scene(object("line").rope({ from: [-1, 2, 0], to: [1, 2, 0], slack: 1.1, radius: 0.005 }), ...hung));
  const steps = ir.objects.slice(1).map((o) => o.place[0].onRope);
  assert.deepEqual(steps, [
    { rope: "line", at: 0.25, gap: 0.02 },
    { rope: "line", at: 0.5, gap: 0.02 },
    { rope: "line", at: 0.75, gap: 0.02 },
  ]);
  assert.throws(() => object("x", sphere(0.1)).onRope("line", 1.5), /at must be from 0/);
});
