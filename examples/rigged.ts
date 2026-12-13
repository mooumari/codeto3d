// The creature with a skeleton (rigging spike).
// Bones are bound to named parts; skin weights come from the shape tree.
//   codeto3d render examples/rigged.ts --pose wave
import {
  bone, box, capsule, cone, cylinder, ellipsoid, intersect, material, object, scene, skeleton, smoothSubtract,
  smoothUnion, sphere, union,
} from "codeto3d";

const skin = material({ name: "skin", color: "#6cc070", roughness: 0.7 });
const glossy = material({ name: "eye", roughness: 0.1 });
const felt = material({ name: "felt", color: "#33334d", roughness: 0.9 });
const ribbon = material({ name: "ribbon", color: "#d64545", roughness: 0.4 });
const denim = material({ name: "denim", color: "#3b5b8c", roughness: 0.95 });

const torso = ellipsoid([0.32, 0.36, 0.28]).move(0, 0.45, 0).name("torso");
const head = sphere(0.26).move(0, 0.92, 0).name("head");
const belly = ellipsoid([0.2, 0.22, 0.08]).move(0, 0.42, 0.22).color("#f2e6c4").name("belly");
const legs = smoothUnion(
  0.05,
  capsule([0.15, 0.3, 0], [0.17, 0.08, 0.02], 0.09),
  ellipsoid([0.1, 0.06, 0.14]).move(0.17, 0.05, 0.05),
).mirror("x").name("legs");
const arms = capsule([0.26, 0.6, 0], [0.42, 0.4, 0.08], 0.06).mirror("x").name("arms");
const ears = cone(0.075, 0.0, 0.2).rotate(0, 0, -25).move(0.17, 1.14, 0).mirror("x").name("ears");
const mouth = capsule([-0.06, 0.85, 0.25], [0.06, 0.85, 0.25], 0.018);

const body = smoothSubtract(0.015, smoothUnion(0.12, torso, head, legs, arms, ears, belly), mouth);

const eye = union(
  sphere(0.065).color("#ffffff"),
  sphere(0.0325).move(0, 0, 0.04).color("#1d1d29"),
).material(glossy);

const hat = union(
  cylinder(0.22, 0.02, 0.008),
  cylinder(0.14, 0.16, 0.01).move(0, 0.08, 0),
  cylinder(0.143, 0.03).move(0, 0.025, 0).material(ribbon),
);

// Shorts: a thin layer just outside the hips and thighs. With followSkin they bend
// with the creature's bones like the skin under them.
// Hollow first, then cut: the cut opens the waist and legs. (Cutting first and
// hollowing after would seal a hidden inner wall inside the body.)
const shorts = intersect(
  smoothUnion(
    0.12,
    ellipsoid([0.34, 0.38, 0.3]).move(0, 0.45, 0),
    capsule([0.15, 0.3, 0], [0.17, 0.08, 0.02], 0.11).mirror("x"),
  ).shell(0.015),
  box([0.9, 0.2, 0.9]).move(0, 0.27, 0),
);

// The creature faces +Z, so its left side is +X. Pose rotations use the object's
// axes; add .orient("bone") to give each bone its own axes (Y along the bone, as in
// Blender) - then `inspect` shows which way each bone's axes point.
const rig = skeleton(
  bone("hips", { head: [0, 0.35, 0], tail: [0, 0.65, 0], parts: ["torso", "belly"] },
    bone("neck", { head: [0, 0.72, 0], tail: [0, 1.1, 0], parts: ["head", "ears"] }),
    bone("arm_l", { head: [0.26, 0.6, 0], tail: [0.42, 0.4, 0.08], parts: ["arms"] }),
    bone("arm_r", { head: [-0.26, 0.6, 0], tail: [-0.42, 0.4, 0.08], parts: ["arms"] }),
    bone("leg_l", { head: [0.15, 0.3, 0], tail: [0.17, 0.05, 0.05], parts: ["legs"] }),
    bone("leg_r", { head: [-0.15, 0.3, 0], tail: [-0.17, 0.05, 0.05], parts: ["legs"] }),
  ),
)
  .pose("wave", { arm_l: { rotate: [0, 0, 110] }, neck: { rotate: [0, 0, -15] } })
  .pose("walk", { leg_l: { rotate: [35, 0, 0] }, leg_r: { rotate: [-35, 0, 0] }, arm_l: { rotate: [-30, 0, 0] }, arm_r: { rotate: [30, 0, 0] } });

export default scene(
  object("creature", body).material(skin).skeleton(rig).add(
    object("eye_l", eye).position(0.09, 0.97, 0.215).attach("neck"),
    object("eye_r", eye).position(-0.09, 0.97, 0.215).attach("neck"),
    object("shorts", shorts).material(denim).followSkin(),
    object("hat", hat).position(0.02, 1.15, 0).rotation(0, 0, -8).material(felt).attach("neck"),
  ),
);
