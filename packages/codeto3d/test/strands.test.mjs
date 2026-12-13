// Run with `npm test` (builds the TypeScript first).
import { test } from "node:test";
import assert from "node:assert/strict";
import { box, material, object, scene, sphere, toIR } from "../dist/index.js";

const hairMat = () => material({ name: "hair", color: "#5a2d1b", roughness: 0.3, hair: { rootColor: "#2e160c", tipColor: "#7c4529", variation: 0.2 } });

test("strands are written with their shapes and material", () => {
  const head = sphere(0.1);
  const ir = toIR(scene(object("hair").strands({
    on: head, where: box(0.2).move(0, 0.1, 0), fade: 0.01, count: 1000,
    guides: [[[0, 0.1, 0], [0, 0.15, 0.02]]],
    clumps: [{ count: 30, tightness: 0.7 }], curl: { radius: 0.002, every: 0.04, flat: true },
    flyaways: { share: 0.01, amount: 0.01 }, material: hairMat(), seed: 2,
  })));
  const st = ir.objects[0].strands;
  assert.equal(st.on.op, "sphere");
  assert.equal(st.where.op, "transform");
  assert.equal(st.count, 1000);
  assert.equal(st.material, "hair");
  assert.deepEqual(ir.materials.hair.hair, { rootColor: "#2e160c", tipColor: "#7c4529", variation: 0.2 });
});

test("bad strand settings are caught", () => {
  const on = sphere(0.1);
  const guides = [[[0, 0.1, 0], [0, 0.15, 0]]];
  assert.throws(() => object("h").strands({ on, count: 0, guides }), /count/);
  assert.throws(() => object("h").strands({ on, count: 10, guides: [] }), /guide/);
  assert.throws(() => object("h").strands({ on, count: 10, guides: [[[0, 0, 0]]] }), /guide/);
  assert.throws(() => object("h").strands({ on, count: 10, guides, clumps: [{ count: 5, tightness: 2 }] }), /tightness/);
  assert.throws(() => material({ name: "x", color: "#000000", hair: { variation: 3 } }), /variation/);
});
