// Run with `npm test` (builds the TypeScript first).
import { test } from "node:test";
import assert from "node:assert/strict";
import { bone, box, cylinder, drawing, Font, object, piston, scene, skeleton, toIR, union } from "../dist/index.js";


test("one helper called twice writes one def: copies are the same shape", () => {
  const part = () => {
    const spoke = box([0.4, 0.02, 0.02]).move(0.2, 0, 0);
    return union(spoke, spoke.rotate(0, 90, 0), cylinder(0.05, 0.1));
  };
  const ir = toIR(scene(object("a", part()), object("b", part()).position(1, 0, 0)));
  assert.deepEqual(ir.objects[0].shape, ir.objects[1].shape);
  assert.equal(Object.keys(ir.defs ?? {}).length, 1);
});

test("piston parts are made at the origin and placed by the object", () => {
  const [body, rod] = piston("p", { from: ["a", [1, 2, 3]], to: ["b", [1, 2, 4]], radius: 0.05 });
  const ir = toIR(scene(object("frame", box(1)).skeleton(skeleton(bone("a", { head: [0, 0, 0], tail: [0, 1, 0] }, bone("b", { head: [0, 1, 0], tail: [0, 2, 0] })))).add(body, rod)));
  const [b, r] = ir.objects[0].children;
  assert.deepEqual(b.transform.translate, [1, 2, 3]);
  assert.deepEqual(r.transform.translate, [1, 2, 4]);
  assert.notEqual(b.shape.op, "transform", "no move or turn inside the shape");
});

test("paint takes { blend, cover }", () => {
  const s = box(1).paint(box([2, 0.01, 2]).color("#ff0000"), { blend: 0.01, cover: true });
  assert.equal(s.ir.cover, true);
  assert.equal(s.ir.blend, 0.01);
  assert.equal(box(1).paint(box(0.5).color("#ff0000"), 0.02).ir.blend, 0.02);
  assert.throws(() => box(1).paint(box(0.5), { cover: "yes" }), /cover must be true or false/);
});

test("mistakes say what to do instead", () => {
  assert.throws(() => box(1).add(object("o", box(1))), /object "o".*parent\.add\(child\)/);
  assert.throws(() => drawing().rotate(0, 180, 0), /one angle in its own plane.*shape\(depth\)\.rotate/);
  assert.throws(() => Font.prototype.text.call({}, "hi", { depth: 0.01 }), /text\(str, \{ font, height, depth \}\)/);
});
