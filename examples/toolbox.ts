// An old painted toolbox: paint worn off its edges down to the metal, dirt in its creases.
import { box, cylinder, material, object, scene, union } from "codeto3d";

const paint = material({
  color: "#b3261e",
  roughness: 0.45,
  wear: { color: "#8f9296", metallic: 1, roughness: 0.35, width: 0.006, amount: 0.6 },
  dirt: { width: 0.02, amount: 0.8 },
});

const body = union(
  box([0.4, 0.2, 0.2], 0.006),
  box([0.42, 0.03, 0.22], 0.006).move(0, 0.1, 0), // lid
  cylinder(0.012, 0.3).rotate(0, 0, 90).move(0, 0.16, 0), // handle
  box([0.02, 0.06, 0.02], 0.004).move(0.14, 0.13, 0),
  box([0.02, 0.06, 0.02], 0.004).move(-0.14, 0.13, 0),
);

export default scene(object("toolbox", body).material(paint).voxelSize(0.003));
