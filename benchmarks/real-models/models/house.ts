// Architecture: a small cottage. Tests big flat walls with recessed windows and a door,
// a pitched roof with overhang, glass, a stone chimney and a base. Building scale (meters).
import { box, extrude, material, object, scene, subtract, union } from "codeto3d";

const plaster = material({
  name: "plaster",
  color: "#efe7d6",
  roughness: 0.9,
  pattern: { kind: "grain", scale: 0.02, bump: 0.5 },
});
const roofTiles = material({
  name: "roof",
  color: "#9c3b2a",
  roughness: 0.75,
  pattern: { kind: "grain", scale: 0.05, bump: 0.6, color2: "#7d2d20" },
});
const stone = material({
  name: "stone",
  color: "#8d8a83",
  roughness: 0.85,
  pattern: { kind: "stone", scale: 0.06 },
});
const trim = material({ name: "trim", color: "#f7f7f2", roughness: 0.4 });
const doorWood = material({
  name: "door",
  color: "#2e5a43",
  roughness: 0.5,
  pattern: { kind: "wood", axis: "y", color2: "#22432f", scale: 0.01, bump: 0.4 },
});
const glass = material({ name: "glass", color: "#9fc3d6", roughness: 0.03, opacity: 0.35 });

const W = 6; // along x
const L = 5; // along z
const wallH = 3;
const fz = L / 2;

// Openings: [x, y, width, height] on the front, and side windows.
const frontWindows = [
  [-1.7, 1.55, 1.0, 1.15],
  [1.7, 1.55, 1.0, 1.15],
];
const door = [0, 1.05, 1.0, 2.1];

const recess = (w: number, h: number, depth = 0.3) => box([w, h, depth]);
let walls = box([W, wallH, L]).move(0, wallH / 2 + 0.3, 0);
for (const [x, y, w, h] of frontWindows) walls = subtract(walls, recess(w, h).move(x, y + 0.3, fz));
walls = subtract(walls, recess(door[2], door[3]).move(door[0], door[1] + 0.3, fz));
for (const side of [-1, 1]) walls = subtract(walls, recess(1.0, 1.15, 0.3).rotate(0, 90, 0).move((side * W) / 2, 1.85, 0));

const frame = (w: number, h: number) =>
  union(
    subtract(box([w + 0.16, h + 0.16, 0.1]), box([w, h, 0.3])),
    box([0.06, h, 0.06]),
    box([w, 0.06, 0.06]),
    box([w + 0.3, 0.06, 0.2]).move(0, -h / 2 - 0.08, 0.06), // sill
  );

const frames = [];
const panes = [];
for (const [x, y, w, h] of frontWindows) {
  frames.push(frame(w, h).move(x, y + 0.3, fz - 0.02));
  panes.push(box([w, h, 0.02]).move(x, y + 0.3, fz - 0.12));
}
for (const side of [-1, 1]) {
  frames.push(frame(1.0, 1.15).rotate(0, 90, 0).move((side * W) / 2 - side * 0.02, 1.85, 0));
  panes.push(box([0.02, 1.15, 1.0]).move((side * W) / 2 - side * 0.12, 1.85, 0));
}
const doorFrame = subtract(box([door[2] + 0.18, door[3] + 0.09, 0.1]), box([door[2], door[3] + 0.3, 0.3]).move(0, -0.15, 0))
  .move(0, door[1] + 0.3 + 0.045, fz - 0.02);
const doorLeaf = union(
  box([door[2] - 0.02, door[3] - 0.01, 0.06]),
  box([0.06, 0.06, 0.04]).move(0.38, 0, 0.04), // handle
).move(door[0], door[1] + 0.3, fz - 0.1); // set back in its opening, in front of the wall behind

// Roof: a triangle seen from the side, run along x, with overhangs.
const roofH = 2.0;
const roof = extrude(
  [
    [-(L / 2 + 0.45), 0],
    [L / 2 + 0.45, 0],
    [0, roofH + 0.3],
  ],
  W + 0.5,
  0,
  "x",
).move(0, wallH + 0.3 - 0.15, 0);
const gable = extrude(
  [
    [-L / 2, 0],
    [L / 2, 0],
    [0, roofH * (L / 2) / (L / 2 + 0.45)],
  ],
  W,
  0,
  "x",
).move(0, wallH + 0.3 - 0.01, 0);

const chimney = union(box([0.6, 2.2, 0.6]).move(1.6, wallH + 1.6, -0.8), box([0.7, 0.1, 0.7]).move(1.6, wallH + 2.7, -0.8));
const plinth = box([W + 0.2, 0.32, L + 0.2], 0.02).move(0, 0.16, 0);
const step = box([1.4, 0.16, 0.5], 0.01).move(0, 0.08, fz + 0.35);

export default scene(
  object("house", union(walls, gable)).material(plaster).voxelSize(0.02).add(
    object("roof", roof).material(roofTiles).voxelSize(0.02),
    object("chimney", chimney).material(stone).voxelSize(0.02),
    object("base", union(plinth, step)).material(stone).voxelSize(0.02),
    object("frames", union(...frames, doorFrame)).material(trim).voxelSize(0.01).pieces(frames.length + 1),
    object("door", doorLeaf).material(doorWood).voxelSize(0.01),
    object("glass", union(...panes)).material(glass).voxelSize(0.01).pieces(panes.length),
  ),
);
