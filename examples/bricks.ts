// A brick wall and a round stone tower, both laid with the "bricks" pattern:
// no hand-made mortar lines. The tower's blocks follow it round.
import { box, cylinder, material, object, scene } from "codeto3d";

const brick = material({
  name: "brick",
  color: "#9a4a32",
  roughness: 0.85,
  pattern: { kind: "bricks", size: [0.22, 0.07], mortar: 0.012, color2: "#b8b0a0", vary: 0.35 },
});
const ashlar = material({
  name: "ashlar",
  color: "#a59d8c",
  roughness: 0.9,
  pattern: { kind: "bricks", size: [0.55, 0.3], mortar: 0.02, jitter: 0.6, vary: 0.5, color2: "#6e665a" },
});

export default scene(
  object("wall", box([2.4, 1.2, 0.25]).move(-1.0, 0.6, 0.6)).material(brick),
  object("tower", cylinder(0.8, 3.0).move(1.2, 1.5, -0.4)).material(ashlar),
  object("ground", box([5, 0.05, 3.5]).move(0, -0.025, 0)).material({ color: "#6b7b4a", roughness: 1 }),
);
