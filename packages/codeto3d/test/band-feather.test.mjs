// Run with `npm test` (builds the TypeScript first).
// band (a shell over a range of angles), paint's feather, and meshShape's look options.
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { buildGlb, inspect } from "../dist/node.js";
import { band, box, material, meshShape, object, scene, sphere, toIR } from "../dist/index.js";

test("band writes its options and checks them", () => {
  const lid = band(sphere(0.012), { axis: [1, 0, 0], from: -170, to: [[-0.01, -30], [0.01, -20]], thickness: 0.0016, gap: 0.0003, round: 0.0008 });
  const ir = toIR(scene(object("lid", lid)));
  assert.deepEqual(ir.objects[0].shape, {
    op: "band", child: { op: "sphere", radius: 0.012 }, axis: [1, 0, 0],
    from: -170, to: [[-0.01, -30], [0.01, -20]], thickness: 0.0016, gap: 0.0003, round: 0.0008,
  });
  assert.throws(() => band(sphere(1), { axis: [1, 0, 0], from: 0, to: 10, thickness: 0 }), /thickness/);
  assert.throws(() => band(sphere(1), { axis: [1, 0, 0], from: 0, to: [[0, 1, 2]], thickness: 0.1 }), /to\[0\]/);
  assert.throws(() => band(sphere(1), { axis: [1, 0, 0], from: 0, to: 10, thickness: 0.1, span: [1, 0] }), /span/);
  assert.throws(() => band(sphere(1), { axis: [1, 0, 0], from: 0, to: 10, thickness: 0.1, size: 2 }), /size/);
});

test("the engine makes a band", () => {
  const lid = band(sphere(0.05), { axis: [1, 0, 0], from: -120, to: -20, thickness: 0.005, round: 0.002 });
  const report = inspect(scene(object("lid", lid).voxelSize(0.001)).settings({ ground: false }));
  const o = report.objects[0];
  assert.equal(o.pieces, 1);
  assert.ok(o.volume > 0, JSON.stringify(o));
});

test("paint takes a feather, not with blend or a picture", () => {
  const red = material({ name: "red", color: "#e01010" });
  const s = sphere(0.3).paint(box(1, 2, 2).move(0.5, 0, 0).material(red), { feather: 0.05 });
  const ir = toIR(scene(object("ball", s)));
  assert.equal(ir.objects[0].shape.op, "paint");
  assert.equal(ir.objects[0].shape.feather, 0.05);
  assert.equal(ir.objects[0].shape.blend, undefined);
  assert.throws(() => sphere(1).paint(box(1, 1, 1), { feather: 0.05, blend: 0.01 }), /not both/);
  assert.throws(() => sphere(1).paint(box(1, 1, 1), { feather: -1 }), /feather/);
  // The engine bakes it.
  const glb = buildGlb(scene(object("ball", s).voxelSize(0.02)));
  assert.ok(glb.length > 1000);
});

test("meshShape takes lookBlend, lookOff and lookOffFade", () => {
  const dir = mkdtempSync(join(tmpdir(), "c3d-look-"));
  try {
    const file = join(dir, "ball.glb");
    writeFileSync(file, buildGlb(scene(object("ball", sphere(0.5)).voxelSize(0.05))));
    const m = meshShape(file, { lookBlend: 0.004, lookOff: sphere(0.2).move(0, 0.5, 0), lookOffFade: 0.01 });
    const ir = toIR(scene(object("one", m)));
    const node = ir.objects[0].shape;
    assert.equal(node.lookBlend, 0.004);
    assert.equal(node.lookOffFade, 0.01);
    assert.equal(node.lookOff.op, "transform");
    assert.throws(() => meshShape(file, { lookBlend: -1 }), /lookBlend/);
    assert.throws(() => meshShape(file, { lookOff: 3 }), /lookOff/);
    const report = inspect(scene(object("one", m).voxelSize(0.05)));
    assert.equal(report.objects[0].pieces, 1);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
