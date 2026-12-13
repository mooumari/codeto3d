// A stage curtain gathered on its rod in even folds (cloth `gather`), with a
// gold stripe painted along its hem, and a banner with a name painted on it.
// Both paints are placed on the flat sheet and follow the folds.
import { box, cylinder, material, object, scene, text } from "codeto3d";

const velvet = material({ name: "velvet", color: "#7a1020", roughness: 0.8, pattern: { kind: "fabric", scale: 0.004, bump: 0.5 } });
const gold = material({ name: "gold", color: "#d4a640", roughness: 0.45, metallic: 0.6 });
const cream = material({ name: "cream", color: "#efe6cf", roughness: 0.85 });
const wood = material({ name: "wood", color: "#5a3a22", roughness: 0.6 });
const brass = material({ name: "brass", color: "#b08a3a", metallic: 1, roughness: 0.35 });

const ROD_Y = 2.4;

export default scene(
  object("rod", cylinder(0.02, 3.2).rotate(0, 0, 90).move(0.2, ROD_Y, 0)).material(brass),
  object("curtain")
    .cloth({ size: [2.4, 2.25], at: [-0.75, ROD_Y - 0.035, 0], gather: { width: 1.2, pleats: 7 }, spacing: 0.03 })
    .material(velvet)
    // A stripe along the hem: placed on the flat sheet, 0.12 above its bottom edge.
    .paint(box([2.6, 0.06, 0.04]).move(0, -2.25 + 0.12, 0).material(gold)),
  object("banner")
    .cloth({ size: [0.8, 1.3], at: [1.15, ROD_Y - 0.035, 0], hang: true, pinPoints: [[0.8, ROD_Y - 0.035, 0], [1.5, ROD_Y - 0.035, 0]], spacing: 0.02 })
    .material(velvet)
    .paint(text("JAZZ", { height: 0.16, weight: 0.2, depth: 0.04, align: "center" }).move(0, -0.45, 0).material(cream))
    .paint(box([1, 0.03, 0.04]).move(0, -1.18, 0).material(gold)),
  object("floor", box([4, 0.1, 2]).move(0.2, -0.05, 0.3)).material(wood),
);
