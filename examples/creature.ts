// A small creature. The engine only knows primitives and operations;
// "limb" and "eye" below are ordinary functions written in the model file.
import {
  capsule, cone, cylinder, ellipsoid, group, material, object, scene, smoothSubtract, smoothUnion, sphere, union,
  type Shape, type Vec3,
} from "codeto3d";

// Materials are values: define once, use anywhere. They export as glTF materials.
const skin = material({ name: "skin", color: "#6cc070", roughness: 0.7 });
const glossy = material({ name: "eye", roughness: 0.1 });
const felt = material({ name: "felt", color: "#33334d", roughness: 0.9 });
const ribbon = material({ name: "ribbon", color: "#d64545", roughness: 0.4 });

/** A tapered limb: a capsule that blends into the body. */
function limb(from: Vec3, to: Vec3, radius: number): Shape {
  return capsule(from, to, radius);
}

/** White eyeball with a dark pupil looking forward (+Z). */
function eye(size: number): Shape {
  return union(
    sphere(size).color("#ffffff"),
    sphere(size * 0.5).move(0, 0, size * 0.62).color("#1d1d29").name("pupil"),
  ).material(glossy);
}

// Names label parts: `inspect` lists each named part with its bounds.
const torso = ellipsoid([0.32, 0.36, 0.28]).move(0, 0.45, 0).name("torso");
const head = sphere(0.26).move(0, 0.92, 0).name("head");
const belly = ellipsoid([0.2, 0.22, 0.08]).move(0, 0.42, 0.22).color("#f2e6c4").name("belly");
const legs = smoothUnion(
  0.05,
  limb([0.15, 0.3, 0], [0.17, 0.08, 0.02], 0.09),
  ellipsoid([0.1, 0.06, 0.14]).move(0.17, 0.05, 0.05),
).mirror("x").name("legs");
const arms = limb([0.26, 0.6, 0], [0.42, 0.4, 0.08], 0.06).mirror("x").name("arms");
const ears = cone(0.075, 0.0, 0.2).rotate(0, 0, -25).move(0.17, 1.14, 0).mirror("x").name("ears");
const mouth = capsule([-0.06, 0.85, 0.25], [0.06, 0.85, 0.25], 0.018);

const body = smoothSubtract(
  0.015,
  smoothUnion(0.12, torso, head, legs, arms, ears, belly),
  mouth,
);

const hat = union(
  cylinder(0.22, 0.02, 0.008),
  cylinder(0.14, 0.16, 0.01).move(0, 0.08, 0),
  cylinder(0.143, 0.03).move(0, 0.025, 0).material(ribbon).name("ribbon"),
);

// The same shape value used twice is written once in the IR and referenced.
const eyeball = eye(0.065);

export default scene(
  group(
    "creature",
    object("body", body).material(skin),
    object("eye_l", eyeball).position(0.09, 0.97, 0.215),
    object("eye_r", eyeball).position(-0.09, 0.97, 0.215),
    object("hat", hat).position(0.02, 1.15, 0).rotation(0, 0, -8).material(felt),
  ),
);
