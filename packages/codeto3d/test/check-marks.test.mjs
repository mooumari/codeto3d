// Run with `npm test` (builds the TypeScript first).
import { test } from "node:test";
import assert from "node:assert/strict";
import { box, group, object, scene, toIR } from "../dist/index.js";
import { check, checkSummary } from "../dist/node.js";

const at = (x, y, z, s = 0.2) => box([s, s, s]).move(x, y, z);

test("setInto('*') and layered() go into the scene IR", () => {
  const ir = toIR(
    scene(
      group("armor", object("a", at(0, 0.5, 0)), object("b", at(0.18, 0.5, 0))).layered(),
      object("coral", at(2, 0.55, 0, 0.1)).setInto("*"),
    ).settings({ ground: false }),
  );
  assert.equal(ir.objects[0].layered, true);
  assert.deepEqual(ir.objects[1].setInto, ["*"]);
  assert.equal(ir.settings?.ground, false);
  assert.equal("layered" in ir.objects[1], false);
});

test("ground must be true or false", () => {
  assert.throws(() => scene(object("a", at(0, 0, 0))).settings({ ground: "no" }), /ground must be true or false/);
});

test("check lists layered and set-into-anything overlaps apart", () => {
  const s = scene(
    group("armor", object("a", at(0, 0.5, 0)), object("b", at(0.18, 0.5, 0))).layered(),
    object("rock", at(2, 0.25, 0, 0.5)),
    object("coral", at(2, 0.5, 0, 0.1)).setInto("*"),
    object("crab", at(2.3, 0.1, 0)),
  ).settings({ voxelSize: 0.01 });
  const r = check(s);
  const names = (list) => list.map((o) => `${o.a}+${o.b}`);
  assert.deepEqual(names(r.overlaps), ["rock+crab"]);
  assert.deepEqual(names(r.setInto).sort(), ["armor/a+armor/b", "rock+coral"]);
});

test("a scene without ground has nothing floating or buried", () => {
  const items = [object("deck", box([2, 0.1, 2]).move(0, -1, 0)), object("crate", at(0, 0.5, 0))];
  const withGround = check(scene(...items).settings({ voxelSize: 0.01 }));
  assert.equal(withGround.floating.length, 1);
  assert.equal(withGround.belowGround.length, 1);
  const without = check(scene(...items).settings({ voxelSize: 0.01, ground: false }));
  assert.equal(without.floating.length, 0);
  assert.equal(without.belowGround.length, 0);
});

test("check --only shows the counts and the parts asked for", () => {
  const r = check(scene(object("rock", at(2, 0.25, 0, 0.5)), object("crab", at(2.3, 0.1, 0)), object("crate", at(0, 1, 0))).settings({ voxelSize: 0.01 }));
  const only = checkSummary(r, "floating");
  assert.equal(only[0], r.summary[0]);
  assert.equal(only[1], "floating:");
  assert.match(only[2], /^- crate touches nothing/);
  assert.equal(only.length, 3);
  assert.ok(checkSummary(r, "problems").includes("overlaps:"));
  assert.deepEqual(checkSummary(r, "below").slice(1), ["nothing of that kind (below)"]);
  assert.throws(() => checkSummary(r, "floaty"), /not a part of the report/);
  assert.deepEqual(checkSummary(r), r.summary);
});
