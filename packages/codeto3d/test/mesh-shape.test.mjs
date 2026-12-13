// Run with `npm test` (builds the TypeScript first).
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { buildGlb, inspect } from "../dist/node.js";
import { meshShape, object, scene, sphere, subtract, toIR } from "../dist/index.js";

// A sphere's .glb, made by the engine itself.
const ballGlb = () => buildGlb(scene(object("ball", sphere(0.5)).voxelSize(0.05)));

test("meshShape writes the file once, by id, with its name", () => {
  const dir = mkdtempSync(join(tmpdir(), "c3d-mesh-"));
  try {
    const file = join(dir, "ball.glb");
    writeFileSync(file, ballGlb());
    const a = meshShape(file);
    const b = meshShape(pathToFileURL(file), { node: "ball", scale: 2, look: false });
    const ir = toIR(scene(object("one", a), object("two", subtract(b, a))));
    assert.deepEqual(Object.keys(ir.meshes), ["mesh0"]);
    assert.equal(ir.meshes.mesh0.name, "ball.glb");
    assert.ok(ir.meshes.mesh0.data.startsWith("Z2xURg")); // "glTF"
    // Used twice: written once under defs.
    assert.deepEqual(ir.objects[0].shape, { op: "ref", def: "shape0" });
    assert.deepEqual(ir.defs.shape0, { op: "meshShape", file: "mesh0" });
    const two = ir.objects[1].shape;
    assert.equal(two.base.op, "transform");
    assert.deepEqual(two.base.child, { op: "meshShape", file: "mesh0", node: "ball", look: false });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("relative paths are read from the model file's folder", () => {
  assert.throws(() => meshShape("no-such-file.glb"), (e) => /no file at .*test[\\/]no-such-file\.glb/.test(e.message) && /model file's folder/.test(e.message));
});

test("meshShape checks its input", () => {
  assert.throws(() => meshShape(new Uint8Array([1, 2, 3, 4])), /not a \.glb file/);
  assert.throws(() => meshShape(ballGlb(), { nod: "x" }), /nod/);
  assert.throws(() => meshShape(ballGlb(), { look: "yes" }), /look must be true or false/);
});

test("the engine (WebAssembly too) makes and reports it", () => {
  const r = inspect(scene(object("again", meshShape(ballGlb())).voxelSize(0.05)));
  assert.equal(r.objects[0].openEdges, 0);
  assert.ok(Math.abs(r.objects[0].volume - (4 / 3) * Math.PI * 0.125) < 0.02, String(r.objects[0].volume));
  assert.equal(r.meshFiles[0].closed, true);
  assert.equal(r.meshFiles[0].file, "the bytes");
});
