/**
 * A small TrueType reader: letter outlines, widths and kerning from a .ttf (or
 * the first font of a .ttc). No rendering, hinting or shaping: each character
 * maps to one glyph, which is what labels, signs and nameplates need.
 */

export type Pt = [number, number];

export interface Glyph {
  /** Closed outlines in font units, already flattened to straight pieces. */
  contours: Pt[][];
  /** How far the pen moves on, in font units. */
  advance: number;
}

export interface FontFile {
  unitsPerEm: number;
  /** Height of capital letters, in font units. */
  capHeight: number;
  ascender: number;
  descender: number;
  lineGap: number;
  /** The glyph number for a character (0 when the font has none). */
  glyphIndex(codePoint: number): number;
  /** The glyph's outlines, flattened so no piece strays more than `tol` font units from the curve. */
  glyph(index: number, tol: number): Glyph;
  /** Extra space between two glyphs (usually negative), in font units. */
  kerning(left: number, right: number): number;
}

class Reader {
  readonly v: DataView;
  constructor(readonly bytes: Uint8Array) {
    this.v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  }
  u8(o: number) {
    return this.v.getUint8(o);
  }
  i8(o: number) {
    return this.v.getInt8(o);
  }
  u16(o: number) {
    return this.v.getUint16(o);
  }
  i16(o: number) {
    return this.v.getInt16(o);
  }
  u32(o: number) {
    return this.v.getUint32(o);
  }
  tag(o: number) {
    return String.fromCharCode(this.u8(o), this.u8(o + 1), this.u8(o + 2), this.u8(o + 3));
  }
}

class Broken extends Error {}

/** Reads a TrueType font. Throws an Error with a plain reason when it can't. */
export function parseFont(bytes: Uint8Array): FontFile {
  try {
    return parse(new Reader(bytes));
  } catch (e) {
    if (e instanceof Broken) throw e;
    if (e instanceof RangeError) throw new Error("the font file is cut short or damaged");
    throw e;
  }
}

