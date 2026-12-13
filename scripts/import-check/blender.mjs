// Imports a rigged model's .glb into Blender (headless), poses it, and checks the
// deformed meshes against codeto3d's frozen-pose export. Each bone's movement comes
// from three.js (checked against the engine by three.mjs), so Blender's own bone
// orientation on import does not matter. Like three.mjs, it runs once with the
// model's bone orientation and once with orient "bone" forced on every skeleton.
//
//   node scripts/import-check/blender.mjs examples/rigged.ts
// Finds Blender on PATH or in the default Windows/macOS install folders; set
// BLENDER=/path/to/blender to choose one.
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { applyPose, loadGlb, modelIR, poseNames, skeletons } from "./lib.mjs";
import { buildGlb } from "codeto3d/node";

function findBlender() {
  if (process.env.BLENDER) return process.env.BLENDER;
  const dirs = ["C:/Program Files/Blender Foundation"];
  for (const d of dirs) {
    if (!existsSync(d)) continue;
    const versions = readdirSync(d).sort().reverse();
    for (const v of versions) if (existsSync(join(d, v, "blender.exe"))) return join(d, v, "blender.exe");
  }
  if (existsSync("/Applications/Blender.app/Contents/MacOS/Blender")) return "/Applications/Blender.app/Contents/MacOS/Blender";
  return "blender";
}

const file = process.argv[2];
if (!file) {
  console.error("usage: node scripts/import-check/blender.mjs <model.ts>");
  process.exit(2);
}
const baseIR = await modelIR(file);
const blender = findBlender();
const script = join(dirname(fileURLToPath(import.meta.url)), "blender_check.py");
let status = 0;
for (const orient of ["as written", "bone"]) {
  const ir = structuredClone(baseIR);
  if (orient === "bone") for (const sk of skeletons(ir.objects)) sk.orient = "bone";
  const dir = mkdtempSync(join(tmpdir(), "codeto3d-blender-"));
  try {
    const rigged = buildGlb(ir);
    writeFileSync(join(dir, "rigged.glb"), rigged);
    const poses = {};
    for (const pose of poseNames(ir)) {
      writeFileSync(join(dir, `${pose}.glb`), buildGlb(ir, { pose }));
      const scene = await loadGlb(rigged);
      applyPose(scene, ir, pose);
      // Deformation of each bone in world space: boneWorld * inverse bind matrix.
      const bones = {};
      scene.traverse((o) => {
        if (!o.isSkinnedMesh) return;
        o.skeleton.bones.forEach((b, i) => {
          bones[b.name] = b.matrixWorld.clone().multiply(o.skeleton.boneInverses[i]).toArray();
        });
      });
      poses[pose] = bones;
    }
    writeFileSync(join(dir, "poses.json"), JSON.stringify(poses));

    const r = spawnSync(blender, ["--background", "--factory-startup", "--python-exit-code", "1", "--python", script, "--", dir], {
      encoding: "utf8",
    });
    if (r.error) throw new Error(`could not run Blender: ${r.error.message} (set BLENDER=/path/to/blender)`);
    const lines = (r.stdout + r.stderr).split(/\r?\n/).filter((l) => /^(ok|FAIL)\b|import check|Error|Traceback/.test(l));
    console.log(`orient ${orient}:\n` + lines.map((l) => "  " + l).join("\n"));
    if (r.status !== 0) status = 1;
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
process.exit(status);
