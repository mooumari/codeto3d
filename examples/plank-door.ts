// A plank door: one oak material, its grain turned per part with
// `.material(oak, { axis })` (no second copy of the material to keep in step).
// Upright planks have the grain up (the material's own axis), the cross
// battens and the diagonal brace along their length.
import { box, material, object, scene, union } from "codeto3d";

const oak = material({ name: "oak", color: "#8a6a48", roughness: 0.7, pattern: { kind: "wood", color2: "#5a4029", scale: 0.02, axis: "y" } });
const iron = material({ name: "iron", color: "#2b2b2e", metallic: 0.8, roughness: 0.6 });

const planks = union(...[0, 1, 2, 3, 4].map((i) => box([0.17, 2.0, 0.04], 0.004).move(-0.36 + i * 0.18, 1.0, 0)));
const battens = union(box([0.86, 0.14, 0.035], 0.004).move(0, 0.4, 0.04), box([0.86, 0.14, 0.035], 0.004).move(0, 1.6, 0.04));
// The brace runs corner to corner: its grain along its own length (x before it is turned).
const brace = box([1.32, 0.12, 0.03], 0.004).rotate(0, 0, 54.5).move(0, 1.0, 0.04);

export default scene(
  object("door").add(
    object("planks", planks).material(oak),
    object("battens", battens).material(oak, { axis: "x" }),
    object("brace", brace.material(oak, { axis: "x" })),
    object("hinges", union(box([0.5, 0.05, 0.01]).move(-0.2, 0.4, 0.062), box([0.5, 0.05, 0.01]).move(-0.2, 1.6, 0.062))).material(iron),
  ),
);
