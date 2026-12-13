// `codeto3d view model.ts`: a small local web server that shows the model in the
// browser (three.js, turn it with the mouse) and builds it again on every save.
// After each build it also runs inspect and check, and the page shows those facts:
// an object list, problems you can click to fly to, and what you clicked on.
//
// Every step runs the CLI in a fresh process: Node keeps imported modules for good,
// so a model (and the files it imports) would never change in this one.
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, statSync, watch } from "node:fs";
import http from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { basename, dirname, extname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { page } from "./view-page.js";

export interface ViewOptions {
  /** First port to try; the next free one is used when it is taken. */
  port?: number;
  /** Open the page in the default browser (default true). */
  open?: boolean;
}

type State =
  | { state: "building"; version: number }
  | { state: "ok"; version: number; ms: number; kb: number }
  | { state: "error"; version: number; message: string };

/** inspect and check answers for one build (null when that step failed). */
interface Facts {
  version: number;
  inspect: unknown;
  check: unknown;
  errors: string[];
  ms: number;
}

/** File types whose change means the model may have changed. */
const CODE = new Set([".ts", ".mts", ".cts", ".js", ".mjs", ".cjs"]);

export async function view(input: string, opts: ViewOptions = {}): Promise<void> {
  const file = resolve(input);
  const dir = dirname(file);
  const tmp = mkdtempSync(join(tmpdir(), "codeto3d-view-"));
  const cli = fileURLToPath(new URL("./cli.js", import.meta.url));
  const three = threeFiles();

  let version = 0; // the last finished build
  let state: State = { state: "building", version: 0 };
  let glb: Buffer | undefined;
  let facts: Facts | undefined;
  let run = 0; // each save starts a new run; older runs stop and are ignored
  let current: ChildProcess | undefined;
  const clients = new Set<http.ServerResponse>();
  // The model frozen in a named pose (build --pose), made when the page asks, per build.
  let poses = new Map<string, Promise<{ glb?: Buffer; error?: string }>>();
  const poseChildren = new Set<ChildProcess>();

  const broadcast = (event: string, data: unknown) => {
    for (const c of clients) c.write(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
  };
  const send = (s: State) => {
    state = s;
    broadcast("build", s);
  };

  /** Runs the CLI; resolves with its exit code and output. */
  const cliRun = (args: string[]) =>
    new Promise<{ code: number | null; out: string; err: string }>((done) => {
      let out = "";
      let err = "";
      // Its own process group off Windows, so stopping it stops the engine too.
      const child = spawn(process.execPath, [cli, ...args], { stdio: ["ignore", "pipe", "pipe"], detached: process.platform !== "win32" });
      current = child;
      child.stdout!.setEncoding("utf8").on("data", (d: string) => (out += d));
      child.stderr!.setEncoding("utf8").on("data", (d: string) => (err += d));
      child.on("error", (e) => (err += e.message));
      child.on("close", (code) => {
        if (current === child) current = undefined;
        done({ code, out, err });
      });
    });

  /** Notes (not the "wrote ..." line) still go to the terminal. */
  const notes = (err: string) => {
    const lines = err.split("\n").filter((l) => l.trim() && !l.startsWith("wrote "));
    if (lines.length) process.stderr.write(lines.join("\n") + "\n");
  };

  const posed = (pose: string) => {
    let p = poses.get(pose);
    if (!p) {
      const out = join(tmp, `pose-${run}-${poses.size}.glb`);
      p = new Promise((done) => {
        let err = "";
        const child = spawn(process.execPath, [cli, "build", file, "-o", out, "--pose", pose], { stdio: ["ignore", "ignore", "pipe"], detached: process.platform !== "win32" });
        poseChildren.add(child);
        child.stderr!.setEncoding("utf8").on("data", (d: string) => (err += d));
        child.on("error", (e) => (err += e.message));
        child.on("close", (code) => {
          poseChildren.delete(child);
          if (code === 0 && existsSync(out)) {
            const glb = readFileSync(out);
            rmSync(out, { force: true });
            done({ glb });
          } else done({ error: err.trim() || `the pose build stopped (exit ${code ?? "signal"})` });
        });
      });
      poses.set(pose, p);
    }
    return p;
  };

  const pipeline = async () => {
    const id = ++run;
    if (current) stopTree(current);
    current = undefined;
    for (const c of poseChildren) stopTree(c);
    poses = new Map();
    send({ state: "building", version });

    const t0 = performance.now();
    const glbPath = join(tmp, `model-${id}.glb`);
    const b = await cliRun(["build", file, "-o", glbPath]);
    if (id !== run) return rmSync(glbPath, { force: true });
    const ms = Math.round(performance.now() - t0);
    if (b.code !== 0 || !existsSync(glbPath)) {
      const message = b.err.trim() || `the build stopped (exit ${b.code ?? "signal"})`;
      console.error(`build failed:\n${message}`);
      send({ state: "error", version, message });
      return;
    }
    glb = readFileSync(glbPath);
    rmSync(glbPath, { force: true });
    version++;
    notes(b.err);
    console.error(`built in ${(ms / 1000).toFixed(1)}s (${(glb.length / 1024).toFixed(0)} KB)`);
    send({ state: "ok", version, ms, kb: Math.round(glb.length / 1024) });

    // The facts come after the picture: on a big model they take a while.
    const t1 = performance.now();
    const errors: string[] = [];
    const parse = (what: string, r: { code: number | null; out: string; err: string }) => {
      if (r.code === 0) {
        try {
          return JSON.parse(r.out) as unknown;
        } catch {
          /* fall through */
        }
      }
      errors.push(`${what} failed: ${r.err.trim() || `exit ${r.code ?? "signal"}`}`);
      return null;
    };
    const i = await cliRun(["inspect", file]);
    if (id !== run) return;
    const c = await cliRun(["check", file, "--json"]);
    if (id !== run) return;
    facts = { version, inspect: parse("inspect", i), check: parse("check", c), errors, ms: Math.round(performance.now() - t1) };
    for (const e of errors) console.error(e);
    broadcast("facts", { version: facts.version });
  };

  const server = http.createServer((req, res) => {
    const url = new URL(req.url ?? "/", "http://x");
    const path = decodeURIComponent(url.pathname);
    if (path === "/") {
      res.writeHead(200, { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" });
      res.end(page(basename(file), three.importMap));
    } else if (path === "/model.glb") {
      if (!glb) return notFound(res);
      res.writeHead(200, { "content-type": "model/gltf-binary", "cache-control": "no-store" });
      res.end(glb);
    } else if (path === "/pose.glb") {
      const pose = url.searchParams.get("pose") ?? "";
      if (!glb || !pose) return notFound(res);
      void posed(pose).then((r) => {
        if (r.glb) {
          res.writeHead(200, { "content-type": "model/gltf-binary", "cache-control": "no-store" });
          res.end(r.glb);
        } else {
          res.writeHead(500, { "content-type": "text/plain; charset=utf-8" });
          res.end(r.error);
        }
      });
    } else if (path === "/facts.json") {
      if (!facts) return notFound(res);
      res.writeHead(200, { "content-type": "application/json", "cache-control": "no-store" });
      res.end(JSON.stringify(facts));
    } else if (path === "/events") {
      res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-store", connection: "keep-alive" });
      res.write(`event: build\ndata: ${JSON.stringify(state)}\n\n`);
      if (facts) res.write(`event: facts\ndata: ${JSON.stringify({ version: facts.version })}\n\n`);
      clients.add(res);
      req.on("close", () => clients.delete(res));
    } else if (path.startsWith("/three/") && three.dir) {
      // Only files inside the three package, nothing else on the disk.
      const f = resolve(three.dir, "." + path.slice("/three".length));
      if (!f.startsWith(three.dir + sep) || !existsSync(f) || !statSync(f).isFile()) return notFound(res);
      res.writeHead(200, { "content-type": "text/javascript; charset=utf-8", "cache-control": "max-age=3600" });
      res.end(readFileSync(f));
    } else notFound(res);
  });

  const port = await listen(server, opts.port ?? 5180);
  const address = `http://localhost:${port}/`;
  console.error(`viewing ${relative(process.cwd(), file) || file} at ${address}`);
  console.error("saving the file (or a file next to it) builds it again; press Ctrl+C to stop");

  // Watch the model's folder: a model may import its own helper files.
  let timer: NodeJS.Timeout | undefined;
  const changed = (name: string | null) => {
    if (name) {
      const parts = name.split(/[\\/]/);
      if (parts.includes("node_modules") || parts.some((p) => p.startsWith("."))) return;
      if (!CODE.has(extname(name)) && resolve(dir, name) !== file) return;
    }
    // Editors often write a file in several steps: wait until they are done.
    clearTimeout(timer);
    timer = setTimeout(() => void pipeline(), 150);
  };
  try {
    watch(dir, { recursive: true }, (_e, name) => changed(name));
  } catch {
    watch(dir, (_e, name) => changed(name));
  }

  const stop = () => {
    if (current) stopTree(current);
    for (const c of poseChildren) stopTree(c);
    rmSync(tmp, { recursive: true, force: true });
    process.exit(0);
  };
  process.on("SIGINT", stop);
  process.on("SIGTERM", stop);

  void pipeline();
  if (opts.open !== false) openBrowser(address);
}

/** Stops a CLI run and the engine process it started. */
function stopTree(child: ChildProcess) {
  if (child.pid === undefined || child.exitCode !== null) return;
  try {
    if (process.platform === "win32") spawnSync("taskkill", ["/pid", String(child.pid), "/T", "/F"], { stdio: "ignore" });
    else process.kill(-child.pid, "SIGKILL");
  } catch {
    child.kill("SIGKILL");
  }
}

function notFound(res: http.ServerResponse) {
  res.writeHead(404, { "content-type": "text/plain" });
  res.end("not found");
}

/** Listens on the first free port from `port` on. */
function listen(server: http.Server, port: number): Promise<number> {
  return new Promise((ok, fail) => {
    const tryPort = (p: number) => {
      server.once("error", (e: NodeJS.ErrnoException) => {
        if (e.code === "EADDRINUSE" && p < port + 50) tryPort(p + 1);
        else fail(e);
      });
      server.listen(p, "127.0.0.1", () => ok(p));
    };
    tryPort(port);
  });
}

/**
 * Where the page gets three.js: the copy installed next to codeto3d when there is
 * one (works offline), otherwise a CDN.
 */
function threeFiles(): { dir?: string; importMap: string } {
  try {
    const req = createRequire(import.meta.url);
    const dir = resolve(dirname(req.resolve("three")), "..");
    if (existsSync(join(dir, "build/three.module.js")) && existsSync(join(dir, "examples/jsm/controls/OrbitControls.js")))
      return { dir, importMap: JSON.stringify({ imports: { three: "/three/build/three.module.js", "three/addons/": "/three/examples/jsm/" } }) };
  } catch {
    /* not installed */
  }
  const cdn = "https://cdn.jsdelivr.net/npm/three@0.187.0";
  return { importMap: JSON.stringify({ imports: { three: `${cdn}/build/three.module.js`, "three/addons/": `${cdn}/examples/jsm/` } }) };
}

function openBrowser(url: string) {
  const [cmd, args] =
    process.platform === "win32" ? ["cmd", ["/c", "start", "", url]] : process.platform === "darwin" ? ["open", [url]] : ["xdg-open", [url]];
  try {
    spawn(cmd, args as string[], { stdio: "ignore", detached: true }).on("error", () => {}).unref();
  } catch {
    /* the address is printed anyway */
  }
}
