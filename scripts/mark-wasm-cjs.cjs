// wasm-pack's nodejs target emits CommonJS; the package itself is ESM.
require("fs").writeFileSync(require("path").join(__dirname, "../packages/codeto3d/wasm/package.json"), '{ "type": "commonjs" }\n');
