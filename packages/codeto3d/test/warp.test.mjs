// Run with `npm test` (builds the TypeScript first).
// warp (soft push and pull), warpPoint and warpVector.
import { test } from "node:test";
import assert from "node:assert/strict";
import { inspect } from "../dist/node.js";
import { object, scene, sphere, toIR, warp, warpPoint, warpVector } from "../dist/index.js";

const brushes = [
  { kind: "move", at: [0.5, 0, 0], radius: 0.3, by: [0.1, 0.02, 0] },
  { kind: "scale", at: [0, 0, 0.5], radius: [0.3, 0.2, 0.25], turn: [0, 0, 30], by: [0.6, 0.8, 0.7] },
  { kind: "swell", at: [0, 0.5, 0], radius: 0.2, by: 0.03 },
];

test("warp writes its brushes and checks them", () => {
  const s = sphere(0.5).warp(brushes).material({ color: "#ff0000" });
  const ir = toIR(scene(object("ball", s)));
  const w = ir.objects[0].shape.child;
  assert.equal(w.op, "warp");
  assert.deepEqual(w.brushes, brushes);
  assert.deepEqual(toIR(scene(object("b", warp(sphere(0.5), brushes)))).objects[0].shape.brushes, brushes);
  assert.throws(() => sphere(1).warp([{ kind: "pinch", at: [0, 0, 0], radius: 1, by: 1 }]), /kind/);
  assert.throws(() => sphere(1).warp([{ kind: "move", at: [0, 0, 0], radius: 1, by: 0.1 }]), /by/);
  assert.throws(() => sphere(1).warp([{ kind: "swell", at: [0, 0, 0], radius: 0, by: 0.1 }]), /radius/);
  assert.throws(() => sphere(1).warp([{ kind: "scale", at: [0, 0, 0], radius: 1, by: [1, 0, 1] }]), /by\[1\]/);
  assert.throws(() => sphere(1).warp([{ kind: "swell", at: [0, 0, 0], radius: 1, by: 0.1, size: 2 }]), /size/);
});

test("warpPoint follows the brushes and warpVector is its stretch", () => {
  // Outside every brush nothing moves; a swell moves no points.
  assert.deepEqual(warpPoint(brushes, [-0.5, 0, 0]), [-0.5, 0, 0]);
  assert.deepEqual(warpPoint(brushes, [0, 0.5, 0]), [0, 0.5, 0]);
  // In the middle of a move brush: the whole move.
  const p = warpPoint(brushes, [0.5, 0, 0]);
  assert.ok(Math.abs(p[0] - 0.6) < 1e-12 && Math.abs(p[1] - 0.02) < 1e-12, String(p));
  // A scale brush's middle stays; a point 10 cm along its turned x axis comes in.
  const c = warpPoint(brushes, [0, 0, 0.5]);
  assert.ok(Math.hypot(c[0], c[1], c[2] - 0.5) < 1e-12, String(c));
  const a = [Math.cos(Math.PI / 6) * 0.1, Math.sin(Math.PI / 6) * 0.1, 0.5];
  const b = warpPoint(brushes, a);
  const k = Math.hypot(b[0], b[1]) / 0.1;
  const s = 0.1 / 0.3, w = 1 - s ** 3 * (10 + s * (6 * s - 15));
  assert.ok(Math.abs(k - (1 - 0.4 * w)) < 1e-9 && Math.abs(Math.atan2(b[1], b[0]) - Math.PI / 6) < 1e-9, `${b} ${k}`);
  // The same from a warped shape (under a material).
  const shape = sphere(0.5).warp(brushes).material({ color: "#ff0000" });
  assert.deepEqual(warpPoint(shape, [0.5, 0, 0]), p);
  assert.throws(() => warpPoint(sphere(0.5).warp(brushes).move(1, 0, 0), [0, 0, 0]), /warped shape/);
  // warpVector matches a finite difference of warpPoint.
  for (const q of [[0.45, 0.05, 0.02], [0.03, -0.04, 0.45], [0.2, 0.1, 0.4]]) {
    for (const v of [[1, 0, 0], [0, 1, 0], [0.3, -0.2, 0.9]]) {
      const e = 1e-6;
      const f = (t) => warpPoint(brushes, [q[0] + v[0] * t, q[1] + v[1] * t, q[2] + v[2] * t]);
      const [hi, lo] = [f(e), f(-e)];
      const fd = [0, 1, 2].map((i) => (hi[i] - lo[i]) / (2 * e));
      const got = warpVector(brushes, q, v);
      assert.ok(Math.hypot(...fd.map((x, i) => x - got[i])) < 1e-5, `${q} ${v}: ${fd} vs ${got}`);
    }
  }
});

test("the engine's warped surface is where warpPoint says", () => {
  // A ball pushed 10 cm along +X at its side: its far end is warpPoint of the old one.
  const b = [{ kind: "move", at: [0.5, 0, 0], radius: 0.3, by: [0.1, 0, 0] }];
  const r = inspect(scene(object("ball", sphere(0.5).warp(b)).voxelSize(0.004)).settings({ ground: false }));
  const o = r.objects[0];
  const far = warpPoint(b, [0.5, 0, 0])[0];
  const max = o.localBounds.max[0];
  assert.ok(Math.abs(max - far) < 0.004, `${JSON.stringify(o).slice(0, 400)} vs ${far}`);
  assert.equal(r.warps[0].object, "ball");
  assert.equal(r.warps[0].folds, false);
});
