**Early preview.** The API and the file format can still change between 0.x releases.

codeto3d builds 3D models from code: shapes are math (signed distance fields) combined
with booleans and smooth blends, and the engine turns them into meshes and exports glTF
(`.glb`). It is made for AI agents first, and for people too.

This release is one program, `codeto3d`, with a TypeScript runtime built in. No Node, no npm.

```sh
curl -fsSL https://raw.githubusercontent.com/mooumari/codeto3d/master/install.sh | sh
codeto3d docs           # the cheatsheet: start here (agents too)
codeto3d init           # editor types and a starter model in this folder
codeto3d render model.ts
codeto3d view model.ts  # live 3D view in the browser, rebuilds on save
```

Windows (PowerShell): `irm https://raw.githubusercontent.com/mooumari/codeto3d/master/install.ps1 | iex`, or download the `.zip` below and put `codeto3d.exe` on your PATH.

**Known limits**

- Model files can import `"codeto3d"` and your own files, not npm packages.
- A model's own loops over hundreds of thousands of steps run several times slower than in Node (the built-in JS engine is an interpreter).
- Details thinner than about one voxel can break into pieces (`inspect` reports pieces).
- macOS binaries are not signed: if macOS blocks the downloaded binary, run
  `xattr -d com.apple.quarantine ~/.local/bin/codeto3d` (the install script's `curl` download is not blocked).
