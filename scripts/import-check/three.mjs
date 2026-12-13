// Loads a rigged model's .glb in three.js, poses it, and checks that every skinned
// vertex lands where codeto3d's own frozen-pose export (`build --pose`) puts it.
// Runs each pose twice: with the model's bone orientation, and with orient "bone"
// (turned joints) forced on every skeleton.
//
//   node scripts/import-check/three.mjs examples/rigged.ts
import { THREE, applyPose, loadGlb as load, modelIR, poseNames, skeletons } from "./lib.mjs";
import { buildGlb } from "codeto3d/node";

const TOLERANCE = 1e-4; // meters

const file = process.argv[2];
if (!file) {
  console.error("usage: node scripts/import-check/three.mjs <model.ts>");
  process.exit(2);
}
const baseIR = await modelIR(file);

/** World position of every vertex of every mesh, keyed by mesh name. */
function positions(scene) {
  scene.updateMatrixWorld(true);
  const out = new Map();
  scene.traverse((o) => {
    if (!o.isMesh) return;
    const pos = o.geometry.attributes.position;
    const list = [];
    const v = new THREE.Vector3();
    for (let i = 0; i < pos.count; i++) {
      v.fromBufferAttribute(pos, i);
      if (o.isSkinnedMesh) o.applyBoneTransform(i, v);
      list.push(v.clone().applyMatrix4(o.matrixWorld));
    }
    // three.js names a mesh after its node; a skinned mesh's node is "<object>_mesh".
    const name = o.isSkinnedMesh ? o.name.replace(/_mesh(?=$|_\d+$)/, "") : o.name;
    if (out.has(name)) throw new Error(`two meshes named ${name}`);
    out.set(name, list);
  });
  return out;
}

let failed = false;
let checks = 0;
for (const orient of ["as written", "bone"]) {
  const ir = structuredClone(baseIR);
  if (orient === "bone") for (const sk of skeletons(ir.objects)) sk.orient = "bone";
  const poses = poseNames(ir);
  if (poses.length === 0) throw new Error(`${file}: no skeleton poses to check`);
  const rigged = buildGlb(ir);

  for (const pose of [null, ...poses]) {
    const scene = await load(rigged);
    if (pose) applyPose(scene, ir, pose);
    const got = positions(scene);
    // The rest pose is compared with the plain export of the same file (no deformation).
    const want = positions(await load(pose ? buildGlb(ir, { pose }) : rigged));
    let worst = 0;
    for (const [name, list] of want) {
      const g = got.get(name);
      if (!g || g.length !== list.length) throw new Error(`mesh ${name}: missing or different vertex count`);
      list.forEach((w, i) => (worst = Math.max(worst, w.distanceTo(g[i]))));
    }
    checks++;
    const ok = worst <= TOLERANCE;
    failed ||= !ok;
    console.log(`${ok ? "ok  " : "FAIL"} orient ${orient}, pose ${pose ?? "(rest)"}: max vertex error ${worst.toExponential(2)} m`);
  }
}
console.log(failed ? "three.js import check FAILED" : `three.js import check passed (${checks} poses)`);
process.exit(failed ? 1 : 0);