function parse(r: Reader): FontFile {
  if (r.bytes.length < 12) throw new Broken("this is not a font file (too short)");
  let base = 0;
  if (r.tag(0) === "ttcf") base = r.u32(12); // a collection: use its first font
  const kind = r.u32(base);
  if (r.tag(base) === "OTTO")
    throw new Broken("this font stores its letters as CFF outlines (most .otf files); only TrueType outlines are read, so use a .ttf version of it");
  if (kind !== 0x00010000 && r.tag(base) !== "true") throw new Broken("this is not a TrueType font file");
  const tables = new Map<string, number>();
  const n = r.u16(base + 4);
  for (let i = 0; i < n; i++) {
    const e = base + 12 + 16 * i;
    tables.set(r.tag(e), r.u32(e + 8));
  }
  const need = (t: string) => {
    const o = tables.get(t);
    if (o === undefined) throw new Broken(`the font has no '${t}' table`);
    return o;
  };
  const head = need("head");
  const unitsPerEm = r.u16(head + 18);
  const longLoca = r.i16(head + 50) === 1;
  const numGlyphs = r.u16(need("maxp") + 4);
  const hhea = need("hhea");
  const ascender = r.i16(hhea + 4);
  const descender = r.i16(hhea + 6);
  const lineGap = r.i16(hhea + 8);
  const numMetrics = r.u16(hhea + 34);
  const hmtx = need("hmtx");
  const loca = need("loca");
  const glyf = tables.get("glyf");
  if (glyf === undefined) throw new Broken("the font has no TrueType outlines ('glyf' table)");
  const glyphAt = (g: number): [number, number] => {
    if (g < 0 || g >= numGlyphs) return [0, 0];
    return longLoca ? [r.u32(loca + 4 * g), r.u32(loca + 4 * g + 4)] : [r.u16(loca + 2 * g) * 2, r.u16(loca + 2 * g + 2) * 2];
  };
  const advance = (g: number) => r.u16(hmtx + 4 * Math.min(g, numMetrics - 1));

  // Capital height: from OS/2 when it says, else measured on "H".
  let capHeight = 0;
  const os2 = tables.get("OS/2");
  if (os2 !== undefined && r.u16(os2) >= 2) capHeight = r.i16(os2 + 88);

  const cmap = readCmap(r, need("cmap"));

  // Raw outlines: points with on-curve flags, per contour.
  type Raw = { x: number; y: number; on: boolean }[][];
  const raw = (g: number, depth: number): Raw => {
    const [a, b] = glyphAt(g);
    if (b <= a || depth > 8) return [];
    const o = glyf + a;
    const nc = r.i16(o);
    if (nc >= 0) {
      const ends: number[] = [];
      for (let i = 0; i < nc; i++) ends.push(r.u16(o + 10 + 2 * i));
      const count = nc ? ends[nc - 1]! + 1 : 0;
      let p = o + 10 + 2 * nc;
      p += 2 + r.u16(p); // instructions
      const flags: number[] = [];
      while (flags.length < count) {
        const f = r.u8(p++);
        flags.push(f);
        if (f & 8) {
          const rep = r.u8(p++);
          for (let k = 0; k < rep; k++) flags.push(f);
        }
      }
      const xs: number[] = [];
      let x = 0;
      for (const f of flags) {
        if (f & 2) {
          const d = r.u8(p++);
          x += f & 16 ? d : -d;
        } else if (!(f & 16)) {
          x += r.i16(p);
          p += 2;
        }
        xs.push(x);
      }
      const ys: number[] = [];
      let y = 0;
      for (const f of flags) {
        if (f & 4) {
          const d = r.u8(p++);
          y += f & 32 ? d : -d;
        } else if (!(f & 32)) {
          y += r.i16(p);
          p += 2;
        }
        ys.push(y);
      }
      const out: Raw = [];
      let start = 0;
      for (const end of ends) {
        const c = [];
        for (let i = start; i <= end; i++) c.push({ x: xs[i]!, y: ys[i]!, on: (flags[i]! & 1) === 1 });
        out.push(c);
        start = end + 1;
      }
      return out;
    }
    // A composite: other glyphs, each moved (and maybe scaled or turned).
    const out: Raw = [];
    let p = o + 10;
    for (;;) {
      const flags = r.u16(p);
      const sub = r.u16(p + 2);
      p += 4;
      let dx: number;
      let dy: number;
      if (flags & 1) {
        dx = r.i16(p);
        dy = r.i16(p + 2);
        p += 4;
      } else {
        dx = r.i8(p);
        dy = r.i8(p + 1);
        p += 2;
      }
      if (!(flags & 2)) dx = dy = 0; // anchored by point numbers: rare, placed unmoved
      let [m00, m01, m10, m11] = [1, 0, 0, 1];
      const f2 = (q: number) => r.i16(q) / 16384;
      if (flags & 8) {
        m00 = m11 = f2(p);
        p += 2;
      } else if (flags & 0x40) {
        m00 = f2(p);
        m11 = f2(p + 2);
        p += 4;
      } else if (flags & 0x80) {
        m00 = f2(p);
        m01 = f2(p + 2);
        m10 = f2(p + 4);
        m11 = f2(p + 6);
        p += 8;
      }
      const flipped = m00 * m11 - m01 * m10 < 0;
      for (const c of raw(sub, depth + 1)) {
        const t = c.map((q) => ({ x: m00 * q.x + m10 * q.y + dx, y: m01 * q.x + m11 * q.y + dy, on: q.on }));
        out.push(flipped ? t.reverse() : t);
      }
      if (!(flags & 0x20)) break;
    }
    return out;
  };

  const font: FontFile = {
    unitsPerEm,
    capHeight,
    ascender,
    descender,
    lineGap,
    glyphIndex: (c) => cmap(c),
    glyph(g, tol) {
      const contours: Pt[][] = [];
      for (const c of raw(g, 0)) {
        const pts = flatten(c, tol);
        if (pts) contours.push(pts);
      }
      return { contours, advance: advance(g) };
    },
    kerning: readKerning(r, tables),
  };
  if (!font.capHeight) {
    const h = font.glyph(font.glyphIndex(72), unitsPerEm / 100);
    font.capHeight = Math.max(0, ...h.contours.flat().map((q) => q[1])) || unitsPerEm * 0.7;
  }
  return font;
}

