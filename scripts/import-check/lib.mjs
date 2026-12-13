// Shared helpers for the import checks: load a model's IR, load a .glb in
// three.js, and apply a codeto3d pose to three.js bones.
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import * as THREE from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { toIR } from "codeto3d";

export { THREE };

/** The scene IR of a model file (.ts or .js). */
export async function modelIR(file) {
  const mod = await import(pathToFileURL(resolve(file)).href);
  return toIR(mod.default ?? mod.scene);
}

/** Parses .glb bytes into a three.js scene. */
export function loadGlb(bytes) {
  const buf = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return new Promise((ok, fail) => new GLTFLoader().parse(buf, "", (g) => ok(g.scene), fail));
}

/** Every skeleton in a list of IR objects (depth first). */
export function skeletons(objs, out = []) {
  for (const o of objs) {
    if (o.skeleton) out.push(o.skeleton);
    skeletons(o.children ?? [], out);
  }
  return out;
}

/** Names of all poses in the IR. */
export function poseNames(ir) {
  return [...new Set(skeletons(ir.objects).flatMap((sk) => Object.keys(sk.poses ?? {})))];
}

/**
 * Applies a named codeto3d pose to a loaded scene, written independently of the
 * engine: in each bone's own frame, translate, then rotate around X, Y, Z.
 */
export function applyPose(scene, ir, pose) {
  const posed = {};
  for (const sk of skeletons(ir.objects)) Object.assign(posed, sk.poses?.[pose] ?? {});
  const rest = new Map();
  scene.traverse((o) => {
    if (o.isBone) rest.set(o, { p: o.position.clone(), q: o.quaternion.clone() });
  });
  for (const [bone, { p, q }] of rest) {
    const bp = posed[bone.name];
    if (!bp) continue;
    const [x, y, z] = (bp.rotate ?? [0, 0, 0]).map(THREE.MathUtils.degToRad);
    // Rz * Ry * Rx, as in the engine (around X first).
    const r = new THREE.Quaternion().setFromEuler(new THREE.Euler(x, y, z, "ZYX"));
    const t = new THREE.Vector3(...(bp.translate ?? [0, 0, 0])).applyQuaternion(q);
    bone.position.copy(p).add(t);
    bone.quaternion.copy(q).multiply(r);
  }
  scene.updateMatrixWorld(true);
}
