// Bundles the parts of three.js that `codeto3d view` uses into one minified file,
// crates/cli/assets/three.min.js, which the binary embeds so the viewer works
// offline. Run after changing the three.js version in package.json:
//   npm install && node scripts/vendor-three.mjs
import { execFileSync } from "node:child_process";
import { copyFileSync, readFileSync, writeFileSync } from "node:fs";

const out = "crates/cli/assets";
const version = JSON.parse(readFileSync("node_modules/three/package.json", "utf8")).version;
writeFileSync(
  `${out}/three-entry.js`,
  `export * from "three";
export { OrbitControls } from "three/addons/controls/OrbitControls.js";
export { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
export { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";
`,
);
execFileSync(
  "npx",
  ["--yes", "esbuild@0.25", `${out}/three-entry.js`, "--bundle", "--minify", "--format=esm",
   "--legal-comments=none", `--banner:js=/* three.js r${version.split(".")[1]} (${version}), MIT license: see three-LICENSE */`,
   `--outfile=${out}/three.min.js`],
  { stdio: "inherit" },
);
execFileSync("rm", [`${out}/three-entry.js`]);
copyFileSync("node_modules/three/LICENSE", `${out}/three-LICENSE`);
console.log(`three.js ${version} -> ${out}/three.min.js`);