/** One contour of on- and off-curve points as straight pieces; null when it has no area. */
function flatten(c: { x: number; y: number; on: boolean }[], tol: number): Pt[] | null {
  const n = c.length;
  if (n < 2) return null;
  // Start on a point that lies on the curve (or between two off-curve points).
  let s = c.findIndex((q) => q.on);
  const out: Pt[] = [];
  let start: Pt;
  if (s < 0) {
    start = [(c[0]!.x + c[n - 1]!.x) / 2, (c[0]!.y + c[n - 1]!.y) / 2];
    s = 0;
  } else {
    start = [c[s]!.x, c[s]!.y];
    s += 1;
  }
  out.push(start);
  let cur = start;
  let ctrl: Pt | null = null;
  const quad = (p1: Pt, p2: Pt) => {
    const dd = Math.hypot(cur[0] - 2 * p1[0] + p2[0], cur[1] - 2 * p1[1] + p2[1]);
    const k = Math.max(1, Math.min(64, Math.ceil(Math.sqrt(dd / (8 * tol)))));
    for (let i = 1; i <= k; i++) {
      const t = i / k;
      const u = 1 - t;
      out.push([u * u * cur[0] + 2 * u * t * p1[0] + t * t * p2[0], u * u * cur[1] + 2 * u * t * p1[1] + t * t * p2[1]]);
    }
    cur = p2;
  };
  for (let i = 0; i < n; i++) {
    const q = c[(s + i) % n]!;
    const p: Pt = [q.x, q.y];
    if (q.on) {
      if (ctrl) quad(ctrl, p);
      else {
        out.push(p);
        cur = p;
      }
      ctrl = null;
    } else {
      if (ctrl) quad(ctrl, [(ctrl[0] + p[0]) / 2, (ctrl[1] + p[1]) / 2]);
      ctrl = p;
    }
  }
  if (ctrl) quad(ctrl, start);
  // Drop repeats and the closing copy of the start.
  const pts = out.filter((p, i) => {
    const q = out[(i + 1) % out.length]!;
    return p[0] !== q[0] || p[1] !== q[1];
  });
  if (pts.length < 3) return null;
  let area = 0;
  let size = 0;
  pts.forEach((p, i) => {
    const q = pts[(i + 1) % pts.length]!;
    area += p[0] * q[1] - q[0] * p[1];
    size = Math.max(size, Math.abs(p[0] - pts[0]![0]), Math.abs(p[1] - pts[0]![1]));
  });
  return Math.abs(area) / 2 > 1e-6 * size * size && size > 0 ? pts : null;
}

function readCmap(r: Reader, cmap: number): (c: number) => number {
  const n = r.u16(cmap + 2);
  let best = -1;
  let rank = 0;
  for (let i = 0; i < n; i++) {
    const e = cmap + 4 + 8 * i;
    const [pid, eid] = [r.u16(e), r.u16(e + 2)];
    const sub = cmap + r.u32(e + 4);
    const fmt = r.u16(sub);
    // Full Unicode tables first, then the common 16-bit ones.
    const k = fmt === 12 && (pid === 3 || pid === 0) ? 4 : fmt === 4 && pid === 3 && eid === 1 ? 3 : fmt === 4 && pid === 0 ? 2 : fmt === 4 && pid === 3 && eid === 0 ? 1 : 0;
    if (k > rank) {
      rank = k;
      best = sub;
    }
  }
  if (best < 0) throw new Broken("the font has no Unicode character map");
  const sub = best;
  if (r.u16(sub) === 12) {
    const groups = r.u32(sub + 12);
    return (c) => {
      let [lo, hi] = [0, groups - 1];
      while (lo <= hi) {
        const m = (lo + hi) >> 1;
        const g = sub + 16 + 12 * m;
        if (c < r.u32(g)) hi = m - 1;
        else if (c > r.u32(g + 4)) lo = m + 1;
        else return r.u32(g + 8) + c - r.u32(g);
      }
      return 0;
    };
  }
  const seg2 = r.u16(sub + 6);
  const ends = sub + 14;
  const starts = ends + seg2 + 2;
  const deltas = starts + seg2;
  const ranges = deltas + seg2;
  return (c) => {
    if (c > 0xffff) return 0;
    for (let i = 0; i < seg2; i += 2) {
      if (c > r.u16(ends + i)) continue;
      const start = r.u16(starts + i);
      if (c < start) return 0;
      const delta = r.u16(deltas + i);
      const ro = r.u16(ranges + i);
      if (ro === 0) return (c + delta) & 0xffff;
      const g = r.u16(ranges + i + ro + 2 * (c - start));
      return g === 0 ? 0 : (g + delta) & 0xffff;
    }
    return 0;
  };
}

/** Pair kerning from the GPOS 'kern' feature, or the older 'kern' table. */
function readKerning(r: Reader, tables: Map<string, number>): (a: number, b: number) => number {
  const gpos = tables.get("GPOS");
  const pairs: ((a: number, b: number) => number | undefined)[][] = [];
  if (gpos !== undefined) {
    const features = gpos + r.u16(gpos + 6);
    const lookups = gpos + r.u16(gpos + 8);
    const used = new Set<number>();
    for (let i = 0; i < r.u16(features); i++) {
      const e = features + 2 + 6 * i;
      if (r.tag(e) !== "kern") continue;
      const f = features + r.u16(e + 4);
      for (let k = 0; k < r.u16(f + 2); k++) used.add(r.u16(f + 4 + 2 * k));
    }
    for (const li of [...used].sort((a, b) => a - b)) {
      const l = lookups + r.u16(lookups + 2 + 2 * li);
      let type = r.u16(l);
      const subs: number[] = [];
      for (let k = 0; k < r.u16(l + 4); k++) {
        let s = l + r.u16(l + 6 + 2 * k);
        if (type === 9) {
          if (r.u16(s + 2) !== 2) continue;
          s += r.u32(s + 4);
        } else if (type !== 2) continue;
        subs.push(s);
      }
      if (type === 9) type = 2;
      if (subs.length) pairs.push(subs.map((s) => pairPos(r, s)));
    }
  }
  if (!pairs.length) {
    const kern = tables.get("kern");
    if (kern !== undefined && r.u16(kern) === 0) {
      const map = new Map<number, number>();
      let p = kern + 4;
      for (let t = 0; t < r.u16(kern + 2); t++) {
        const len = r.u16(p + 2);
        const cov = r.u16(p + 4);
        if (cov >> 8 === 0 && (cov & 1) === 1) {
          const np = r.u16(p + 6);
          for (let k = 0; k < np; k++) {
            const e = p + 14 + 6 * k;
            const key = r.u16(e) * 65536 + r.u16(e + 2);
            map.set(key, (map.get(key) ?? 0) + r.i16(e + 4));
          }
        }
        p += len;
      }
      return (a, b) => map.get(a * 65536 + b) ?? 0;
    }
    return () => 0;
  }
  const cache = new Map<number, number>();
  return (a, b) => {
    const key = a * 65536 + b;
    let v = cache.get(key);
    if (v === undefined) {
      v = 0;
      // Each lookup adds; within one, the first subtable that knows the pair wins.
      for (const subs of pairs) {
        for (const s of subs) {
          const x = s(a, b);
          if (x !== undefined) {
            v += x;
            break;
          }
        }
      }
      cache.set(key, v);
    }
    return v;
  };
}

