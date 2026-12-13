// Run with `npm test` (builds the TypeScript first).
import { test } from "node:test";
import assert from "node:assert/strict";
import { box, material, object, scene, sphere, toIR } from "../dist/index.js";

test("two materials with the same name and the same settings are one", () => {
  // A helper that makes its material each time it is called.
  const oak = () => material({ name: "oak", roughness: 0.7, color: "#5c3519", pattern: { kind: "wood", color2: "#3a2010", scale: 0.01 } });
  // The same settings written in another order.
  const oak2 = material({ pattern: { scale: 0.01, color2: "#3a2010", kind: "wood" }, color: "#5c3519", name: "oak", roughness: 0.7 });
  const ir = toIR(scene(object("a", box([1, 1, 1]).material(oak())), object("b", sphere(0.5).material(oak())), object("c", sphere(0.2).material(oak2))));
  assert.deepEqual(Object.keys(ir.materials ?? {}), ["oak"]);
});

test("two materials with the same name and different settings are an error", () => {
  const a = material({ name: "oak", color: "#5c3519" });
  const b = material({ name: "oak", color: "#000000" });
  assert.throws(() => toIR(scene(object("a", box([1, 1, 1]).material(a)), object("b", sphere(0.5).material(b)))), /two different materials are named "oak"/);
});

test("scene layers and lights go into the settings, checked", async () => {
  const { everywhere } = await import("../dist/index.js");
  const s = scene(object("a", box([1, 1, 1]))).settings({
    layers: [{ name: "night", color: "#5a4048", blend: "multiply", mask: everywhere() }],
    lights: [{ at: [0, 2, 0], color: "#ff4020", strength: 3, range: 2 }],
  });
  const ir = toIR(s);
  assert.deepEqual(ir.settings.layers, [{ name: "night", color: "#5a4048", blend: "multiply", mask: { kind: "everywhere" } }]);
  assert.deepEqual(ir.settings.lights, [{ at: [0, 2, 0], color: "#ff4020", strength: 3, range: 2 }]);
  assert.throws(() => scene(object("a", box([1, 1, 1]))).settings({ lights: [{ at: [0, 1, 0], range: 0 }] }), /range/);
  assert.throws(() => scene(object("a", box([1, 1, 1]))).settings({ lights: [{ at: [0, 1, 0], power: 2 }] }), /power/);
});

test("a drawing lying flat reads the right way round from above", async () => {
  const { drawing } = await import("../dist/index.js");
  // The drawing's up (+y) goes toward the back (-z).
  const ir = toIR(scene(object("a", drawing().dot([0, 0.1], 0.02).shape(0.01, "y"))));
  assert.deepEqual(ir.objects[0].shape.rotate, [-90, 0, 0]);
});

test("varnish, sheen, see-through, shine and subsurface settings are checked and kept", () => {
  const skin = material({
    name: "skin", color: "#f2c3a2", roughness: 0.46,
    clearcoat: 0.06, clearcoatRoughness: 0.35, specular: 0.84, specularColor: "#ffffff",
    sheenColor: "#333333", sheenRoughness: 0.5,
    subsurface: 0.38, subsurfaceColor: "#ffa17c", subsurfaceRadius: 0.006,
  });
  const cornea = material({ name: "cornea", color: "#ffffff", roughness: 0, transmission: 1, ior: 1.376, thickness: 0.001, attenuationColor: "#ffeedd", attenuationDistance: 0.05 });
  const ir = toIR(scene(object("a", sphere(0.1).material(skin)), object("b", sphere(0.01).material(cornea))));
  assert.deepEqual(ir.materials.skin, {
    color: "#f2c3a2", roughness: 0.46, clearcoat: 0.06, clearcoatRoughness: 0.35, sheenColor: "#333333", sheenRoughness: 0.5,
    specular: 0.84, specularColor: "#ffffff", subsurface: 0.38, subsurfaceColor: "#ffa17c", subsurfaceRadius: 0.006,
  });
  assert.equal(ir.materials.cornea.transmission, 1);
  assert.equal(ir.materials.cornea.ior, 1.376);
  assert.equal(ir.materials.cornea.attenuationDistance, 0.05);
  assert.throws(() => material({ clearcoat: 2 }), /clearcoat must be between 0 and 1/);
  assert.throws(() => material({ ior: 0.8 }), /ior must be between 1 and 10/);
  assert.throws(() => material({ subsurfaceRadius: 0 }), /subsurfaceRadius/);
  assert.throws(() => material({ thickness: -0.1 }), /thickness/);
  assert.throws(() => material({ sheenColor: "white" }), /sheenColor/);
  assert.throws(() => material({ subsurfaceWeight: 0.3 }), /unknown material option "subsurfaceWeight"/);
});
