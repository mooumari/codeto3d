//! `codeto3d init [folder]`: sets a folder up for writing models. Editors learn
//! the library's types from .codeto3d/*.d.ts (made here from the library compiled
//! into this program, so they always match it), found through tsconfig.json.

use std::path::Path;

const TSCONFIG: &str = r#"{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "Bundler",
    "lib": ["ES2023", "DOM"],
    "types": [],
    "strict": true,
    "noEmit": true,
    "allowImportingTsExtensions": true,
    "skipLibCheck": true,
    "paths": { "codeto3d": ["./.codeto3d/index.d.ts"] }
  }
}
"#;

const MODEL: &str = r##"import { cylinder, material, object, scene, smoothSubtract, smoothUnion, torus } from "codeto3d";

// Meters, +Y up, the front faces +Z. Run: codeto3d render model.ts (or codeto3d view model.ts)
const glaze = material({ name: "glaze", color: "#f4efe6", roughness: 0.3 });
const outer = cylinder(0.045, 0.1, 0.004);
const handle = torus(0.026, 0.0065).rotate(90, 0, 0).move(0.045, 0, 0);
const cavity = cylinder(0.04, 0.1).move(0, 0.005, 0);

export default scene(
  object("mug", smoothSubtract(0.002, smoothUnion(0.008, outer, handle), cavity))
    .material(glaze)
    .position(0, 0.05, 0), // stand it on the floor (y = 0)
);
"##;

/// The .d.ts of one library file (TypeScript), from its explicit types.
fn declarations(name: &str, src: &str) -> Result<String, String> {
    use oxc::allocator::Allocator;
    use oxc::codegen::Codegen;
    use oxc::isolated_declarations::{IsolatedDeclarations, IsolatedDeclarationsOptions};
    use oxc::parser::Parser;
    use oxc::span::SourceType;

    let alloc = Allocator::default();
    let parsed = Parser::new(&alloc, src, SourceType::ts()).parse();
    if let Some(d) = parsed.diagnostics.iter().next() {
        return Err(format!("{name}: {}", d.message));
    }
    let ret = IsolatedDeclarations::new(&alloc, IsolatedDeclarationsOptions { strip_internal: false }).build(&parsed.program);
    Ok(Codegen::new().build(&ret.program).code)
}

pub fn init(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir.join(".codeto3d")).map_err(|e| format!("could not make {}: {e}", dir.display()))?;
    let write = |rel: &str, text: &str| {
        let p = dir.join(rel);
        std::fs::write(&p, text).map_err(|e| format!("could not write {}: {e}", p.display()))
    };
    for f in ["index", "font"] {
        let src = crate::js::library_source(&format!("{f}.ts")).ok_or("the library is missing from this build")?;
        write(&format!(".codeto3d/{f}.d.ts"), &declarations(f, src)?)?;
    }
    write(".codeto3d/README.md", "Made by `codeto3d init`: the types of the codeto3d library, for your editor.\nRun `codeto3d init` again after updating codeto3d.\n")?;
    eprintln!("wrote .codeto3d/ (the library's types, for your editor)");
    if dir.join("tsconfig.json").exists() {
        eprintln!(
            "tsconfig.json is already there, so it was left as it is. For the types, add to its compilerOptions:\n  \"paths\": {{ \"codeto3d\": [\"./.codeto3d/index.d.ts\"] }},\n  \"allowImportingTsExtensions\": true, \"noEmit\": true"
        );
    } else {
        write("tsconfig.json", TSCONFIG)?;
        eprintln!("wrote tsconfig.json");
    }
    let has_model = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .any(|e| e.path().extension().is_some_and(|x| x == "ts" || x == "js"));
    if !has_model {
        write("model.ts", MODEL)?;
        eprintln!("wrote model.ts (a mug to start from)");
    }
    let at = if dir == Path::new(".") { String::new() } else { format!("{}/", dir.display()) };
    eprintln!("next: codeto3d render {at}model.ts (a picture), codeto3d view {at}model.ts (in the browser), codeto3d docs (the cheatsheet)");
    Ok(())
}
