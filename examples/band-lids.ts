// Bands: an eyeball with an upper and a lower lid that close over it.
//
// Each lid is a `band`: a thin shell on the ball's surface, only over a range of angles
// around the X axis (the blink axis), with a half-round edge. The lids sit on bones whose
// heads are at the ball's middle, so turning them in a pose slides them over the ball:
// closed, they meet in a line and stay flush with the ball (no dome, no ring).
//
//   npx codeto3d render examples/band-lids.ts --zoom 0,0,0,0.016            # open
//   npx codeto3d render examples/band-lids.ts --zoom 0,0,0,0.016 --pose closed
import { band, bone, cylinder, material, object, scene, skeleton, sphere } from "codeto3d";

const R = 0.012; // the eyeball's radius
const sclera = material({ name: "sclera", color: "#f1ece6", roughness: 0.25 });
const skin = material({ name: "lid_skin", color: "#e0a383", roughness: 0.5, subsurface: 0.3, subsurfaceColor: "#ff8a6a", subsurfaceRadius: 0.002 });

// Iris and pupil painted on the front of the ball (the ball looks along +Z).
const along = (r: number) => cylinder(r, 0.03).rotate(90, 0, 0).move(0, 0, 0.015);
const eyeball = sphere(R).material(sclera)
  .paint(along(0.0058).color("#2d5f7a"), 0.0006)
  .paint(along(0.0046).color("#4a8aa6"), 0.0012)
  .paint(along(0.0024).color("#080808"), 0.0003)
  .name("ball");

// Angles around +X, from forward (+Z), turning as a rotation about X turns: negative is up.
const lid = { axis: [1, 0, 0] as [number, number, number], thickness: 0.0016, gap: 0.0003, round: 0.0008 };
const OPEN_UP = -24;   // the upper lid's edge, open: 24 degrees above forward
const OPEN_DOWN = 32;  // the lower lid's edge, open: 32 degrees below forward
const MEET = 22;       // where the edges meet when closed
const upper = band(sphere(R), { ...lid, from: -175, to: OPEN_UP }).material(skin);
const lower = band(sphere(R), { ...lid, from: OPEN_DOWN, to: 175 }).material(skin);

const rig = skeleton(
  bone("eye", { head: [0, 0, 0], tail: [0, 0, R * 1.5], parts: ["ball"] },
    bone("upper_lid", { head: [0, 0, 0], tail: [0, R * 0.5, R * 1.4] }),
    bone("lower_lid", { head: [0, 0, 0], tail: [0, -R * 0.5, R * 1.4] })),
)
  .pose("closed", { upper_lid: { rotate: [MEET - OPEN_UP, 0, 0] }, lower_lid: { rotate: [MEET - OPEN_DOWN, 0, 0] } })
  .pose("half", { upper_lid: { rotate: [(MEET - OPEN_UP) * 0.5, 0, 0] }, lower_lid: { rotate: [(MEET - OPEN_DOWN) * 0.5, 0, 0] } });

export default scene(
  object("eye", eyeball).voxelSize(0.0002).skeleton(rig)
    .add(object("upper_lid", upper).voxelSize(0.0002).attach("upper_lid"))
    .add(object("lower_lid", lower).voxelSize(0.0002).attach("lower_lid")),
).settings({ ground: false });
