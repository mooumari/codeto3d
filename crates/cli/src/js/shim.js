// The few Node and web APIs the codeto3d library uses, for the embedded
// JavaScript engine (QuickJS), on top of host functions from mod.rs.
// Files under /__codeto3d__/ are the library's own, compiled into the binary.
const H = globalThis.__host;
delete globalThis.__host;

const norm = (p) => {
  const abs = p.startsWith("/");
  const out = [];
  for (const s of p.split("/")) {
    if (!s || s === ".") continue;
    if (s === "..") {
      if (out.length && out[out.length - 1] !== "..") out.pop();
      else if (!abs) out.push("..");
    } else out.push(s);
  }
  return (abs ? "/" : "") + out.join("/") || (abs ? "/" : ".");
};
// Windows paths are used with "/" inside (C:/x/y): the engine reads either.
const slash = (p) => String(p).replace(/\\/g, "/");
const isAbs = (p) => p.startsWith("/") || /^[A-Za-z]:\//.test(p);
const normAny = (p) => {
  const m = /^([A-Za-z]:)(\/.*)?$/.exec(p);
  return m ? m[1] + norm(m[2] || "/") : norm(p);
};
const path = {
  sep: "/",
  isAbsolute: (p) => isAbs(slash(p)),
  resolve: (...ps) => {
    let r = "";
    for (let i = ps.length - 1; i >= 0 && !isAbs(r); i--) {
      const p = slash(ps[i]);
      if (p) r = r ? p + "/" + r : p;
    }
    if (!isAbs(r)) r = H.cwd() + (r ? "/" + r : "");
    return normAny(r);
  },
  dirname: (p) => {
    p = slash(p);
    const i = p.lastIndexOf("/");
    return i < 0 ? "." : i === 0 ? "/" : /^[A-Za-z]:$/.test(p.slice(0, i)) ? p.slice(0, i + 1) : p.slice(0, i);
  },
  basename: (p, ext) => {
    p = slash(p);
    let b = p.slice(p.lastIndexOf("/") + 1);
    if (ext && b.endsWith(ext)) b = b.slice(0, -ext.length);
    return b;
  },
  join: (...ps) => normAny(ps.map(slash).join("/")),
  extname: (p) => {
    const b = path.basename(p);
    const i = b.lastIndexOf(".");
    return i <= 0 ? "" : b.slice(i);
  },
  relative: (from, to) => {
    const a = path.resolve(from).split("/").filter(Boolean);
    const b = path.resolve(to).split("/").filter(Boolean);
    let i = 0;
    while (i < a.length && i < b.length && a[i] === b[i]) i++;
    return [...a.slice(i).map(() => ".."), ...b.slice(i)].join("/");
  },
};

// Enough of URL for file: addresses and resolving one address against another.
class URLSearchParams {
  constructor(q = "") {
    this._p = [];
    for (const kv of String(q).replace(/^\?/, "").split("&")) {
      if (!kv) continue;
      const i = kv.indexOf("=");
      const dec = (s) => decodeURIComponent(s.replace(/\+/g, " "));
      this._p.push(i < 0 ? [dec(kv), ""] : [dec(kv.slice(0, i)), dec(kv.slice(i + 1))]);
    }
  }
  get(k) {
    const e = this._p.find(([n]) => n === k);
    return e ? e[1] : null;
  }
  has(k) {
    return this._p.some(([n]) => n === k);
  }
  toString() {
    return this._p.map(([k, v]) => encodeURIComponent(k) + "=" + encodeURIComponent(v)).join("&");
  }
}
class URL {
  constructor(u, base) {
    u = String(u instanceof URL ? u.href : u);
    const m = /^([a-zA-Z][a-zA-Z0-9+.-]*):(.*)$/.exec(u);
    if (m) {
      this._set(m[1].toLowerCase(), m[2]);
      return;
    }
    if (base === undefined) throw new TypeError(`Invalid URL: ${u}`);
    const b = new URL(base);
    let rest = u;
    let hash = "";
    let search = "";
    const h = rest.indexOf("#");
    if (h >= 0) [rest, hash] = [rest.slice(0, h), rest.slice(h)];
    const q = rest.indexOf("?");
    if (q >= 0) [rest, search] = [rest.slice(0, q), rest.slice(q)];
    let p;
    if (rest.startsWith("//")) return this._set(b.protocol.slice(0, -1), u);
    if (rest.startsWith("/")) p = rest;
    else if (rest === "") p = b.pathname;
    else p = b.pathname.slice(0, b.pathname.lastIndexOf("/") + 1) + rest;
    const trail = /(^|\/)\.{0,2}$/.test(rest) && rest !== "";
    let n = norm(p);
    if (trail && !n.endsWith("/")) n += "/";
    this._set(b.protocol.slice(0, -1), "//" + b.host + n + (search || (rest === "" ? b.search : "")) + hash);
  }
  _set(scheme, rest) {
    this.protocol = scheme + ":";
    this.hash = "";
    this.search = "";
    const h = rest.indexOf("#");
    if (h >= 0) [rest, this.hash] = [rest.slice(0, h), rest.slice(h)];
    const q = rest.indexOf("?");
    if (q >= 0) [rest, this.search] = [rest.slice(0, q), rest.slice(q)];
    if (rest.startsWith("//")) {
      const s = rest.indexOf("/", 2);
      this.host = s < 0 ? rest.slice(2) : rest.slice(2, s);
      this.pathname = s < 0 ? "/" : rest.slice(s);
    } else {
      this.host = "";
      this.pathname = rest;
    }
    this.hostname = this.host.replace(/:\d+$/, "");
    this.searchParams = new URLSearchParams(this.search);
  }
  get href() {
    return this.protocol + (this.host || this.protocol === "file:" ? "//" + this.host : "") + this.pathname + this.search + this.hash;
  }
  get origin() {
    return this.protocol + "//" + this.host;
  }
  toString() {
    return this.href;
  }
  toJSON() {
    return this.href;
  }
}
globalThis.URL = URL;
globalThis.URLSearchParams = URLSearchParams;

