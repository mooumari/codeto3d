// An old oil drum: blue paint, rust breaking through on some of its edges and
// rims and running down from the top, grime in the grooves, dust on the lid and
// mud splashed up from the ground. Each look is a material layer with a mask, worked out from the shape,
// so a taller or wider drum gets its rust, dust and mud in the right places.
import { crevices, cylinder, edges, facing, height, material, noise, object, scene, streaks, torus, union } from "codeto3d";

const paint = material({
  color: "#1f4f8f",
  roughness: 0.45,
  layers: [
    // Bare steel where the paint chipped, then rust on some of those chips.
    { name: "chips", color: "#8d9196", metallic: 1, roughness: 0.4, mask: edges({ width: 0.008, amount: 0.6 }) },
    {
      name: "rust",
      color: "#7a3b17",
      roughness: 0.95,
      pattern: { kind: "rust", color2: "#4a2410", scale: 0.02 },
      bump: 0.0004,
      mask: edges({ width: 0.02, amount: 0.7, chips: 0.5 }).and(noise({ scale: 0.08, amount: 0.45 })),
    },
    // Rust washed down the side by rain: drips that fade out below the top.
    { name: "streaks", color: "#7a3b17", roughness: 0.9, mask: streaks({ width: 0.014, length: 0.3 }).and(height(0.35, 0.8)) },
    // Grime darkens what is under it (paint or rust) rather than covering it.
    { name: "grime", color: "#4a4038", roughness: 0.9, blend: "multiply", mask: crevices({ width: 0.02, amount: 0.7 }) },
    { name: "dust", color: "#b8ad98", roughness: 1, opacity: 0.6, mask: facing([0, 1, 0], { angle: 50 }).and(noise({ scale: 0.12, amount: 0.75, softness: 0.9 })) },
    { name: "mud", color: "#4b3a28", roughness: 0.85, mask: height(0.3, 0.0).and(noise({ scale: 0.012, amount: 0.55, softness: 0.4 })) },
  ],
});

const R = 0.29;
const H = 0.88;
const drum = union(
  cylinder(R, H, 0.012).move(0, H / 2, 0),
  // two rolling hoops and the top and bottom rims
  torus(R + 0.004, 0.009).move(0, H * 0.33, 0),
  torus(R + 0.004, 0.009).move(0, H * 0.66, 0),
  torus(R - 0.004, 0.008).move(0, H - 0.006, 0),
  torus(R - 0.004, 0.008).move(0, 0.006, 0),
  // a bung on the lid
  cylinder(0.025, 0.02, 0.003).move(0.17, H + 0.005, 0),
);

export default scene(object("drum", drum).material(paint).voxelSize(0.003));
