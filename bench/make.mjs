// Generates benchmark scenes as IR JSON into bench/out/.
import { mkdirSync, writeFileSync } from "node:fs";
let seed = 1;
const rnd = () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 2 ** 32);
const dir = new URL("./out/", import.meta.url);
mkdirSync(dir, { recursive: true });
const save = (name, scene) => writeFileSync(new URL(`${name}.json`, dir), JSON.stringify(scene));

// 1. Many parts: 400 spheres and boxes blended together.
const parts = [];
for (let i = 0; i < 400; i++) {
  const p = [rnd() * 4 - 2, rnd() * 4 - 2, rnd() * 4 - 2];
  const shape = i % 2 ? { op: "sphere", radius: 0.1 + rnd() * 0.15 } : { op: "box", size: [0.2, 0.2, 0.2], round: 0.03 };
  parts.push({ op: "transform", translate: p, rotate: [rnd() * 90, rnd() * 90, 0], child: shape });
}
save("many", { objects: [{ name: "many", shape: { op: "union", smooth: 0.08, children: parts } }] });

// 2. Strong space distortion: Lipschitz-breaking twist, bend and displacement.
save("distort", {
  objects: [
    { name: "twist", shape: { op: "twist", degreesPerUnit: 400, child: { op: "box", size: [1.2, 2, 0.06] } } },
    { name: "bumpy", transform: { translate: [2, 0, 0] }, shape: { op: "displace", amplitude: 0.25, frequency: 5, child: { op: "sphere", radius: 0.7 } } },
    { name: "bent", transform: { translate: [-2, 0, 0] }, shape: { op: "bend", degreesPerUnit: 150, child: { op: "box", size: [1.6, 0.04, 0.4] } } },
  ],
});