const url = {
  fileURLToPath: (u) => {
    const x = typeof u === "string" ? new URL(u) : u;
    if (x.protocol !== "file:") throw new TypeError("The URL must be of scheme file");
    const p = decodeURIComponent(x.pathname);
    return /^\/[A-Za-z]:\//.test(p) ? p.slice(1) : p;
  },
  pathToFileURL: (p) => {
    const a = path.resolve(p);
    return new URL("file://" + (a.startsWith("/") ? "" : "/") + encodeURI(a));
  },
};

const notFound = (p, op) => {
  const e = new Error(`ENOENT: no such file or directory, ${op} '${p}'`);
  e.code = "ENOENT";
  return e;
};
const fs = {
  existsSync: (p) => !!H.kind(slash(p)),
  statSync: (p) => {
    const k = H.kind(slash(p));
    if (!k) throw notFound(p, "stat");
    return { isDirectory: () => k === "dir", isFile: () => k === "file" };
  },
  readFileSync: (p, enc) => {
    p = slash(p);
    if (!H.kind(p)) throw notFound(p, "open");
    const e = typeof enc === "string" ? enc : enc?.encoding;
    if (e === "utf8" || e === "utf-8") return H.readText(p);
    return new Uint8Array(H.readBytes(p));
  },
  readdirSync: (p, opts) => {
    const list = H.readDir(slash(p)); // [name, kind] pairs, sorted by name
    if (opts?.withFileTypes) return list.map(([name, k]) => ({ name, isDirectory: () => k === "dir", isFile: () => k === "file" }));
    return list.map(([name]) => name);
  },
};

const builtins = { fs, path, url };
for (const k of Object.keys(builtins)) builtins["node:" + k] = builtins[k];
globalThis.process = {
  env: H.env(),
  platform: H.platform(),
  argv: [],
  versions: {},
  cwd: () => H.cwd(),
  getBuiltinModule: (n) => builtins[n],
};
const show = (a) => (typeof a === "string" ? a : a instanceof Error ? String(a.stack || a) : (() => {
  try {
    return JSON.stringify(a);
  } catch {
    return String(a);
  }
})() ?? String(a));
// console.log goes to stderr: stdout carries the command's own output (ir, check).
const log = (...a) => H.print(a.map(show).join(" "));
globalThis.console = { log, info: log, warn: log, error: log, debug: log };

// Math from Rust (ports of fdlibm, the classic C math library), so every
// computer gives the same bits: QuickJS would use the system's own sin, cos
// and pow, which differ in the last bit between macOS, Linux and Windows.
// (`a ** b` is turned into Math.pow when the code is loaded, for the same reason.)
{
  const M = H.math;
  for (const k of Object.keys(M)) {
    const f = M[k];
    Object.defineProperty(Math, k, {
      value: f.length === 2 ? function (a, b) { return f(+a, +b); } : function (a) { return f(+a); },
      writable: true,
      configurable: true,
    });
  }
  // As V8 computes it (scaled, with compensated sums), so the result does not
  // depend on the order of rounding in a plain sum of squares.
  Math.hypot = function hypot(...xs) {
    let max = 0;
    let nan = false;
    const abs = xs.map((x) => {
      const v = Math.abs(+x);
      if (v !== v) nan = true;
      else if (v > max) max = v;
      return v;
    });
    if (max === Infinity) return Infinity;
    if (nan) return NaN;
    if (max === 0) return 0;
    let sum = 0;
    let comp = 0;
    for (const v of abs) {
      const n = v / max;
      const s = n * n - comp;
      const p = sum + s;
      comp = p - sum - s;
      sum = p;
    }
    return Math.sqrt(sum) * max;
  };
}