function popcount(x: number) {
  let n = 0;
  for (; x; x &= x - 1) n++;
  return n;
}

function coverage(r: Reader, c: number): (g: number) => number {
  const fmt = r.u16(c);
  const n = r.u16(c + 2);
  if (fmt === 1)
    return (g) => {
      let [lo, hi] = [0, n - 1];
      while (lo <= hi) {
        const m = (lo + hi) >> 1;
        const v = r.u16(c + 4 + 2 * m);
        if (g < v) hi = m - 1;
        else if (g > v) lo = m + 1;
        else return m;
      }
      return -1;
    };
  return (g) => {
    let [lo, hi] = [0, n - 1];
    while (lo <= hi) {
      const m = (lo + hi) >> 1;
      const e = c + 4 + 6 * m;
      if (g < r.u16(e)) hi = m - 1;
      else if (g > r.u16(e + 2)) lo = m + 1;
      else return r.u16(e + 4) + g - r.u16(e);
    }
    return -1;
  };
}

function classDef(r: Reader, c: number): (g: number) => number {
  if (r.u16(c) === 1) {
    const start = r.u16(c + 2);
    const n = r.u16(c + 4);
    return (g) => (g >= start && g < start + n ? r.u16(c + 6 + 2 * (g - start)) : 0);
  }
  const n = r.u16(c + 2);
  return (g) => {
    let [lo, hi] = [0, n - 1];
    while (lo <= hi) {
      const m = (lo + hi) >> 1;
      const e = c + 4 + 6 * m;
      if (g < r.u16(e)) hi = m - 1;
      else if (g > r.u16(e + 2)) lo = m + 1;
      else return r.u16(e + 4);
    }
    return 0;
  };
}

/** A GPOS pair adjustment subtable: the first glyph's x-advance change, or undefined if the pair isn't in it. */
function pairPos(r: Reader, s: number): (a: number, b: number) => number | undefined {
  const fmt = r.u16(s);
  const cov = coverage(r, s + r.u16(s + 2));
  const vf1 = r.u16(s + 4);
  const vf2 = r.u16(s + 6);
  const size1 = 2 * popcount(vf1);
  const size2 = 2 * popcount(vf2);
  const xadv = (o: number) => (vf1 & 4 ? r.i16(o + 2 * popcount(vf1 & 3)) : 0);
  if (fmt === 1) {
    return (a, b) => {
      const i = cov(a);
      if (i < 0) return undefined;
      const set = s + r.u16(s + 10 + 2 * i);
      const rec = 2 + size1 + size2;
      let [lo, hi] = [0, r.u16(set) - 1];
      while (lo <= hi) {
        const m = (lo + hi) >> 1;
        const e = set + 2 + rec * m;
        const g = r.u16(e);
        if (b < g) hi = m - 1;
        else if (b > g) lo = m + 1;
        else return xadv(e + 2);
      }
      return undefined;
    };
  }
  if (fmt !== 2) return () => undefined;
  const cd1 = classDef(r, s + r.u16(s + 8));
  const cd2 = classDef(r, s + r.u16(s + 10));
  const n1 = r.u16(s + 12);
  const n2 = r.u16(s + 14);
  return (a, b) => {
    if (cov(a) < 0) return undefined;
    const c1 = cd1(a);
    const c2 = cd2(b);
    if (c1 >= n1 || c2 >= n2) return undefined;
    return xadv(s + 16 + (c1 * n2 + c2) * (size1 + size2));
  };
}
