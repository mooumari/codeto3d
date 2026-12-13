// Every primitive and operation in the engine, one per object.
import {
  box, capsule, cone, cylinder, ellipsoid, extrude, intersect, object, revolve, scene, smoothUnion, sphere, subtract,
  torus,
  type Shape,
} from "codeto3d";

const items: Array<[string, Shape]> = [
  ["sphere", sphere(0.4).color("#e8604c")],
  ["box", box([0.7, 0.7, 0.7], 0.08).color("#f2a541")],
  ["cylinder", cylinder(0.35, 0.8, 0.05).color("#f3d35c")],
  ["capsule", capsule([-0.25, -0.3, 0], [0.25, 0.3, 0], 0.18).color("#8bc34a")],
  ["cone", cone(0.4, 0.05, 0.8).color("#3fb6a8")],
  ["torus", torus(0.3, 0.1).rotate(70, 0, 0).color("#4a90d9")],
  ["ellipsoid", ellipsoid([0.45, 0.25, 0.3]).color("#7e6bc9")],
  ["smoothUnion", smoothUnion(0.25, sphere(0.28).move(-0.2, 0, 0), sphere(0.22).move(0.25, 0.1, 0)).color("#e8604c")],
  ["subtract", subtract(box(0.7, 0.05), sphere(0.45)).color("#f2a541")],
  ["intersect", intersect(box(0.65), sphere(0.42)).color("#f3d35c")],
  ["shell+cut", subtract(sphere(0.4).shell(0.04), box([1, 0.5, 1]).move(0, 0.3, 0)).color("#8bc34a")],
  ["twist", box([0.3, 0.8, 0.3]).twist(120).color("#3fb6a8")],
  ["bend", box([0.8, 0.12, 0.25]).bend(90).color("#4a90d9")],
  ["repeat", sphere(0.09).repeat([0.25, 0.25, 0.25], [3, 3, 1]).color("#7e6bc9")],
  ["mirror", capsule([0.1, -0.3, 0], [0.35, 0.3, 0], 0.08).mirror("x").color("#e8604c")],
  ["displace", sphere(0.35).displace(0.04, 8).color("#f2a541")],
  ["taperedCapsule", capsule([-0.25, -0.3, 0], [0.25, 0.3, 0], 0.2, 0.05).color("#3fb6a8")],
  ["torusArc", torus(0.3, 0.08, 240).rotate(70, 0, 0).color("#4a90d9")],
  ["extrude", extrude([[-0.35, -0.3], [0.35, -0.3], [0, 0.35]], 0.2, 0.03).color("#7e6bc9")],
  ["revolve", revolve([[0, -0.35], [0.3, -0.35], [0.12, 0], [0.2, 0.35], [0, 0.35]]).color("#e8604c")],
  ["slice", sphere(0.4).slice([0, 1, 0]).rotate(-30, 0, 0).color("#f2a541")],
  ["radialRepeat", box([0.08, 0.3, 0.12]).move(0.3, 0, 0).radialRepeat(7).color("#f3d35c")],
];

const cols = 4;
export default scene(
  ...items.map(([name, shape], i) => object(name, shape).position((i % cols) * 1.1, -Math.floor(i / cols) * 1.1, 0)),
).settings({ resolution: 144 });
