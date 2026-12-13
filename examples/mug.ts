// A mug with coffee in it. The coffee is a separate object.
import { cylinder, object, scene, smoothSubtract, smoothUnion, torus } from "codeto3d";

const radius = 0.045;
const height = 0.1;
const wall = 0.005;

const outer = cylinder(radius, height, 0.004);
const handle = torus(0.026, 0.0065).rotate(90, 0, 0).scale([0.8, 1, 1]).move(radius, 0, 0);
const cavity = cylinder(radius - wall, height).move(0, wall, 0);

const mug = smoothSubtract(0.002, smoothUnion(0.008, outer, handle), cavity);

const coffee = cylinder(radius - wall - 0.0003, 0.07, 0.001);

export default scene(
  object("mug", mug).material({ color: "#f4efe6", roughness: 0.3 }).add(
    object("coffee", coffee).position(0, -0.006, 0).material({ color: "#4b2e1e", roughness: 0.1 }),
  ),
);
