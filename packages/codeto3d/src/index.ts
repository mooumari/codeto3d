/**
 * codeto3d: build 3D models from code.
 *
 * Shapes are math (signed distance fields), combined with booleans and smooth
 * blends. Nothing here computes geometry: every call builds a plain data tree
 * (the scene IR), which the engine turns into meshes, previews and glTF files.
 *
 * Conventions:
 * - Units are meters. Y is up. The front of a model faces +Z.
 * - All primitives are centered at the origin. Sizes are full sizes, not half sizes.
 * - Angles are in degrees.
 * - Shapes are immutable: every method returns a new shape.
 */

import { parseFont, type FontFile, type Glyph } from "./font.js";

export type Vec3 = [number, number, number];
export type Vec2 = [number, number];
/** "#rrggbb" or "#rgb" (sRGB). */
export type Color = string;
export type Axes = "x" | "y" | "z" | "xy" | "xz" | "yz" | "xyz";
/** Collision shape kinds (see `SceneObject.collision`). */
export type CollisionKind = "auto" | "box" | "sphere" | "capsule" | "cylinder" | "hull" | "mesh" | "none";
const COLLISION_KINDS: readonly string[] = ["auto", "box", "sphere", "capsule", "cylinder", "hull", "mesh", "none"];

// ---------------------------------------------------------------------------
// IR types (the JSON the engine reads)
// ---------------------------------------------------------------------------

/** Fields every node may carry. */
interface NodeBase {
  /** A label for the part; shown in errors and inspect reports. */
  name?: string;
}

export type NodeIR = NodeBase &
  (
  | { op: "sphere"; radius: number }
  | { op: "box"; size: Vec3; round?: number }
  | { op: "cylinder"; radius: number; height: number; round?: number }
  | { op: "capsule"; from: Vec3; to: Vec3; radius: number; radiusEnd?: number }
  | { op: "cone"; bottomRadius: number; topRadius: number; height: number }
  | { op: "torus"; majorRadius: number; minorRadius: number; arcDegrees?: number }
  | { op: "ellipsoid"; radii: Vec3 }
  | { op: "extrude"; points: Vec2[]; depth: number; round?: number }
  | { op: "revolve"; points: Vec2[] }
  | { op: "sheet"; points: Vec3[]; triangles: [number, number, number][]; thickness: number }
  | { op: "meshShape"; file: string; node?: string; look?: boolean; lookBlend?: number; lookOff?: NodeIR; lookOffFade?: number }
  | { op: "drawing"; lines?: Vec3[][]; fills?: Vec2[][][]; glyphs?: Vec2[][][]; placed?: [number, Affine2][]; depth: number }
  | { op: "sticker"; lines?: Vec3[][]; fills?: Vec2[][][]; glyphs?: Vec2[][][]; placed?: [number, Affine2][]; from: Vec3; toward: Vec3; up?: Vec3; fade?: number }
  | { op: "union"; children: NodeIR[]; smooth?: number }
  | { op: "intersect"; children: NodeIR[]; smooth?: number }
  | { op: "subtract"; base: NodeIR; cuts: NodeIR[]; smooth?: number }
  | { op: "transform"; child: NodeIR; translate?: Vec3; rotate?: Vec3; scale?: Vec3 }
  | { op: "mirror"; child: NodeIR; axes: Axes }
  | { op: "repeat"; child: NodeIR; spacing: Vec3; count: Vec3 }
  | { op: "radialRepeat"; child: NodeIR; count: number }
  | { op: "slice"; child: NodeIR; normal: Vec3; offset?: number }
  | { op: "twist"; child: NodeIR; degreesPerUnit: number }
  | { op: "bend"; child: NodeIR; degreesPerUnit: number }
  | { op: "warp"; child: NodeIR; brushes: WarpBrushIR[] }
  | { op: "onSurface"; child: NodeIR; target: NodeIR; dir?: Vec3 }
  | { op: "dropOnto"; child: NodeIR; target: NodeIR; dir?: Vec3; gap?: number; align?: boolean }
  | { op: "round"; child: NodeIR; radius: number }
  | { op: "shell"; child: NodeIR; thickness: number }
  | { op: "displace"; child: NodeIR; amplitude: number; frequency: number; seed?: number }
  | {
      op: "band"; child: NodeIR; center?: Vec3; axis: Vec3; zero?: Vec3;
      from: number | [number, number][]; to: number | [number, number][];
      thickness: number; gap?: number; round?: number; span?: [number, number];
    }
  | { op: "color"; child: NodeIR; color: Color }
  | { op: "material"; child: NodeIR; material: string }
  | { op: "paint"; child: NodeIR; region: NodeIR; blend?: number; feather?: number; cover?: boolean }
  | {
      op: "picture";
      child: NodeIR;
      views: PictureViewIR[];
      region?: NodeIR;
      material?: string;
      fade?: number;
      opacity?: number;
      roughness?: number;
      metallic?: number;
      /** "world": the views stand in the world (cameras from guides), not in the shape's frame. */
      space?: "world" | "shape";
    }
  | { op: "ref"; def: string }
  );

/** One brush of a `warp` node (see `warp`). */
export interface WarpBrushIR {
  kind: "move" | "scale" | "swell";
  at: Vec3;
  radius: number | Vec3;
  by: number | Vec3;
  turn?: Vec3;
}

/** One picture of a `picture` node and where it is thrown from (see `image`). */
export interface PictureViewIR {
  /** Key in the scene's `images`. */
  image: string;
  from: Vec3;
  toward: Vec3;
  up?: Vec3;
  /** Width in meters (at `toward`'s distance when `perspective`). */
  width: number;
  /** Height in meters (default: from the picture's proportions). */
  height?: number;
  perspective?: boolean;
}

export interface TransformIR {
  translate?: Vec3;
  rotate?: Vec3;
  scale?: Vec3;
}

export interface MaterialIR {
  /** Base color. Without one, colors come from the shapes (`.color()`). */
  color?: Color;
  /** 0 (default) to 1. */
  metallic?: number;
  /** 0 to 1, default 0.6. */
  roughness?: number;
  /**
   * Light the surface gives off, for screens, lamps, lava, eyes that glow. Shown in
   * previews too. It does not light up other objects.
   */
  emissive?: Color;
  /** Multiplies the glow (default 1). Above 1 needs viewers that support it. */
  emissiveStrength?: number;
  /**
   * 1 (default) is solid, 0 invisible: glass, water, ghosts. Exported with alpha
   * blending. Previews show what is behind one layer of it.
   */
  opacity?: number;
  /**
   * A surface pattern: wood grain, brushed metal, woven fabric, stone, rust or
   * fine grain. It mixes the color toward `color2` and adds small bumps. Previews
   * of the exact shape show it; the export carries it in baked textures (turned on
   * automatically when a material has a pattern).
   */
  pattern?: PatternIR;
  /**
   * Worn edges: on edges, corners and rims (where the surface turns sharply
   * outward) the surface is rubbed off in chips, showing `color` (default a
   * lighter shade) and, with `metallic: 1`, bare metal. Baked into textures.
   */
  wear?: WearIR;
  /**
   * Dirt in creases, seams and inside corners: darker and rougher there.
   * Baked into textures.
   */
  dirt?: DirtIR;
  /**
   * Fills stacked on top of the surface (after pattern, wear and dirt), each
   * shown where its mask says: rust on edges, dust on top faces, grime in
   * creases, mud near the ground. Masks follow the live shape, so they move
   * when the model changes. Baked into textures.
   */
  layers?: LayerIR[];
  // The settings below are written into the .glb as material settings (never
  // baked into textures). All are off by default.
  /**
   * A clear varnish on top, 0 to 1: a second, sharper shine over the surface
   * (car paint, lacquered wood, wet lips, a glossy toy). glTF
   * KHR_materials_clearcoat.
   */
  clearcoat?: number;
  /** How blurry the varnish's shine is, 0 (default, sharp) to 1. */
  clearcoatRoughness?: number;
  /**
   * A soft glow toward the outline, as on velvet, knit cloth, felt and hair.
   * Its brightness is the strength: "#333333" is faint, "#ffffff" strong.
   * glTF KHR_materials_sheen.
   */
  sheenColor?: Color;
  /** How wide the sheen spreads, 0 (default, a thin rim) to 1 (soft, wide). */
  sheenRoughness?: number;
  /**
   * How much light passes through, 0 to 1: glass, water, an eye's cornea.
   * Unlike `opacity`, the surface keeps its shine; the light through it takes
   * the material's `color`. glTF KHR_materials_transmission. Use it instead of
   * `opacity`, not with it.
   */
  transmission?: number;
  /** How much the see-through body bends light: 1.5 default (glass), water 1.33, a cornea 1.376. glTF KHR_materials_ior. */
  ior?: number;
  /**
   * How thick the see-through body is, in meters (0, the default: a thin
   * sheet). With `attenuationColor`, thicker parts show deeper color. glTF
   * KHR_materials_volume.
   */
  thickness?: number;
  /** The color light turns after going `attenuationDistance` meters inside (default white: no tint). */
  attenuationColor?: Color;
  /** Meters (default: endless, no tint). */
  attenuationDistance?: number;
  /** How strong the plain (non-metal) shine is, 0 to 1 (default 1): lower for skin and cloth. glTF KHR_materials_specular. */
  specular?: number;
  /** The tint of that shine (default white). */
  specularColor?: Color;
  /**
   * Light that goes under the surface and comes out nearby, 0 to 1: skin,
   * wax, marble, milk, leaves. Shadows turn soft and take
   * `subsurfaceColor` at their edges; thin parts (ears) glow with light
   * behind them. glTF has no extension for it yet: it is written to the
   * material's `extras` (`extras.codeto3d.subsurface`), which Blender keeps;
   * run `scripts/blender/apply-extras.py` after importing to turn it on there.
   */
  subsurface?: number;
  /** The color light turns under the surface (default "#ff7c59": red goes farthest, as in skin). */
  subsurfaceColor?: Color;
  /** How far light travels under the surface, in meters (default 0.005; skin 0.003 to 0.01). */
  subsurfaceRadius?: number;
  /**
   * How strands (`object(...).strands(...)`: hair, fur, grass) with this
   * material look. The material's `color` is the strands' color and its
   * `roughness` how wide their shine spreads along them (0.25 to 0.4 for
   * hair). Written to the material's `extras` (`extras.codeto3d.hair`);
   * `scripts/blender/apply-extras.py` turns it into Blender's Principled Hair.
   */
  hair?: HairIR;
}

/** How strands look (see `MaterialIR.hair`). */
export interface HairIR {
  /** The color at the roots (default the material's color): darker roots read as depth. */
  rootColor?: Color;
  /** The color at the tips (default the material's color): sun-lightened ends. */
  tipColor?: Color;
  /** How much each strand's color differs at random, 0 to 1 (default 0.15). */
  variation?: number;
  /** How rough around the strand, 0 to 1 (default 0.3). */
  radialRoughness?: number;
  /** A shiny coat on top, as on animal fur, 0 to 1 (default 0). */
  coat?: number;
}

/** One material layer: what it changes and where it shows. */
export interface LayerIR {
  /** For `render --layer name` and `inspect` (default "layer1", "layer2", ...). */
  name?: string;
  /** The layer's color (default: keep the color under it). */
  color?: Color;
  metallic?: number;
  roughness?: number;
  /** A pattern inside the layer (rust blotches, grain): one pattern through the scene. */
  pattern?: PatternIR;
  /** 0 to 1 (default 1): how much of the layer shows where its mask is full. */
  opacity?: number;
  /**
   * How high the layer stands, in meters (default 0). Its borders then catch
   * the light like thick paint or a raised stamp; negative sinks it in (an
   * etched line). 0.0002 to 0.001 reads well; the shape does not change.
   */
  bump?: number;
  /** Where it shows (default everywhere): `edges()`, `facing()`, `noise()`, ... */
  mask?: MaskIR;
  /**
   * How its color meets the color under it: "normal" (default) covers it;
   * "multiply" darkens and tints it, keeping what is under it (grime, a stain,
   * dust that dulls red paint instead of turning it pink). With "multiply",
   * white changes nothing.
   */
  blend?: "normal" | "multiply";
  /**
   * On a see-through material (opacity below 1): how solid the surface is
   * where the layer shows, 0 to 1, like the material's opacity. Dirt, frost or
   * paint on glass: `alpha: 0.9` makes the dirty parts nearly solid.
   */
  alpha?: number;
}

export type MaskIR =
  | { kind: "edges"; width?: number; amount?: number; chips?: number; chipSize?: number; seed?: number }
  | { kind: "crevices"; width?: number; amount?: number; seed?: number }
  | { kind: "facing"; direction?: Vec3; angle?: number }
  | { kind: "noise"; scale?: number; amount?: number; softness?: number; seed?: number }
  | { kind: "height"; from: number; to: number; axis?: Vec3 }
  | { kind: "streaks"; width?: number; length?: number; amount?: number; softness?: number; direction?: Vec3; seed?: number; from?: MaskIR }
  | { kind: "exposed"; width?: number; amount?: number }
  | { kind: "within"; shape: ShapeNode; fade?: number }
  | { kind: "everywhere" }
  | { kind: "and"; masks: MaskIR[] }
  | { kind: "or"; masks: MaskIR[] }
  | { kind: "not"; mask: MaskIR };

export interface WearIR {
  /** Color where worn (default: a lighter shade of the surface). */
  color?: Color;
  /** Metalness where worn: 1 for paint over metal. Default: the material's. */
  metallic?: number;
  /** Roughness where worn (default: a little smoother than the material). */
  roughness?: number;
  /** How far from an edge wear reaches, in meters (default 0.003). */
  width?: number;
  /** 0 none, 0.5 (default), 1 heavy. */
  amount?: number;
  /** 1 (default): sharp-edged chips (paint flaking off); 0: a soft rubbed fade (handled wood, polished brass); between: both. */
  chips?: number;
  /** Chip size in meters (default 1.5 times `width`). */
  chipSize?: number;
  seed?: number;
}

export interface DirtIR {
  /** Dirt color (default "#3b342b", a dark gray-brown). */
  color?: Color;
  /** Roughness of the dirt (default 0.9). */
  roughness?: number;
  /** How far from a crease the dirt reaches, in meters (default 0.01). */
  width?: number;
  /** 0 none, 0.5 (default), 1 heavy. */
  amount?: number;
  seed?: number;
}

export interface PatternIR {
  kind: "wood" | "brushed" | "spun" | "fabric" | "stone" | "rust" | "grain" | "hair" | "scales" | "bricks";
  /** Second color (default: a darker shade of the surface's color). For rust, the rust. For bricks, the mortar (default a light gray). */
  color2?: Color;
  /** Roughness where the second color shows (default: the material's; rust 0.95). */
  roughness2?: number;
  /**
   * Feature size in meters: ring spacing for wood (default 0.008), line spacing
   * for brushed (0.002), thread spacing for fabric (0.003), speckle size for stone
   * (0.02), blotch size for rust (0.03), grain size (0.01), clump width for hair (0.004).
   */
  scale?: number;
  /**
   * Grain or brushing direction (default up, [0, 1, 0]), in the part's own
   * frame: it turns with the part. Wood rings and spun circles go around it.
   */
  axis?: Vec3 | "x" | "y" | "z";
  /** Bump strength: 0 flat, 1 (default), 2 deeper. */
  bump?: number;
  /**
   * How much of `color2` shows: 0 none, 0.5 (default), 1 nearly all. Light or
   * heavy rust, few or many dark rings, a faint or strong weave.
   */
  amount?: number;
  /** Another seed gives another layout of the same pattern. */
  seed?: number;
  /**
   * "part" (default): each part (each shape the material is on) gets its own
   * pattern, which moves and turns with it, so a rotated leg keeps its grain
   * along its length. "world": one pattern runs through the whole scene.
   */
  space?: "part" | "world";
  /**
   * Bricks only: one block's [width, height] in meters (default [0.2, 0.065],
   * a brick; [0.6, 0.35] for big cut stones). Rows run across `axis`.
   */
  size?: [number, number];
  /** Bricks only: the mortar's width in meters (default 0.01, or 0.15 of the height when less). 0: dry stone. */
  mortar?: number;
  /** Bricks only: how far each other row is shifted, as a share of a block (default 0.5; 0 stacked). */
  offset?: number;
  /** Bricks only: how uneven the joints are, 0 (default, even bricks) to 1 (rough ashlar). */
  jitter?: number;
  /** Bricks only: how much the blocks' colors differ, 0 to 1 (default 0.3). */
  vary?: number;
}

export interface ObjectIR {
  name: string;
  shape?: NodeIR;
  transform?: TransformIR;
  /** A scene material id, or an inline material. */
  material?: string | MaterialIR;
  children?: ObjectIR[];
  voxelSize?: number;
  tolerance?: number;
  maxTriangles?: number;
  /** Lower-detail versions for far away, each a share of the full triangle count (glTF MSFT_lod). */
  lods?: number[];
  /** Collision shape for physics engines (glTF KHR_physics_rigid_bodies). */
  collision?: CollisionKind;
  /** Baked picture size (pixels per side) for this object; also bakes it. */
  textureSize?: number;
  /** Bake this object's surface into pictures (true) or not (false), whatever the scene's setting. */
  textures?: boolean;
  /** How many separate pieces the object is meant to have; inspect warns only when the count differs. */
  pieces?: number;
  /** Objects this one (and, on a group, all in it) is set into on purpose (by name or path, "*" for anything); check lists those overlaps apart. */
  setInto?: string[];
  /** The objects in this group may overlap each other on purpose; check lists those overlaps apart. */
  layered?: boolean;
  /** Bones that deform this object's mesh. */
  skeleton?: SkeletonIR;
  /** A bone of the parent object's skeleton that this object follows rigidly. */
  attach?: string;
  /** With `attach`: also turn around `pivot` to keep pointing at a point that moves with another bone. */
  aim?: AimIR;
  /** Bend with the parent object's skeleton, like clothes on a body. */
  followSkin?: boolean;
  /** Where to put the object by what it touches, in order; the engine works out the position. */
  place?: PlaceIR[];
  /** Makes the object a pattern, replaced by copies spread over a surface. */
  scatter?: ScatterIR;
  /** Makes the object a rope, cable or chain hanging between two points. */
  rope?: RopeIR;
  /** Makes the object a flat band wrapped tightly around another object. */
  strap?: StrapIR;
  /** Makes the object a sheet of cloth dropped onto the scene. */
  cloth?: ClothIR;
  /** Strands (hair, fur, grass) grown from a surface, following guide curves. */
  strands?: StrandsIR;
}

/** Strands grown from a surface: see `SceneObject.strands`. Shapes and points are in the object's own space. */
export interface StrandsIR {
  on: NodeIR;
  where?: NodeIR;
  fade?: number;
  avoid?: NodeIR;
  count: number;
  guides: Vec3[][];
  points?: number;
  width?: [number, number];
  length?: number;
  lengthRandom?: number;
  gather?: number;
  clumps?: ClumpIR[];
  curl?: CurlIR;
  frizz?: number;
  flyaways?: { share: number; amount: number };
  gap?: number;
  /** A scene material's id. */
  material?: string;
  seed?: number;
}

/** One level of clumping (see `SceneObject.strands`). */
export interface ClumpIR {
  /** How many clumps. */
  count: number;
  /** How close the strands come at the tip, 0 to 1 (default 0.8). */
  tightness?: number;
  /** Where along the strand the clump forms: below 1 early, above 1 late (default 0.7). */
  shape?: number;
  /** Each strand's tightness up to this share less, at random (default 0.3). */
  random?: number;
}

/** Curls (round, like a spring) or waves (`flat`: side to side along the surface). */
export interface CurlIR {
  /** How far from its path the strand swings (meters). */
  radius: number;
  /** Length of strand per full turn or wave (meters). */
  every: number;
  /** 0 (default): a clump curls together; 1: each strand on its own. */
  random?: number;
  flat?: boolean;
}

/** What `SceneObject.strands` takes: like `StrandsIR`, with shapes and a material. */
export interface StrandsOptions extends Omit<StrandsIR, "on" | "where" | "avoid" | "material"> {
  /** The surface the strands grow from (their roots lie on it); they also stay out of it. */
  on: Shape;
  /** Roots only inside this shape (a scalp, a patch of lawn). */
  where?: Shape;
  /** More shapes the strands stay out of (the rest of the body). */
  avoid?: Shape;
  /** The strands' material (default the object's). */
  material?: Material;
}

/** A flat sheet of cloth dropped onto the placed scene, lying over what is under it. */
export interface ClothIR {
  /** Width (along x) and depth (along z) of the flat sheet. */
  size: [number, number];
  /** World point where the middle of the flat sheet starts; it falls from there. */
  at: Vec3;
  /** The sheet turned around the up axis before it falls (degrees). */
  turn?: number;
  /** How thick the cloth is: at most 0.75 of `spacing` (default 0.006, or 0.6 of the spacing when that is less). */
  thickness?: number;
  /** How much it grips what it lies on (default 0.4; 0 slippery silk, 1 rubbery; at most 2). */
  friction?: number;
  /** Held still where it starts: an edge ("back" -z, "front" +z, "left" -x, "right" +x, before turning: a curtain) or "corners" (the two back corners). */
  pin?: "back" | "front" | "left" | "right" | "corners" | "none";
  /** With an edge `pin`: hold only this much (meters) of the edge's middle (a short strap or a hook, not a whole rod). */
  pinWidth?: number;
  /** World points on the flat sheet (where it starts) held still: the sheet's point nearest each (a towel on one hook, an apron on two). Works with or without `pin`. */
  pinPoints?: Vec3[];
  /** The flat sheet starts hanging straight down from `at` (then the middle of its top edge: its back edge, -z before turning) instead of lying flat. With a pin it hangs flat (an apron, a banner) instead of swinging down. */
  hang?: boolean;
  /** Distance between the cloth's points (finer folds, slower). Default: the longer side / 48. */
  spacing?: number;
  /** How long it falls and settles (seconds, default 3, at most 30). */
  seconds?: number;
  /**
   * A curtain gathered on its rod: the top edge is held in `pleats` even folds
   * (default one per 10 cm) over `width` (less than the sheet's width), centered
   * on `at`. Hangs the sheet (`hang` is set); give no pin with it.
   */
  gather?: { width: number; pleats?: number };
  /** Paint in the sheet's own flat frame: set with `.paint(...)` on the cloth object. */
  paint?: { region: NodeIR; blend?: number }[];
}

/** A rope hanging between two world points, lying over what is under it. */
export interface RopeIR {
  from: Vec3;
  to: Vec3;
  /** At least the distance between the ends; longer sags more. */
  length: number;
  /** Thickness (radius); for a chain, the wire's. */
  radius: number;
  /** A chain: each link this long (outside). Default: a smooth rope. */
  links?: number;
  /**
   * For a rope inside a skinned object, in a scene with a pose: the bone each end
   * moves with (an end in the air near the body). Default: an end on the body
   * moves with the bone under it, an end away from it stays.
   */
  fromBone?: string;
  toBone?: string;
}

/** A flat band wrapped tightly around an object or part, in one plane. */
export interface StrapIR {
  /** An object, or a part ("barrel#body"). */
  around: string;
  /** A world point the band's middle passes through. */
  at: Vec3;
  /** The way the band's plane faces (default up: a level band). */
  normal?: Vec3;
  width: number;
  thickness: number;
  /** Space between band and object (default 0: tight). */
  gap?: number;
}

/** Copies spread at random over a surface, none overlapping anything. */
export interface ScatterIR {
  count: number;
  /** What they rest on (object, group or "object#part"); default the ground, with an area. */
  on?: string;
  /** World [x0, z0, x1, z1]. */
  area?: [number, number, number, number];
  /** Space kept clear around each copy; below 0 each sinks that far into what it rests on (as onTop's gap). */
  gap?: number;
  seed?: number;
  turn?: boolean;
  fill?: boolean;
}

/** One placement step. Targets: object names or paths, or named parts ("shelf#low"). */
export type PlaceIR =
  | { onTop: { target: string; gap?: number; by?: string } }
  | { against: { target: string; dir: Vec3; gap?: number } }
  | { apart: { targets: string[]; dir?: Vec3; gap?: number } }
  | { drop: { gap?: number } }
  | { onRope: { rope: string; at: number; gap?: number } }
  | { settle: Record<string, never> };

export interface BoneIR {
  name: string;
  /** Must be listed before this bone. */
  parent?: string;
  /** The joint the bone rotates around (object space). */
  head: Vec3;
  /** The far end; used for skin weights and display. */
  tail: Vec3;
  /** Named shape parts this bone moves. */
  parts?: string[];
  /** Overrides the skeleton's `orient` for this bone. */
  orient?: Orient;
  /** Degrees of twist around the bone's length (only with orient "bone"). */
  roll?: number;
  /** Overrides the skeleton's `blend` for this bone. */
  blend?: number;
  /** How hard this bone pulls where it overlaps other bones (default 1). */
  strength?: number;
}

/**
 * How a bone's rest frame is turned; it decides the axes pose rotations use.
 * "object" (default): the object's axes. "bone": Y points from head to tail
 * (as in Blender); X and Z follow, turned by `roll`.
 */
export type Orient = "object" | "bone";

export interface BonePoseIR {
  /** Degrees around X, then Y, then Z, around the bone's head, in the bone's own axes. */
  rotate?: Vec3;
  translate?: Vec3;
  /**
   * Degrees around the bone's own length (head to tail, right-hand rule), done
   * before `rotate` (or `axis` + `angle`): lower a wing with `rotate`, then turn it
   * along itself with `twist`.
   */
  twist?: number;
  /**
   * Reaching: where this bone's tail goes, as a point in the object's space, or
   * "rest" to stay where it is at rest (a foot planted while the hips move). The
   * bones up its chain turn to get it there; `rotate` on those bones is a hint
   * for which way they bend.
   */
  reach?: Vec3 | "rest";
  /** How many bones bend for the reach, counting this one (default 2). */
  chain?: number;
  /** A point (object space) the middle joints (elbow, knee) bend toward. */
  pole?: Vec3;
}

/** Where an attached object aims (points in the parent object's space, at rest). */
export interface AimIR {
  /** The point the object turns around (it moves with the attached bone). */
  pivot: Vec3;
  /** The bone whose point it keeps pointing at. */
  bone: string;
  /** That point, at rest. */
  at: Vec3;
}

export interface SkeletonIR {
  bones: BoneIR[];
  /** How far (in the object's own units) a bone's influence reaches past its parts. Default: 8 voxels. */
  blend?: number;
  /** Rounds of weight smoothing along the mesh (default 0, at most 100). */
  smooth?: number;
  /** Default rest orientation of every bone (default "object"). */
  orient?: Orient;
  /** Named poses: bone name -> change from rest. */
  poses?: Record<string, Record<string, BonePoseIR>>;
  /** Softer bends along chains: each bone's blend is at least this share (0 to 1) of its length. */
  chainBlend?: number;
  /** Named animations: poses at times, exported as glTF animations. */
  clips?: Record<string, ClipIR>;
}

/** An animation: [seconds, pose name ("rest" for the rest pose)] keys. */
export interface ClipIR {
  keys: [number, string][];
  /** Repeats: the last key leads back into the first (give both the same pose). */
  loop?: boolean;
  /** "smooth" (default): a curve through the keys; "linear": straight between them. */
  ease?: "smooth" | "linear";
}

export interface SettingsIR {
  /** Edge length of one voxel in meters. Smaller = more detail. */
  voxelSize?: number;
  /** Used when voxelSize is not set: voxels across the largest side of the whole scene (default 160). */
  resolution?: number;
  /**
   * How far (meters) mesh simplification may move the surface. Flat areas become
   * a few large triangles; curved areas keep what they need. 0 keeps the full
   * grid mesh. Default: a quarter of the voxel size.
   */
  tolerance?: number;
  /**
   * Lower-detail versions of every object for far away, each a share of the full
   * triangle count, most detailed first (like [0.5, 0.2]). Written as glTF
   * MSFT_lod; readers without it show the full mesh. An object's `.lods()` wins.
   */
  lods?: number[];
  /**
   * Collision shape for every object with a shape (see `.collision()`). An
   * object's own `.collision()` wins; `"none"` turns it off for one object.
   */
  collision?: CollisionKind;
  /**
   * Bake the exact shape's colors and fine bumps (engraving, small dents, sharp
   * color borders) into pictures (textures) in the .glb, so the model looks
   * detailed even with few triangles. `true` picks the picture size from the
   * object's size and detail (up to 2048); `{ size }` sets it (64 to 8192
   * pixels per side). Off by default, but on when a material has a `pattern`
   * (only textures carry it; `false` turns them off). Makes building slower.
   */
  textures?: boolean | { size: number };
  /**
   * Whether there is a floor at y = 0 (default true). `false` for a scene with
   * no ground, or whose middle is at y = 0 (a space station): `check` then says
   * nothing floats or lies below the ground, and `drop`, `settle`, ropes and
   * cloth have no floor to land on.
   */
  ground?: boolean;
  /**
   * The skeleton pose the scene is meant to be seen in (see `scene(...).pose()`):
   * placing, ropes, cloth and `check` see skinned objects in it, and render and
   * build show it unless told another pose (`--pose rest`: at rest).
   */
  pose?: string;
  /**
   * Layers stacked on every material in the scene, after each material's own
   * (as in `material({ layers })`; a `Mask` works as their mask). A night tint
   * over the whole room: `[{ color: "#5a3a40", blend: "multiply" }]`. Baked
   * into textures (on by themselves) and shown in renders.
   */
  layers?: LayerOptions[];
  /**
   * Lamps painted onto every surface around them (after the scene's layers):
   * each adds the surface's own paint color times its color, most where the
   * surface faces it, fading smoothly to nothing at `range`. No shadows: a
   * light shines through walls. Baked into textures and shown in renders.
   */
  lights?: LightIR[];
}

/** A lamp in `settings({ lights })`. */
export interface LightIR {
  /** For `render --layer` and `inspect` (default "light1", "light2", ...). */
  name?: string;
  /** Where it is (world meters). */
  at: Vec3;
  /** Its color (default white). */
  color?: Color;
  /**
   * How much it adds right by it, as a share of the surface's own color
   * (default 1: twice as bright, in its color). 2 to 4 for a bright lamp.
   */
  strength?: number;
  /** How far it reaches, in meters (default 2). */
  range?: number;
}

export interface SceneIR {
  version: 2;
  settings?: SettingsIR;
  materials?: Record<string, MaterialIR>;
  /** Shapes used more than once, referenced by `{ op: "ref", def }`. */
  defs?: Record<string, NodeIR>;
  /** Pictures (PNG or JPEG file bytes as base64), used by `picture` nodes. */
  images?: Record<string, string>;
  /** Mesh files (.glb bytes as base64, and the file's name), used by `meshShape` nodes. */
  meshes?: Record<string, { name?: string; data: string }>;
  objects: ObjectIR[];
}

// ---------------------------------------------------------------------------
// Validation helpers: fail early with a clear message.
// ---------------------------------------------------------------------------

function fail(where: string, msg: string): never {
  throw new Error(`codeto3d: ${where}: ${msg}`);
}

function num(where: string, name: string, v: unknown): number {
  if (typeof v !== "number" || !Number.isFinite(v)) fail(where, `${name} must be a finite number, got ${String(v)}`);
  return v;
}

function pos(where: string, name: string, v: unknown): number {
  const n = num(where, name, v);
  if (n <= 0) fail(where, `${name} must be > 0, got ${n}`);
  return n;
}

function nonNeg(where: string, name: string, v: unknown): number {
  const n = num(where, name, v);
  if (n < 0) fail(where, `${name} must be >= 0, got ${n}`);
  return n;
}

function vec3(where: string, name: string, v: unknown): Vec3 {
  if (!Array.isArray(v) || v.length !== 3) fail(where, `${name} must be [x, y, z]`);
  return [num(where, `${name}[0]`, v[0]), num(where, `${name}[1]`, v[1]), num(where, `${name}[2]`, v[2])];
}

/**
 * Corners of a closed polygon: [x, y] pairs, either winding. A last point equal to
 * the first is dropped. Checks what is cheap here; the engine also rejects
 * polygons that cross themselves.
 */
function polygon(where: string, points: unknown): Vec2[] {
  if (!Array.isArray(points)) fail(where, "points must be an array of [x, y] pairs");
  const pts = points.map((p, i): Vec2 => {
    if (!Array.isArray(p) || p.length !== 2) fail(where, `points[${i}] must be [x, y]`);
    return [num(where, `points[${i}][0]`, p[0]), num(where, `points[${i}][1]`, p[1])];
  });
  const distinct = pts.filter((p, i) => {
    const q = pts[(i + 1) % pts.length]!;
    return p[0] !== q[0] || p[1] !== q[1];
  });
  if (distinct.length < 3) fail(where, `a polygon needs at least 3 different points, got ${distinct.length}`);
  let area = 0;
  let size = 0;
  distinct.forEach((p, i) => {
    const q = distinct[(i + 1) % distinct.length]!;
    area += p[0] * q[1] - q[0] * p[1];
    size = Math.max(size, Math.abs(p[0] - distinct[0]![0]), Math.abs(p[1] - distinct[0]![1]));
  });
  if (Math.abs(area) / 2 <= 1e-9 * size * size) fail(where, "the polygon has zero area (are all points on one line?)");
  return pts;
}

/** Accepts (x, y, z), ([x, y, z]) or a single number for all three axes when `uniform` is set. */
function xyz(where: string, x: number | Vec3, y?: number, z?: number, uniform = false): Vec3 {
  if (Array.isArray(x)) return vec3(where, "value", x);
  if (uniform && y === undefined && z === undefined) {
    const n = num(where, "value", x);
    return [n, n, n];
  }
  if (y === undefined || z === undefined) {
    fail(where, uniform ? "pass one number, or x, y and z (or [x, y, z])" : "pass x, y and z (or [x, y, z])");
  }
  return [num(where, "x", x), num(where, "y", y), num(where, "z", z)];
}

/** Rejects keys a plain options object should not have (usually a typo). */
function knownKeys(where: string, o: unknown, keys: readonly string[]): void {
  if (o === null || typeof o !== "object" || Array.isArray(o)) fail(where, "expected an options object");
  for (const k of Object.keys(o)) {
    if (!keys.includes(k)) fail(where, `unknown option "${k}" (allowed: ${keys.join(", ")})`);
  }
}

const AXES = ["x", "y", "z", "xy", "xz", "yz", "xyz"];

function color(where: string, c: unknown): Color {
  if (typeof c !== "string" || !/^#([0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/.test(c)) {
    fail(where, `color must look like "#rrggbb", got ${JSON.stringify(c)}`);
  }
  return c;
}

function unit(where: string, name: string, v: unknown): number {
  const n = num(where, name, v);
  if (n < 0 || n > 1) fail(where, `${name} must be between 0 and 1, got ${n}`);
  return n;
}

function materialProps(where: string, m: Omit<MaterialIR, "layers"> & { layers?: LayerOptions[] }): MaterialIR {
  const out: MaterialIR = {};
  if (m.color !== undefined) out.color = color(where, m.color);
  if (m.metallic !== undefined) out.metallic = unit(where, "metallic", m.metallic);
  if (m.roughness !== undefined) out.roughness = unit(where, "roughness", m.roughness);
  if (m.emissive !== undefined) out.emissive = color(`${where}: emissive`, m.emissive);
  if (m.emissiveStrength !== undefined) {
    const n = num(where, "emissiveStrength", m.emissiveStrength);
    if (n < 0) fail(where, `emissiveStrength must be 0 or more, got ${n}`);
    out.emissiveStrength = n;
  }
  if (m.opacity !== undefined) out.opacity = unit(where, "opacity", m.opacity);
  if (m.pattern !== undefined) out.pattern = patternProps(`${where}: pattern`, m.pattern);
  if (m.wear !== undefined) out.wear = weatherProps(`${where}: wear`, m.wear, ["color", "metallic", "roughness", "width", "amount", "chips", "chipSize", "seed"]);
  if (m.dirt !== undefined) out.dirt = weatherProps(`${where}: dirt`, m.dirt, ["color", "roughness", "width", "amount", "seed"]);
  if (m.layers !== undefined) {
    if (!Array.isArray(m.layers)) fail(where, "layers must be a list of layers");
    out.layers = m.layers.map((l, i) => layerProps(`${where}: layers[${i}]`, l as LayerOptions));
    const names = out.layers.map((l, i) => l.name ?? `layer${i + 1}`);
    if (m.wear !== undefined) names.push("wear");
    if (m.dirt !== undefined) names.push("dirt");
    const dup = names.find((n, i) => names.indexOf(n) !== i);
    if (dup !== undefined) fail(where, `two layers are named "${dup}"`);
  }
  if (m.clearcoat !== undefined) out.clearcoat = unit(where, "clearcoat", m.clearcoat);
  if (m.clearcoatRoughness !== undefined) out.clearcoatRoughness = unit(where, "clearcoatRoughness", m.clearcoatRoughness);
  if (m.sheenColor !== undefined) out.sheenColor = color(`${where}: sheenColor`, m.sheenColor);
  if (m.sheenRoughness !== undefined) out.sheenRoughness = unit(where, "sheenRoughness", m.sheenRoughness);
  if (m.transmission !== undefined) out.transmission = unit(where, "transmission", m.transmission);
  if (m.ior !== undefined) {
    const n = num(where, "ior", m.ior);
    if (n < 1 || n > 10) fail(where, `ior must be between 1 and 10 (glass 1.5, water 1.33), got ${n}`);
    out.ior = n;
  }
  if (m.thickness !== undefined) out.thickness = nonNeg(where, "thickness", m.thickness);
  if (m.attenuationColor !== undefined) out.attenuationColor = color(`${where}: attenuationColor`, m.attenuationColor);
  if (m.attenuationDistance !== undefined) out.attenuationDistance = pos(where, "attenuationDistance", m.attenuationDistance);
  if (m.specular !== undefined) out.specular = unit(where, "specular", m.specular);
  if (m.specularColor !== undefined) out.specularColor = color(`${where}: specularColor`, m.specularColor);
  if (m.subsurface !== undefined) out.subsurface = unit(where, "subsurface", m.subsurface);
  if (m.subsurfaceColor !== undefined) out.subsurfaceColor = color(`${where}: subsurfaceColor`, m.subsurfaceColor);
  if (m.subsurfaceRadius !== undefined) out.subsurfaceRadius = pos(where, "subsurfaceRadius", m.subsurfaceRadius);
  if (m.hair !== undefined) {
    const h = m.hair;
    const hw = `${where}: hair`;
    if (typeof h !== "object" || h === null || Array.isArray(h)) fail(hw, "must be { rootColor?, tipColor?, variation?, radialRoughness?, coat? }");
    knownKeys(hw, h, ["rootColor", "tipColor", "variation", "radialRoughness", "coat"]);
    const o: HairIR = {};
    if (h.rootColor !== undefined) o.rootColor = color(`${hw}: rootColor`, h.rootColor);
    if (h.tipColor !== undefined) o.tipColor = color(`${hw}: tipColor`, h.tipColor);
    if (h.variation !== undefined) o.variation = unit(hw, "variation", h.variation);
    if (h.radialRoughness !== undefined) o.radialRoughness = unit(hw, "radialRoughness", h.radialRoughness);
    if (h.coat !== undefined) o.coat = unit(hw, "coat", h.coat);
    out.hair = o;
  }
  const opts = [
    "color", "metallic", "roughness", "emissive", "emissiveStrength", "opacity", "pattern", "wear", "dirt", "layers",
    "clearcoat", "clearcoatRoughness", "sheenColor", "sheenRoughness", "transmission", "ior", "thickness",
    "attenuationColor", "attenuationDistance", "specular", "specularColor", "subsurface", "subsurfaceColor", "subsurfaceRadius", "hair",
  ];
  for (const k of Object.keys(m)) {
    if (!opts.includes(k)) fail(where, `unknown material option "${k}" (options: ${opts.join(", ")})`);
  }
  return out;
}

function weatherProps(where: string, w: WearIR & DirtIR, keys: string[]): WearIR & DirtIR {
  if (typeof w !== "object" || w === null) fail(where, `must be { ${keys.join("?, ")}? }, got ${JSON.stringify(w)}`);
  knownKeys(where, w, keys);
  const out: WearIR & DirtIR = {};
  if (w.color !== undefined) out.color = color(`${where}: color`, w.color);
  if (w.metallic !== undefined) out.metallic = unit(where, "metallic", w.metallic);
  if (w.roughness !== undefined) out.roughness = unit(where, "roughness", w.roughness);
  if (w.width !== undefined) out.width = pos(where, "width", w.width);
  if (w.amount !== undefined) out.amount = unit(where, "amount", w.amount);
  if (w.chips !== undefined) out.chips = unit(where, "chips", w.chips);
  if (w.chipSize !== undefined) out.chipSize = pos(where, "chipSize", w.chipSize);
  if (w.seed !== undefined) {
    const n = num(where, "seed", w.seed);
    if (!Number.isInteger(n) || n < 0) fail(where, `seed must be a whole number 0 or more, got ${n}`);
    out.seed = n;
  }
  return out;
}

/** A layer as given to `material({ layers: [...] })`: its mask may be a `Mask`. */
export type LayerOptions = Omit<LayerIR, "mask"> & { mask?: Mask | MaskIR };

function layerProps(where: string, l: LayerOptions): LayerIR {
  if (typeof l !== "object" || l === null || Array.isArray(l)) fail(where, `must be { color?, mask?, ... }, got ${JSON.stringify(l)}`);
  knownKeys(where, l, ["name", "color", "metallic", "roughness", "pattern", "opacity", "bump", "mask", "blend", "alpha"]);
  const out: LayerIR = {};
  if (l.name !== undefined) {
    if (typeof l.name !== "string" || l.name.length === 0) fail(where, "name must be a non-empty string");
    out.name = l.name;
  }
  if (l.color !== undefined) out.color = color(`${where}: color`, l.color);
  if (l.metallic !== undefined) out.metallic = unit(where, "metallic", l.metallic);
  if (l.roughness !== undefined) out.roughness = unit(where, "roughness", l.roughness);
  if (l.pattern !== undefined) out.pattern = patternProps(`${where}: pattern`, l.pattern);
  if (l.opacity !== undefined) out.opacity = unit(where, "opacity", l.opacity);
  if (l.bump !== undefined) out.bump = num(where, "bump", l.bump);
  if (l.mask !== undefined) out.mask = maskIR(`${where}: mask`, l.mask);
  if (l.alpha !== undefined) out.alpha = unit(where, "alpha", l.alpha);
  if (l.blend !== undefined) {
    if (l.blend !== "normal" && l.blend !== "multiply") fail(where, `blend must be "normal" or "multiply", got ${JSON.stringify(l.blend)}`);
    out.blend = l.blend;
  }
  return out;
}

function maskIR(where: string, m: Mask | MaskIR): MaskIR {
  if (m instanceof Mask) return m.ir;
  if (typeof m !== "object" || m === null || typeof (m as MaskIR).kind !== "string") {
    fail(where, `must be a mask (edges(), crevices(), facing(), noise(), height(), streaks(), exposed(), within()), got ${JSON.stringify(m)}`);
  }
  return new Mask(m).ir;
}

/**
 * Where a material layer shows: 0 to 1 at each surface point. Make one with
 * `edges()`, `crevices()`, `facing()`, `noise()` or `height()`, and combine:
 * `edges().and(noise({ amount: 0.4 }))` is rust on some of the edges.
 */
export class Mask {
  readonly ir: MaskIR;
  /** @internal */
  constructor(ir: MaskIR) {
    this.ir = checkMask("mask", ir);
  }
  /** Only where all of them show (their strengths multiplied). */
  and(...others: Mask[]): Mask {
    return new Mask({ kind: "and", masks: [this.ir, ...others.map((o, i) => maskIR(`and(${i})`, o))] });
  }
  /** Where any of them shows (the strongest). */
  or(...others: Mask[]): Mask {
    return new Mask({ kind: "or", masks: [this.ir, ...others.map((o, i) => maskIR(`or(${i})`, o))] });
  }
  /** Everywhere this one doesn't show. */
  not(): Mask {
    return new Mask({ kind: "not", mask: this.ir });
  }
}

function seedOf(where: string, v: unknown): number {
  const n = num(where, "seed", v);
  if (!Number.isInteger(n) || n < 0) fail(where, `seed must be a whole number 0 or more, got ${n}`);
  return n;
}

function checkMask(where: string, m: MaskIR): MaskIR {
  const w = `${where} ${m.kind}`;
  switch (m.kind) {
    case "edges": {
      knownKeys(w, m, ["kind", "width", "amount", "chips", "chipSize", "seed"]);
      const o: MaskIR = { kind: "edges" };
      if (m.width !== undefined) o.width = pos(w, "width", m.width);
      if (m.amount !== undefined) o.amount = unit(w, "amount", m.amount);
      if (m.chips !== undefined) o.chips = unit(w, "chips", m.chips);
      if (m.chipSize !== undefined) o.chipSize = pos(w, "chipSize", m.chipSize);
      if (m.seed !== undefined) o.seed = seedOf(w, m.seed);
      return o;
    }
    case "crevices": {
      knownKeys(w, m, ["kind", "width", "amount", "seed"]);
      const o: MaskIR = { kind: "crevices" };
      if (m.width !== undefined) o.width = pos(w, "width", m.width);
      if (m.amount !== undefined) o.amount = unit(w, "amount", m.amount);
      if (m.seed !== undefined) o.seed = seedOf(w, m.seed);
      return o;
    }
    case "facing": {
      knownKeys(w, m, ["kind", "direction", "angle"]);
      const o: MaskIR = { kind: "facing" };
      if (m.direction !== undefined) {
        o.direction = vec3(w, "direction", m.direction);
        if (Math.hypot(...o.direction) < 1e-9) fail(w, "direction must not be [0, 0, 0]");
      }
      if (m.angle !== undefined) {
        o.angle = pos(w, "angle", m.angle);
        if (o.angle > 180) fail(w, `angle must be at most 180 degrees, got ${o.angle}`);
      }
      return o;
    }
    case "noise": {
      knownKeys(w, m, ["kind", "scale", "amount", "softness", "seed"]);
      const o: MaskIR = { kind: "noise" };
      if (m.scale !== undefined) o.scale = pos(w, "scale", m.scale);
      if (m.amount !== undefined) o.amount = unit(w, "amount", m.amount);
      if (m.softness !== undefined) o.softness = unit(w, "softness", m.softness);
      if (m.seed !== undefined) o.seed = seedOf(w, m.seed);
      return o;
    }
    case "height": {
      knownKeys(w, m, ["kind", "from", "to", "axis"]);
      const o: MaskIR = { kind: "height", from: num(w, "from", m.from), to: num(w, "to", m.to) };
      if (o.from === o.to) fail(w, "from and to must be different heights");
      if (m.axis !== undefined) {
        o.axis = vec3(w, "axis", m.axis);
        if (Math.hypot(...o.axis) < 1e-9) fail(w, "axis must not be [0, 0, 0]");
      }
      return o;
    }
    case "streaks": {
      knownKeys(w, m, ["kind", "width", "length", "amount", "softness", "direction", "seed", "from"]);
      const o: MaskIR = { kind: "streaks" };
      if (m.from !== undefined) o.from = maskIR(`${w} from`, m.from as Mask | MaskIR);
      if (m.width !== undefined) o.width = pos(w, "width", m.width);
      if (m.length !== undefined) o.length = pos(w, "length", m.length);
      if (m.amount !== undefined) o.amount = unit(w, "amount", m.amount);
      if (m.softness !== undefined) o.softness = unit(w, "softness", m.softness);
      if (m.direction !== undefined) {
        o.direction = vec3(w, "direction", m.direction);
        if (Math.hypot(...o.direction) < 1e-9) fail(w, "direction must not be [0, 0, 0]");
      }
      if (m.seed !== undefined) o.seed = seedOf(w, m.seed);
      return o;
    }
    case "within": {
      knownKeys(w, m, ["kind", "shape", "fade"]);
      if (typeof m.shape !== "object" || m.shape === null) fail(w, "needs a shape");
      const o: MaskIR = { kind: "within", shape: m.shape };
      if (m.fade !== undefined) o.fade = nonNeg(w, "fade", m.fade);
      return o;
    }
    case "exposed": {
      knownKeys(w, m, ["kind", "width", "amount"]);
      const o: MaskIR = { kind: "exposed" };
      if (m.width !== undefined) o.width = pos(w, "width", m.width);
      if (m.amount !== undefined) o.amount = unit(w, "amount", m.amount);
      return o;
    }
    case "and":
    case "or": {
      knownKeys(w, m, ["kind", "masks"]);
      if (!Array.isArray(m.masks) || m.masks.length === 0) fail(w, "needs a list of masks");
      return { kind: m.kind, masks: m.masks.map((x, i) => checkMask(`${w}[${i}]`, x)) };
    }
    case "not":
      knownKeys(w, m, ["kind", "mask"]);
      return { kind: "not", mask: checkMask(w, m.mask) };
    case "everywhere":
      knownKeys(w, m, ["kind"]);
      return { kind: "everywhere" };
    default:
      fail(where, `unknown mask kind ${JSON.stringify((m as { kind: unknown }).kind)} (use edges, crevices, facing, noise, height, streaks, exposed, within, everywhere, and, or, not)`);
  }
}

/**
 * Edges, corners and rims: where the surface turns sharply outward (the same
 * as `wear`). `width` how far from the edge (meters, default 0.003), `amount`
 * how much of a sharp edge (0.2 a few chips, 0.9 nearly all; default 0.5),
 * `chips` 1 sharp chips (default) to 0 a soft rubbed fade, `chipSize` meters.
 */
export function edges(opts: { width?: number; amount?: number; chips?: number; chipSize?: number; seed?: number } = {}): Mask {
  return new Mask({ kind: "edges", ...opts });
}

/**
 * Creases, seams, inside corners and where other objects come close (the
 * same as `dirt`). `width` how far it reaches (meters, default 0.01),
 * `amount` 0 to 1 (default 0.5).
 */
export function crevices(opts: { width?: number; amount?: number; seed?: number } = {}): Mask {
  return new Mask({ kind: "crevices", ...opts });
}

/**
 * Surfaces facing a direction in the world (default up, [0, 1, 0]: where dust
 * and snow settle). Full when facing it exactly, fading to nothing at `angle`
 * degrees off (default 60).
 */
export function facing(direction: Vec3 = [0, 1, 0], opts: { angle?: number } = {}): Mask {
  return new Mask({ kind: "facing", direction, ...opts });
}

/**
 * Random blotches `scale` meters across (default 0.05) covering `amount` of the
 * surface (0 to 1, default 0.5), with borders from hard (`softness` 0) to a wide
 * fade (1; default 0.5). Use it to break up other masks: `facing().and(noise())`.
 */
export function noise(opts: { scale?: number; amount?: number; softness?: number; seed?: number } = {}): Mask {
  return new Mask({ kind: "noise", ...opts });
}

/**
 * The whole surface, full strength: a tint over everything (a layer with no
 * mask shows everywhere too), or a start to build on:
 * `everywhere().and(noise())` is the same as `noise()`.
 */
export function everywhere(): Mask {
  return new Mask({ kind: "everywhere" });
}

/**
 * A fade with height in the world: none at `from` meters, full at `to` (along
 * `axis`, default up). Mud is full low down, so it goes from high to low:
 * `height(0.3, 0)` is full at the ground and gone by 30 cm (mud splashed on a
 * wheel, a tide line, damp at the foot of a wall); `height(1.5, 1.8)` is full
 * from 1.8 m up.
 */
export function height(from: number, to: number, opts: { axis?: Vec3 } = {}): Mask {
  return new Mask({ kind: "height", from, to, ...opts });
}

/**
 * Streaks running down walls and slopes: rust bleeding from a bolt, rain
 * stains under a sill, water marks. `width` how wide one streak is (meters,
 * default 0.01), `length` about how long (default 15 times the width, at
 * least 0.05), `amount` how many, 0 to 1 (default 0.4; 0.7 with `from`),
 * `softness` 0 hard to 1 soft borders (default 0.5), `direction` the way they
 * run (default down, [0, -1, 0]). Faces looking straight along it (tops) get none.
 *
 * `from` says where they start: a mask, and each run starts where it shows and
 * runs down from there, fading over its length. Rust from bolts:
 * `streaks({ from: within(bolts, { fade: 0.005 }) })`; rain from under a ledge:
 * `streaks({ from: height(1.21, 1.2) })`; from chips: `streaks({ from: edges() })`.
 * Without `from` they start at random spots all over; `.and(height(...))` only
 * cuts them off, it does not make them start there.
 */
export function streaks(
  opts: { width?: number; length?: number; amount?: number; softness?: number; direction?: Vec3; seed?: number; from?: Mask } = {},
): Mask {
  const { from, ...rest } = opts;
  return new Mask(from === undefined ? { kind: "streaks", ...rest } : { kind: "streaks", ...rest, from: maskIR("streaks: from", from) });
}

/**
 * Inside a shape placed in the world (not part of the model): a mask for one
 * region. `fade` (meters, default 0) softens its border outward. Bolt heads
 * for rust to run from, a patch where a hand rests, the band where a label was:
 * `within(union(...bolts.map(b => sphere(0.012).move(...b))), { fade: 0.004 })`.
 */
export function within(shape: Shape, opts: { fade?: number } = {}): Mask {
  if (!(shape instanceof Shape)) fail("within", "expected a shape");
  knownKeys("within", opts, ["fade"]);
  return new Mask(opts.fade === undefined ? { kind: "within", shape: shape.ir } : { kind: "within", shape: shape.ir, fade: opts.fade });
}

/**
 * Parts that stick out, at the size `width` (meters, default 0.03): knobs,
 * noses, ear tips, ridges, the rims of raised letters, rounded edges up to
 * about `width` round. That is where hands rub and knocks land, also on
 * smooth carved shapes where `edges()` finds nothing. It looks `width` along
 * the surface each way: flat faces get none (however thin the part), hollows
 * and grooves get none, rods and wires thinner than about `width` get it all
 * over, and an edge gets a band about `width` wide. `amount` 0 to 1 (default
 * 0.5): how far in from the edge it reaches. Break it up with `.and(noise())`.
 */
export function exposed(opts: { width?: number; amount?: number } = {}): Mask {
  return new Mask({ kind: "exposed", ...opts });
}

const PATTERN_KINDS = ["wood", "brushed", "spun", "fabric", "stone", "rust", "grain", "hair", "scales", "bricks"];

function patternProps(where: string, p: PatternIR): PatternIR {
  if (typeof p !== "object" || p === null) fail(where, `must be { kind, ... }, got ${JSON.stringify(p)}`);
  knownKeys(where, p, ["kind", "color2", "roughness2", "scale", "axis", "bump", "amount", "seed", "space", "size", "mortar", "offset", "jitter", "vary"]);
  if (!PATTERN_KINDS.includes(p.kind)) fail(where, `kind must be one of ${PATTERN_KINDS.join(", ")}, got ${JSON.stringify(p.kind)}`);
  const out: PatternIR = { kind: p.kind };
  if (p.color2 !== undefined) out.color2 = color(`${where}: color2`, p.color2);
  if (p.roughness2 !== undefined) out.roughness2 = unit(where, "roughness2", p.roughness2);
  if (p.scale !== undefined) out.scale = pos(where, "scale", p.scale);
  if (p.axis !== undefined) {
    const named: Record<string, Vec3> = { x: [1, 0, 0], y: [0, 1, 0], z: [0, 0, 1] };
    const a = typeof p.axis === "string" ? named[p.axis] : p.axis;
    if (!a || !Array.isArray(a) || a.length !== 3 || a.some((v) => typeof v !== "number" || !Number.isFinite(v)) || Math.hypot(...a) < 1e-9) {
      fail(where, `axis must be "x", "y", "z" or a direction [x, y, z], got ${JSON.stringify(p.axis)}`);
    }
    out.axis = [a[0], a[1], a[2]];
  }
  if (p.bump !== undefined) out.bump = nonNeg(where, "bump", p.bump);
  if (p.amount !== undefined) out.amount = unit(where, "amount", p.amount);
  if (p.space !== undefined) {
    if (p.space !== "part" && p.space !== "world") fail(where, `space must be "part" or "world", got ${JSON.stringify(p.space)}`);
    out.space = p.space;
  }
  if (p.seed !== undefined) {
    const n = num(where, "seed", p.seed);
    if (!Number.isInteger(n) || n < 0) fail(where, `seed must be a whole number 0 or more, got ${n}`);
    out.seed = n;
  }
  const brickKeys = ["size", "mortar", "offset", "jitter", "vary"] as const;
  if (p.kind !== "bricks") {
    for (const k of brickKeys) if (p[k] !== undefined) fail(where, `${k} is for kind "bricks" only`);
  } else {
    if (p.scale !== undefined) fail(where, "bricks take size [width, height] (meters), not scale");
    if (p.size !== undefined) {
      if (!Array.isArray(p.size) || p.size.length !== 2) fail(where, `size must be [width, height] in meters, got ${JSON.stringify(p.size)}`);
      out.size = [pos(where, "size[0]", p.size[0]), pos(where, "size[1]", p.size[1])];
    }
    if (p.mortar !== undefined) out.mortar = nonNeg(where, "mortar", p.mortar);
    if (p.offset !== undefined) out.offset = unit(where, "offset", p.offset);
    if (p.jitter !== undefined) out.jitter = unit(where, "jitter", p.jitter);
    if (p.vary !== undefined) out.vary = unit(where, "vary", p.vary);
  }
  return out;
}

// ---------------------------------------------------------------------------
// Materials
// ---------------------------------------------------------------------------

export interface MaterialOptions extends Omit<MaterialIR, "layers"> {
  /** Name in the exported file. Defaults to "material0", "material1", ... */
  name?: string;
  /** Fills stacked on top, each where its mask says; see `MaterialIR.layers`. */
  layers?: LayerOptions[];
}

/** A surface material (glTF PBR). Create once, use on any number of shapes and objects. */
export class Material {
  readonly kind = "material" as const;
  readonly props: MaterialIR;
  readonly name?: string;
  /** Variants made by `with`, by their pattern: the same change gives the same material. */
  private readonly variants = new Map<string, Material>();
  constructor(opts: MaterialOptions = {}, ready?: MaterialIR) {
    const { name, ...props } = opts;
    if (name !== undefined && (typeof name !== "string" || name.length === 0)) fail("material", "name must be a non-empty string");
    this.name = name;
    this.props = ready ?? materialProps(`material${name ? ` "${name}"` : ""}`, props);
  }

  /**
   * The same material with some of its pattern's settings changed, most often
   * its `axis`: one wood for planks running along x and beams standing up, with
   * the grain along each. Usually given straight to `.material`:
   *
   *     beam.material(oak, { axis: "z" })      // same as beam.material(oak.with({ axis: "z" }))
   *
   * The same change gives the same material again (one in the file, named after
   * this one: "oak_axis-z").
   */
  with(change: PatternChange): Material {
    const where = `material${this.name ? ` "${this.name}"` : ""}.with`;
    if (typeof change !== "object" || change === null) fail(where, "expected pattern settings, like { axis: \"z\" }");
    if (!this.props.pattern) fail(where, "the material has no pattern to change (give it a pattern first)");
    if ("kind" in change) fail(where, "the kind of pattern stays; make another material for another kind");
    const merged = patternProps(where, { ...this.props.pattern, ...change } as PatternIR);
    if (sameSettings(merged, this.props.pattern)) return this;
    const key = JSON.stringify(merged);
    let v = this.variants.get(key);
    if (v) return v;
    const tag = Object.entries(change)
      .filter(([, x]) => x !== undefined)
      .map(([k, x]) => `${k}-${(Array.isArray(x) ? x.join("_") : String(x)).replace(/[^\w.-]/g, "")}`)
      .join("_");
    v = new Material({ name: this.name === undefined ? undefined : `${this.name}_${tag}` }, { ...this.props, pattern: merged });
    this.variants.set(key, v);
    return v;
  }
}

/** Pattern settings to change on a material (see `Material.with`): its kind stays. */
export type PatternChange = Partial<Omit<PatternIR, "kind">>;

export function material(opts: MaterialOptions = {}): Material {
  return new Material(opts);
}

function isMaterial(x: unknown): x is Material {
  return typeof x === "object" && x !== null && (x as Material).kind === "material";
}

/** Whether two materials' settings are the same (in any key order). */
function sameSettings(a: unknown, b: unknown): boolean {
  const sorted = (v: unknown): unknown => {
    if (Array.isArray(v)) return v.map(sorted);
    if (typeof v === "object" && v !== null) {
      return Object.fromEntries(Object.keys(v).sort().map((k) => [k, sorted((v as Record<string, unknown>)[k])]));
    }
    return v;
  };
  return JSON.stringify(sorted(a)) === JSON.stringify(sorted(b));
}

// ---------------------------------------------------------------------------
// Shapes
// ---------------------------------------------------------------------------

/**
 * The tree a Shape holds: the IR, except that material nodes point at Material
 * objects. Ids for materials and shared shapes are assigned when the scene is
 * serialized.
 */
type ShapeNode = { op: string; name?: string; [field: string]: unknown };

export class Shape {
  readonly kind = "shape" as const;
  /**
   * `pieceHint`: how many separate pieces this shape is made of, when it is known
   * (a `text` is one piece per letter). Moving, turning, coloring and naming keep
   * it; an object made from the shape expects that many pieces unless told
   * otherwise with `.pieces()`.
   */
  constructor(
    readonly ir: ShapeNode,
    readonly pieceHint?: number,
  ) {}

  /**
   * Labels this part. Names show up in inspect reports (with their bounds) and in
   * error messages, so agents can find parts again.
   */
  name(n: string): Shape {
    if (typeof n !== "string" || n.length === 0) fail("name", "must be a non-empty string");
    return new Shape({ ...this.ir, name: n }, this.pieceHint);
  }

  /**
   * Gives this shape a material. Materials set deeper in the tree win over this
   * one. `change` changes the material's pattern for this shape only (most often
   * its grain `axis`), without a second material to keep in step: see
   * `Material.with`.
   */
  material(m: Material | MaterialOptions, change?: PatternChange): Shape {
    if (!isMaterial(m)) {
      if (typeof m !== "object" || m === null) fail("material", "expected material(...) or material options");
      m = material(m);
    }
    const mat = change !== undefined ? (m as Material).with(change) : m;
    return new Shape({ op: "material", child: this.ir, material: mat }, this.pieceHint);
  }

  /** Moves the shape. */
  move(x: number | Vec3, y?: number, z?: number): Shape {
    return new Shape({ op: "transform", child: this.ir, translate: xyz("move", x, y, z) }, this.pieceHint);
  }

  /** Rotates around the origin, in degrees: around X, then Y, then Z. */
  rotate(x: number | Vec3, y?: number, z?: number): Shape {
    return new Shape({ op: "transform", child: this.ir, rotate: xyz("rotate", x, y, z) }, this.pieceHint);
  }

  /** Scales around the origin. One number scales uniformly. Non-uniform scale is approximate. */
  scale(x: number | Vec3, y?: number, z?: number): Shape {
    const s = xyz("scale", x, y, z, true);
    if (s.some((v) => v === 0)) fail("scale", "components must not be 0");
    return new Shape({ op: "transform", child: this.ir, scale: s }, this.pieceHint);
  }

  /** Rotates around `pivot` instead of the origin (a door on its hinge). Degrees, as in `rotate`. */
  rotateAround(pivot: Vec3, x: number | Vec3, y?: number, z?: number): Shape {
    const p = vec3("rotateAround", "pivot", pivot);
    return this.move(-p[0], -p[1], -p[2]).rotate(xyz("rotateAround", x, y, z)).move(p);
  }

  /** Scales around `pivot` instead of the origin. */
  scaleAround(pivot: Vec3, x: number | Vec3, y?: number, z?: number): Shape {
    const p = vec3("scaleAround", "pivot", pivot);
    return this.move(-p[0], -p[1], -p[2]).scale(xyz("scaleAround", x, y, z, true)).move(p);
  }

  /**
   * Turns the shape so its +Y axis points from `from` toward `to`, and moves its
   * origin to `from`. Build a part standing up along +Y (a leg, a spoke, a bolt),
   * then aim it: `cylinder(0.02, 1).move(0, 0.5, 0).aim([0, 0, 0], [1, 1, 0])`.
   * The turn is the shortest one, so a part with a front (a shin with plates on
   * its +Z side) can end up facing any way around the line; `{ front: [0, 0, 1] }`
   * turns it around the line so its +Z faces as close to that direction as it can.
   */
  aim(from: Vec3, to: Vec3, opts: { front?: Vec3 } = {}): Shape {
    const a = vec3("aim", "from", from);
    const b = vec3("aim", "to", to);
    knownKeys("aim", opts, ["front"]);
    if (opts.front === undefined) return this.rotate(rotationFromY("aim", a, b)).move(a);
    return this.rotate(rotationFromYFront("aim", a, b, vec3("aim", "front", opts.front))).move(a);
  }

  /** Colors this shape. Colors set deeper in the tree win over this one. */
  color(c: Color): Shape {
    return new Shape({ op: "color", child: this.ir, color: color("color", c) }, this.pieceHint);
  }

  /**
   * Paints the surface where it is inside `region`, without changing the shape:
   * stripes, windows, eyes, labels. Give the region its look with `.color()` or
   * `.material()`. The border is a clean line that follows the region exactly;
   * `blend` fades it over that distance instead. Later paints go on top.
   *
   *     hull.paint(box([10, 0.1, 10]).move(0, 0.3, 0).color("#ffffff"))
   *
   * Or lays a picture on the surface (see `image` and `fromViews`):
   *
   *     kettle.paint(image("label.png", { from: [0, 0.1, 1], toward: [0, 0.1, 0], size: 0.08 }))
   *
   * Options instead of a number: `{ blend, cover }`. `cover: true` says a thin
   * region is meant to lie flat on the faces it paints (floor tape, a decal, a
   * stripe on a panel), so inspect does not warn that a slab of it lies along a face.
   */
  paint(region: Shape | Picture, blendOrOptions: number | { blend?: number; feather?: number; cover?: boolean } = 0): Shape {
    let blend = 0;
    let feather: number | undefined;
    let cover = false;
    if (typeof blendOrOptions === "number") blend = blendOrOptions;
    else if (typeof blendOrOptions === "object" && blendOrOptions !== null) {
      knownKeys("paint", blendOrOptions, ["blend", "feather", "cover"]);
      if (blendOrOptions.blend !== undefined) blend = num("paint", "blend", blendOrOptions.blend);
      if (blendOrOptions.feather !== undefined) feather = nonNeg("paint", "feather", blendOrOptions.feather);
      if (feather !== undefined && blend !== 0) fail("paint", "give blend (only the color fades) or feather (the whole look fades), not both");
      if (blendOrOptions.cover !== undefined) {
        if (typeof blendOrOptions.cover !== "boolean") fail("paint", `cover must be true or false, got ${JSON.stringify(blendOrOptions.cover)}`);
        cover = blendOrOptions.cover;
      }
    } else fail("paint", `the second argument is the blend (a number) or { blend, feather, cover }, got ${JSON.stringify(blendOrOptions)}`);
    if (isPicture(region)) {
      if (cover) fail("paint", "cover is for a painted region, not a picture");
      if (feather !== undefined) fail("paint", "a picture has no feather; it fades with the angle instead (fade)");
      if (blend !== 0) fail("paint", "a picture has no blend; it fades with the angle instead (fade)");
      const o = region.opts;
      const node: ShapeNode = { op: "picture", child: this.ir, views: region.views };
      if (o.region) node.region = o.region.ir;
      if (o.material) node.material = o.material;
      if (o.fade !== undefined) node.fade = o.fade;
      if (o.opacity !== undefined) node.opacity = o.opacity;
      if (o.roughness !== undefined) node.roughness = o.roughness;
      if (o.metallic !== undefined) node.metallic = o.metallic;
      if (o.space) node.space = o.space;
      return new Shape(node, this.pieceHint);
    }
    const [r] = shapes("paint", [region]);
    const node: ShapeNode = { op: "paint", child: this.ir, region: r! };
    if (blend !== 0) node.blend = nonNeg("paint", "blend", blend);
    if (feather !== undefined) node.feather = feather;
    if (cover) node.cover = true;
    return new Shape(node);
  }

  /** Makes the shape symmetric: whatever is on the + side of each axis also appears on the - side. */
  mirror(axes: Axes): Shape {
    if (!AXES.includes(axes)) fail("mirror", `axes must be one of ${AXES.join(", ")}, got ${JSON.stringify(axes)}`);
    return new Shape({ op: "mirror", child: this.ir, axes });
  }

  /** Repeats the shape on a grid centered at the origin. `count` is copies per axis (>= 1). */
  repeat(spacing: Vec3, count: Vec3): Shape {
    const c = vec3("repeat", "count", count);
    if (c.some((n) => !Number.isInteger(n) || n < 1)) fail("repeat", "count must be whole numbers >= 1");
    const s = vec3("repeat", "spacing", spacing);
    for (let i = 0; i < 3; i++) {
      if (c[i]! > 1 && s[i] === 0) {
        fail("repeat", `spacing along ${"xyz"[i]} is 0 with ${c[i]} copies, so they would all sit in one spot. Give a spacing, or use count 1 on that axis`);
      }
    }
    return new Shape({ op: "repeat", child: this.ir, spacing: s, count: c });
  }

  /**
   * Makes `count` copies around the Y axis, evenly spaced (360/count degrees apart).
   * Copy 0 is the shape where it already is, so move it away from the axis first:
   * `box(0.1).move(0.5, 0, 0).radialRepeat(8)`. Each copy should stay inside its own
   * wedge (360/count degrees wide, centered on the copy); parts reaching into a
   * neighbor's wedge get cut off there.
   */
  radialRepeat(count: number): Shape {
    const n = pos("radialRepeat", "count", count);
    if (!Number.isInteger(n)) fail("radialRepeat", `count must be a whole number, got ${n}`);
    return new Shape({ op: "radialRepeat", child: this.ir, count: n });
  }

  /**
   * Cuts the shape with a plane and keeps the side the normal points away from:
   * everything where dot(point, normal) > offset is removed. The normal need not be
   * unit length; `offset` is a distance along it from the origin.
   * `sphere(1).slice([0, 1, 0])` is the bottom half of a sphere.
   */
  slice(normal: Vec3, offset = 0): Shape {
    const n = vec3("slice", "normal", normal);
    if (n.every((v) => v === 0)) fail("slice", "normal must not be [0, 0, 0]");
    return new Shape({ op: "slice", child: this.ir, normal: n, offset: num("slice", "offset", offset) });
  }

  /** Soft push and pull: see `warp`. */
  warp(brushes: WarpBrush[]): Shape {
    return warp(this, brushes);
  }

  /** Twists around the Y axis by this many degrees per meter of height. */
  twist(degreesPerUnit: number): Shape {
    return new Shape({ op: "twist", child: this.ir, degreesPerUnit: num("twist", "degreesPerUnit", degreesPerUnit) });
  }

  /**
   * Bends along the X axis by this many degrees per meter. Positive values curl
   * both ends down toward -Y (an arch); negative values curl them up (a U).
   */
  bend(degreesPerUnit: number): Shape {
    return new Shape({ op: "bend", child: this.ir, degreesPerUnit: num("bend", "degreesPerUnit", degreesPerUnit) });
  }

  /**
   * Lays this shape on `target`'s top surface, following its ups and downs. Build
   * the shape as if the surface were a flat floor at y = 0 (a lace 2 mm above the
   * surface goes at y = 0.002); every point is raised by the surface's height under
   * it. `target` is only measured, not drawn: add it to the object as well. If the
   * target changes shape, this follows. `dir` is the way down (default [0, -1, 0]).
   */
  onSurface(target: Shape, opts: { dir?: Vec3 } = {}): Shape {
    const where = "onSurface";
    const [t] = shapes(where, [target]);
    knownKeys(where, opts, ["dir"]);
    const node: ShapeNode = { op: "onSurface", child: this.ir, target: t! };
    if (opts.dir !== undefined) node.dir = vec3(where, "dir", opts.dir);
    return new Shape(node, this.pieceHint);
  }

  /**
   * Moves this shape straight down (or along `dir`) until it touches `target`'s
   * surface, `gap` away (lifted first if it starts inside): a button, an eyelet or
   * a badge set on a curved part of the same object. With `align: true` it is first
   * turned around its middle so its up (+Y) stands square on the surface there.
   * `target` is only measured, not drawn.
   */
  dropOnto(target: Shape, opts: { dir?: Vec3; gap?: number; align?: boolean } = {}): Shape {
    const where = "dropOnto";
    const [t] = shapes(where, [target]);
    knownKeys(where, opts, ["dir", "gap", "align"]);
    const node: ShapeNode = { op: "dropOnto", child: this.ir, target: t! };
    if (opts.dir !== undefined) node.dir = vec3(where, "dir", opts.dir);
    if (opts.gap !== undefined) node.gap = num(where, "gap", opts.gap);
    if (opts.align) node.align = true;
    return new Shape(node, this.pieceHint);
  }

  /** Grows the surface outward by `radius`, rounding every edge. */
  round(radius: number): Shape {
    return new Shape({ op: "round", child: this.ir, radius: nonNeg("round", "radius", radius) });
  }

  /**
   * Hollows the shape, leaving a wall of `thickness` INSIDE the original surface
   * (the outside stays where it was). For a strap or band lying on top of a
   * surface, grow it first: `body.round(0.01).shell(0.01)`, then `intersect` with
   * the strip you want.
   */
  shell(thickness: number): Shape {
    return new Shape({ op: "shell", child: this.ir, thickness: pos("shell", "thickness", thickness) });
  }

  /**
   * Pushes the surface in and out with smooth noise. Bumps are about 1/frequency apart.
   * Any number works as `seed` (negative or with a fraction, say one made from a
   * position); different seeds give different bumps.
   */
  displace(amplitude: number, frequency: number, seed = 0): Shape {
    return new Shape({
      op: "displace",
      child: this.ir,
      amplitude: num("displace", "amplitude", amplitude),
      frequency: pos("displace", "frequency", frequency),
      // Whole numbers wrap into 0..2^32; a fraction changes the seed too.
      seed: (Math.floor(num("displace", "seed", seed)) + Math.round((seed % 1) * 1e6)) >>> 0,
    });
  }

  union(...others: Shape[]): Shape {
    return union(this, ...others);
  }
  /** The same as `union`: this shape with others added (as `Drawing.add`). */
  add(...others: Shape[]): Shape {
    return union(this, ...others);
  }
  smoothUnion(k: number, ...others: Shape[]): Shape {
    return smoothUnion(k, this, ...others);
  }
  subtract(...cuts: Shape[]): Shape {
    return subtract(this, ...cuts);
  }
  smoothSubtract(k: number, ...cuts: Shape[]): Shape {
    return smoothSubtract(k, this, ...cuts);
  }
  intersect(...others: Shape[]): Shape {
    return intersect(this, ...others);
  }
  smoothIntersect(k: number, ...others: Shape[]): Shape {
    return smoothIntersect(k, this, ...others);
  }
}

function shapes(where: string, list: unknown[]): ShapeNode[] {
  return list.map((s, i) => {
    if (!isShape(s)) fail(where, `argument ${i} is not a shape${notShapeHint(s)}`);
    return s.ir;
  });
}

/** Why a value given where a shape goes is something else, and what to do. */
function notShapeHint(x: unknown): string {
  if (x === undefined) return " (it is undefined: a helper that returns nothing, or a list index past the end?)";
  if (typeof x !== "object" || x === null) return ` (got ${JSON.stringify(x)})`;
  const k = (x as { kind?: unknown }).kind;
  if (k === "object")
    return ` but object "${(x as SceneObject).name}": shapes are joined into one object with union(...) or shape.add(...); objects go under another object with parent.add(child), or into a group with group(name, ...)`;
  if (x instanceof Drawing) return " but a drawing: turn it into a shape first with drawing.shape(depth)";
  if (Array.isArray(x)) return " but a list: spread it with ...list";
  return "";
}

function isShape(x: unknown): x is Shape {
  return typeof x === "object" && x !== null && (x as Shape).kind === "shape";
}

// ---- primitives ----

/** Options of `band`. */
export interface BandOptions {
  /** The axis the band's angles go around (it turns about this axis, a bone at `center` turning it). */
  axis: Vec3;
  /** A point on the axis (default [0, 0, 0]): the middle of the ball for an eyelid. */
  center?: Vec3;
  /** Where angle 0 points (default forward, +Z; up, +Y, for an axis along Z). */
  zero?: Vec3;
  /** The edges, in degrees from `zero`, turning the way a rotation about `axis` turns
   * (right hand: around +X, positive angles go from +Z down toward -Y, as `.rotate(a, 0, 0)`
   * turns). The band covers from `from` to `to`. Either a single angle, or `[along, degrees]`
   * points (along: meters from `center` along the axis) for an edge that curves: a lid
   * whose edge dips in the middle. */
  from: number | [number, number][];
  to: number | [number, number][];
  /** Meters: how thick the shell is. */
  thickness: number;
  /** Meters off the shape's surface where the shell starts (default 0: lying on it). */
  gap?: number;
  /** Meters: rounds the band's edges (up to half the thickness: a half-round edge). */
  round?: number;
  /** Only between these positions along the axis (meters from `center`). */
  span?: [number, number];
}

const angleSpec = (where: string, name: string, a: unknown): number | [number, number][] => {
  if (typeof a === "number") return num(where, name, a);
  if (!Array.isArray(a) || a.length === 0) fail(where, `${name} must be degrees, or a list of [along, degrees] points`);
  return (a as unknown[]).map((p, i) => {
    if (!Array.isArray(p) || p.length !== 2) fail(where, `${name}[${i}] must be [along, degrees]`);
    return [num(where, `${name}[${i}][0]`, p[0]), num(where, `${name}[${i}][1]`, p[1])] as [number, number];
  });
};

/**
 * A thin shell lying on `shape`'s surface, only over a range of angles around an axis:
 * an eyelid over an eyeball, a visor on a helmet, a beetle's shell, a strap round a ball.
 * On a ball whose middle is `center`, it stays flush with the ball however it is turned
 * about that middle, so put it on a bone whose head is there and turn it in a pose: a lid
 * closes and opens without bulging.
 *
 *     const lid = band(sphere(0.012), { axis: [1, 0, 0], from: -150, to: -15,
 *       thickness: 0.0015, gap: 0.0002, round: 0.0007 });
 */
export function band(shape: Shape, opts: BandOptions): Shape {
  const where = "band";
  const [child] = shapes(where, [shape]);
  if (typeof opts !== "object" || opts === null) fail(where, "options must be an object: { axis, from, to, thickness, center?, zero?, gap?, round?, span? }");
  knownKeys(where, opts, ["axis", "center", "zero", "from", "to", "thickness", "gap", "round", "span"]);
  const node: ShapeNode = {
    op: "band",
    child: child!,
    axis: vec3(where, "axis", opts.axis),
    from: angleSpec(where, "from", opts.from),
    to: angleSpec(where, "to", opts.to),
    thickness: pos(where, "thickness", opts.thickness),
  };
  if (opts.center !== undefined) node.center = vec3(where, "center", opts.center);
  if (opts.zero !== undefined) node.zero = vec3(where, "zero", opts.zero);
  if (opts.gap !== undefined) node.gap = num(where, "gap", opts.gap);
  if (opts.round !== undefined) node.round = nonNeg(where, "round", opts.round);
  if (opts.span !== undefined) {
    if (!Array.isArray(opts.span) || opts.span.length !== 2) fail(where, "span must be [from, to] along the axis");
    const sp = [num(where, "span[0]", opts.span[0]), num(where, "span[1]", opts.span[1])];
    if (!(sp[0]! < sp[1]!)) fail(where, "span must be [from, to] with from < to");
    node.span = sp;
  }
  return new Shape(node);
}

/**
 * One brush of `warp`. It acts inside a soft ball around `at` (`radius`: one
 * number, or one per axis for an egg shape, turned by `turn`): fully in the
 * middle, fading smoothly to nothing at the edge.
 *
 * - `{ kind: "move", at, radius, by: [x, y, z] }`: pushes the surface by `by`
 *   meters (in the middle). Keep `by` under about half the radius along it,
 *   or space folds over (`inspect` warns).
 * - `{ kind: "scale", at, radius, by: 0.8 }` (or `[x, y, z]`, along the
 *   brush's axes): makes what is inside bigger or smaller around `at`.
 * - `{ kind: "swell", at, radius, by: 0.003 }`: moves the surface out along
 *   its own normal by about `by` meters (in, if negative): fills a hollow or
 *   a dent, puffs a cheek.
 */
export type WarpBrush =
  | { kind: "move"; at: Vec3; radius: number | Vec3; by: Vec3; turn?: Vec3 }
  | { kind: "scale"; at: Vec3; radius: number | Vec3; by: number | Vec3; turn?: Vec3 }
  | { kind: "swell"; at: Vec3; radius: number | Vec3; by: number; turn?: Vec3 };

function warpBrush(where: string, b: unknown, i: number): WarpBrushIR {
  const w = `${where}: brush ${i}`;
  if (typeof b !== "object" || b === null || Array.isArray(b)) fail(w, "must be { kind, at, radius, by, turn? }");
  knownKeys(w, b, ["kind", "at", "radius", "by", "turn"]);
  const o = b as Record<string, unknown>;
  if (o.kind !== "move" && o.kind !== "scale" && o.kind !== "swell") fail(w, `kind must be "move", "scale" or "swell", got ${JSON.stringify(o.kind)}`);
  const radius = typeof o.radius === "number" ? pos(w, "radius", o.radius) : vec3(w, "radius", o.radius);
  if (Array.isArray(radius)) radius.forEach((r, k) => pos(w, `radius[${k}]`, r));
  let by: number | Vec3;
  if (o.kind === "move") by = vec3(w, "by (a move [x, y, z])", o.by);
  else if (o.kind === "swell") by = num(w, "by (meters out along the surface)", o.by);
  else {
    by = typeof o.by === "number" ? pos(w, "by", o.by) : vec3(w, "by", o.by);
    if (Array.isArray(by)) by.forEach((f, k) => pos(w, `by[${k}]`, f));
  }
  const out: WarpBrushIR = { kind: o.kind, at: vec3(w, "at", o.at), radius, by };
  if (o.turn !== undefined) out.turn = vec3(w, "turn", o.turn);
  return out;
}

/**
 * Soft push and pull, like a sculptor's soft move and inflate brushes: each
 * brush moves, scales or swells the surface inside a soft ball, fading out
 * smoothly, so the surface stays smooth (no seams, no bumps) and a mesh file's
 * painted look moves with it. Brushes act one after the other, each on what
 * the ones before made. Works on any shape and subtree (booleans, blends,
 * mesh files); give positions in the shape's own frame (before `.move()`).
 *
 *     const face = meshShape("boy.glb").warp([
 *       { kind: "scale", at: [0, 0.5, 0.21], radius: [0.04, 0.035, 0.05], by: 0.8 },  // smaller nose
 *       { kind: "swell", at: [0.09, 0.47, 0.17], radius: 0.05, by: 0.004 },          // fuller cheek
 *     ]);
 *
 * Place other parts (eyes, lids, bones, hair guides) where the warp takes their
 * spot with `warpPoint(face, p)` (and turn directions with `warpVector`).
 */
export function warp(shape: Shape, brushes: WarpBrush[]): Shape {
  const where = "warp";
  const [child] = shapes(where, [shape]);
  if (!Array.isArray(brushes)) fail(where, "brushes must be a list of { kind, at, radius, by, turn? }");
  return new Shape({ op: "warp", child: child!, brushes: brushes.map((b, i) => warpBrush(where, b, i)) }, shape.pieceHint);
}

/** The brushes of a warp: given, or found in a warped shape (under names,
 * materials, colors and paint). */
function brushesOf(where: string, w: Shape | WarpBrush[]): WarpBrushIR[] {
  if (Array.isArray(w)) return w.map((b, i) => warpBrush(where, b, i));
  if (!isShape(w)) fail(where, "expected a warped shape (shape.warp(...)) or a list of brushes");
  let n: ShapeNode = w.ir;
  while (n.op !== "warp") {
    if ((n.op === "material" || n.op === "color" || n.op === "paint") && n.child) n = n.child as ShapeNode;
    else fail(where, `expected a warped shape (shape.warp(...)), got a ${n.op}: pass the shape warp() returned, before moving it`);
  }
  return n.brushes as WarpBrushIR[];
}

/** A brush's turn as a matrix (columns: its axes in the shape's frame), as the engine turns (X, then Y, then Z). */
function turnMatrix(t: Vec3 | undefined): number[] {
  const [ax, ay, az] = (t ?? [0, 0, 0]).map((d) => (d * Math.PI) / 180) as Vec3;
  const [cx, sx, cy, sy, cz, sz] = [Math.cos(ax), Math.sin(ax), Math.cos(ay), Math.sin(ay), Math.cos(az), Math.sin(az)];
  // Rz * Ry * Rx, row-major.
  return [
    cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx,
    sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx,
    -sy, cy * sx, cy * cx,
  ];
}

/** Where one brush sends a point, and how it stretches space there (row-major 3x3). */
function brushStep(b: WarpBrushIR, q: Vec3): { p: Vec3; j: number[] } {
  const R = turnMatrix(b.turn);
  const r: Vec3 = typeof b.radius === "number" ? [b.radius, b.radius, b.radius] : b.radius;
  const d: Vec3 = [q[0] - b.at[0], q[1] - b.at[1], q[2] - b.at[2]];
  // Into the brush's axes: u = R^T d.
  const u: Vec3 = [0, 1, 2].map((i) => R[i]! * d[0] + R[3 + i]! * d[1] + R[6 + i]! * d[2]) as Vec3;
  const n: Vec3 = [u[0] / r[0], u[1] / r[1], u[2] / r[2]];
  const s2 = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
  const id = [1, 0, 0, 0, 1, 0, 0, 0, 1];
  if (s2 >= 1 || b.kind === "swell") return { p: [...q] as Vec3, j: id };
  const s = Math.sqrt(s2);
  const w = 1 - s * s * s * (10 + s * (6 * s - 15));
  const k = -30 * s * (1 - s) * (1 - s);
  const gu: Vec3 = [(n[0] / r[0]) * k, (n[1] / r[1]) * k, (n[2] / r[2]) * k];
  // Back to the shape's frame: g = R gu.
  const g: Vec3 = [0, 1, 2].map((i) => R[3 * i]! * gu[0] + R[3 * i + 1]! * gu[1] + R[3 * i + 2]! * gu[2]) as Vec3;
  if (b.kind === "move") {
    const v = b.by as Vec3;
    const j = id.map((x, idx) => x + v[Math.floor(idx / 3)]! * g[idx % 3]!);
    return { p: [q[0] + v[0] * w, q[1] + v[1] * w, q[2] + v[2] * w], j };
  }
  const f: Vec3 = typeof b.by === "number" ? [b.by, b.by, b.by] : (b.by as Vec3);
  const e: Vec3 = [f[0] - 1, f[1] - 1, f[2] - 1];
  const u2: Vec3 = [u[0] * (1 + e[0] * w), u[1] * (1 + e[1] * w), u[2] * (1 + e[2] * w)];
  const p: Vec3 = [0, 1, 2].map((i) => b.at[i]! + R[3 * i]! * u2[0] + R[3 * i + 1]! * u2[1] + R[3 * i + 2]! * u2[2]) as Vec3;
  // In brush axes: L = diag(1 + e w) + (e u) gu^T; in the shape's frame R L R^T.
  const L = [0, 1, 2].flatMap((i) => [0, 1, 2].map((jj) => (i === jj ? 1 + e[i]! * w : 0) + e[i]! * u[i]! * gu[jj]!));
  const RL = [0, 1, 2].flatMap((i) => [0, 1, 2].map((jj) => R[3 * i]! * L[jj]! + R[3 * i + 1]! * L[3 + jj]! + R[3 * i + 2]! * L[6 + jj]!));
  const j = [0, 1, 2].flatMap((i) => [0, 1, 2].map((jj) => RL[3 * i]! * R[3 * jj]! + RL[3 * i + 1]! * R[3 * jj + 1]! + RL[3 * i + 2]! * R[3 * jj + 2]!));
  return { p, j };
}

/**
 * Where a warp sends the point `p` (in the warped shape's own frame, before any
 * `.move()`): put eyes, lids, bones, hair guides where the slider changes take
 * the spot they belong to.
 *
 *     const face = boy.warp(brushes);
 *     const eye = warpPoint(face, [0.067, 0.552, 0.129]);
 *
 * `w` is the shape `warp()` returned (under `.material()`/`.color()`/`.paint()`
 * is fine) or the list of brushes. Swells move no points (they push the surface
 * along its normal), so a point on a swollen spot stays where it is.
 */
export function warpPoint(w: Shape | WarpBrush[], p: Vec3): Vec3 {
  const where = "warpPoint";
  let q = vec3(where, "p", p);
  for (const b of brushesOf(where, w)) q = brushStep(b, q).p;
  return q;
}

/**
 * How a warp turns and stretches a small arrow `v` that starts at `p` (both in
 * the shape's own frame): the arrow after the warp. Normalize it for a
 * direction (a bone's axis, the way an eye looks); its length says how much
 * the warp stretched space along it.
 */
export function warpVector(w: Shape | WarpBrush[], p: Vec3, v: Vec3): Vec3 {
  const where = "warpVector";
  let q = vec3(where, "p", p);
  let a = vec3(where, "v", v);
  for (const b of brushesOf(where, w)) {
    const { p: next, j } = brushStep(b, q);
    a = [0, 1, 2].map((i) => j[3 * i]! * a[0] + j[3 * i + 1]! * a[1] + j[3 * i + 2]! * a[2]) as Vec3;
    q = next;
  }
  return a;
}

export function sphere(radius: number): Shape {
  return new Shape({ op: "sphere", radius: pos("sphere", "radius", radius) });
}

/** Box with full size [width, height, depth] (or one number for a cube). `round` rounds the edges. */
export function box(size: number | Vec3, round = 0): Shape {
  const s = typeof size === "number" ? ([size, size, size] as Vec3) : vec3("box", "size", size);
  s.forEach((v, i) => pos("box", ["width", "height", "depth"][i]!, v));
  return new Shape({ op: "box", size: s, round: nonNeg("box", "round", round) });
}

/** Cylinder along Y. */
export function cylinder(radius: number, height: number, round = 0): Shape {
  return new Shape({
    op: "cylinder",
    radius: pos("cylinder", "radius", radius),
    height: pos("cylinder", "height", height),
    round: nonNeg("cylinder", "round", round),
  });
}

/**
 * Rounded line segment from `from` to `to`. With `radiusEnd`, it tapers: `radius` at
 * `from`, `radiusEnd` at `to` (0 for a rounded point), with straight sides between
 * two ball ends. Good for limbs, horns, tails.
 */
export function capsule(from: Vec3, to: Vec3, radius: number, radiusEnd?: number): Shape {
  const ir: ShapeNode = {
    op: "capsule",
    from: vec3("capsule", "from", from),
    to: vec3("capsule", "to", to),
    radius: pos("capsule", "radius", radius),
  };
  if (radiusEnd !== undefined) ir.radiusEnd = nonNeg("capsule", "radiusEnd", radiusEnd);
  return new Shape(ir);
}

/** Capped cone along Y. Either radius may be 0 for a pointed tip. */
export function cone(bottomRadius: number, topRadius: number, height: number): Shape {
  const b = nonNeg("cone", "bottomRadius", bottomRadius);
  const t = nonNeg("cone", "topRadius", topRadius);
  if (b === 0 && t === 0) fail("cone", "at least one radius must be > 0");
  return new Shape({ op: "cone", bottomRadius: b, topRadius: t, height: pos("cone", "height", height) });
}

/**
 * Torus lying in the XZ plane (a ring around the Y axis). With `arcDegrees` below
 * 360, only part of the ring, with round ends: the arc is centered on +Z and spans
 * arcDegrees/2 to each side. `torus(0.5, 0.05, 180).rotate(-90, 0, 0)` is an
 * upright arch (a handle) over the origin.
 */
export function torus(majorRadius: number, minorRadius: number, arcDegrees?: number): Shape {
  const ir: ShapeNode = {
    op: "torus",
    majorRadius: pos("torus", "majorRadius", majorRadius),
    minorRadius: pos("torus", "minorRadius", minorRadius),
  };
  if (arcDegrees !== undefined) {
    const a = pos("torus", "arcDegrees", arcDegrees);
    if (a > 360) fail("torus", `arcDegrees must be at most 360, got ${a}`);
    ir.arcDegrees = a;
  }
  return new Shape(ir);
}

/**
 * A flat outline extruded into a slab. `points` are the corners of a closed polygon
 * (either direction around; it must not cross itself). `round` rounds the front and
 * back rims without growing the shape (the outline's own corners stay sharp; use
 * `.round(r)` to round everything).
 *
 * `axis` is the direction the slab runs (it spans -depth/2 to +depth/2 along it), and
 * says what the points mean:
 * - "z" (default): points are [x, y], the outline seen from the front.
 * - "y": points are [x, z], the outline seen from above (a floor plan).
 * - "x": points are [z, y], the outline seen from the side (a car's profile).
 */
export function extrude(points: Vec2[], depth: number, round = 0, axis: "x" | "y" | "z" = "z"): Shape {
  const s = new Shape({
    op: "extrude",
    points: (curveCrossing("extrude", points), polygon("extrude", points)),
    depth: pos("extrude", "depth", depth),
    round: nonNeg("extrude", "round", round),
  });
  switch (axis) {
    case "z":
      return s;
    // (x, y, 0) -> (x, 0, y)
    case "y":
      return s.rotate(90, 0, 0);
    // (x, y, 0) -> (0, y, x)
    case "x":
      return s.rotate(0, -90, 0);
    default:
      fail("extrude", `axis must be "x", "y" or "z", got ${JSON.stringify(axis)}`);
  }
}

/**
 * A slice of a round cake: `degrees` wide around the Y axis, centered on +X, from the
 * axis out to `radius`, `height` tall and centered on y = 0. For stripes and segments
 * around something round (balloon gores, dial marks, a pie chart): paint with it, or
 * cut or intersect with it. Turn it with `.rotate(0, angle, 0)`.
 */
export function wedge(degrees: number, radius: number, height: number): Shape {
  const a = pos("wedge", "degrees", degrees);
  if (a >= 360) fail("wedge", `degrees must be less than 360, got ${a} (use a cylinder for a full turn)`);
  const r = pos("wedge", "radius", radius);
  const h = pos("wedge", "height", height);
  const n = Math.max(2, Math.ceil(a / 3));
  const pts: Vec2[] = [[0, 0]];
  for (let i = 0; i <= n; i++) {
    const t = ((-a / 2 + (a * i) / n) * Math.PI) / 180;
    pts.push([r * Math.cos(t), r * Math.sin(t)]);
  }
  return extrude(pts, h, 0, "y");
}

/**
 * A lathe: spins a closed outline around the Y axis. `points` are [radius, height]
 * corners (radius >= 0) of a polygon that must not cross itself. Corners on the
 * axis (radius 0) close the solid there: `revolve([[0, 0], [0.3, 0], [0.1, 0.5], [0, 0.5]])`
 * is a solid vase-like plug; a profile away from the axis makes a ring.
 *
 * `smooth: true` turns the corners into a smooth curve through every point (a vase
 * or bottle from a few points). Edges along the axis stay straight.
 */
export function revolve(points: Vec2[], options: { smooth?: boolean } = {}): Shape {
  let pts = polygon("revolve", points);
  pts.forEach((p, i) => {
    if (p[0] < 0) fail("revolve", `points[${i}] has radius ${p[0]} < 0 (points are [radius, height])`);
  });
  if (options.smooth) pts = smoothOutline(pts, true);
  return new Shape({ op: "revolve", points: pts });
}

/**
 * A shape with `sides` flat faces around the Y axis, `height` tall and centered on the
 * origin: straight when the radii match (a hexagonal nut), tapered when they differ (an
 * octagonal windmill tower), pointed when one is 0 (a pyramid, a gem's point). Radii go
 * to the corners; one face looks toward +Z.
 */
export function prism(sides: number, bottomRadius: number, topRadius: number, height: number): Shape {
  if (!Number.isInteger(sides) || sides < 3 || sides > 64) fail("prism", `sides must be a whole number from 3 to 64, got ${sides}`);
  // One radius may be 0: a pyramid, or a cut gem's point.
  const r0 = nonNeg("prism", "bottomRadius", bottomRadius);
  const r1 = nonNeg("prism", "topRadius", topRadius);
  if (r0 === 0 && r1 === 0) fail("prism", "bottomRadius and topRadius cannot both be 0");
  const h = pos("prism", "height", height);
  const c = Math.cos(Math.PI / sides);
  // Distance from the axis to a face, at the bottom and the top.
  const [a0, a1] = [r0 * c, r1 * c];
  const lean = (a1 - a0) / h;
  let shape = cylinder(Math.max(r0, r1) * 1.5, h);
  for (let i = 0; i < sides; i++) {
    const t = Math.PI / 2 + (i * 2 * Math.PI) / sides;
    // Keep dot(p.xz, d) <= a0 + lean * (y + h / 2).
    shape = shape.slice([Math.cos(t), -lean, Math.sin(t)], (a0 + (lean * h) / 2) / Math.hypot(1, lean));
  }
  return shape;
}

/**
 * The outline of a rectangle `width` x `height` centered on the origin, with corners
 * rounded by `radius` (0 for sharp corners): `extrude(roundRect(0.14, 0.08, 0.02), 0.03)`
 * is a camera body or a phone. The outline's corners are rounded; the slab's front
 * and back rims are not (use extrude's `round` for those).
 */
export function roundRect(width: number, height: number, radius = 0): Vec2[] {
  const w = pos("roundRect", "width", width) / 2;
  const h = pos("roundRect", "height", height) / 2;
  const r = Math.min(nonNeg("roundRect", "radius", radius), w, h);
  if (r === 0) return [[-w, -h], [w, -h], [w, h], [-w, h]];
  const pts: Vec2[] = [];
  const steps = 8;
  const corners: [number, number, number][] = [[w - r, -h + r, -90], [w - r, h - r, 0], [-w + r, h - r, 90], [-w + r, -h + r, 180]];
  for (const [cx, cy, start] of corners) {
    for (let i = 0; i <= steps; i++) {
      const a = ((start + (90 * i) / steps) * Math.PI) / 180;
      pts.push([cx + r * Math.cos(a), cy + r * Math.sin(a)]);
    }
  }
  // Drop repeated points where a radius fills a whole side.
  return pts.filter((p, i) => {
    const q = pts[(i + 1) % pts.length]!;
    return Math.hypot(p[0] - q[0], p[1] - q[1]) > 1e-9;
  });
}

export interface OffsetOptions {
  /**
   * How corners that open up are filled: "miter" (default) keeps them sharp, the
   * two moved sides meeting where they cross; "round" puts an arc around them.
   */
  join?: "miter" | "round";
  /**
   * With "miter": the furthest a sharp corner's tip may reach, in multiples of the
   * distance (default 4). A sharper corner is cut flat there.
   */
  miterLimit?: number;
  /**
   * The outline is a `revolve` profile ([radius, height]): sides lying on the axis
   * (radius 0) stay on it, and nothing goes past it. So the inside of a bottle's
   * profile is still a solid that closes on the axis, not a ring.
   */
  lathe?: boolean;
}

/**
 * The outline moved outward by `distance` (a negative distance moves it inward):
 * every side shifts that far along its normal, like a wall of even thickness.
 * `offsetOutline(body, -0.002)` is the inside of a glass `body`, the wall 2 mm
 * thick everywhere, also around shoulders and necks, where a scaled-down copy
 * would make the wall thin on one side and thick on another. Works on outlines
 * that bend both ways; where moving inward makes a part vanish (a neck thinner
 * than twice the distance) it is cut away, and if the outline splits in two the
 * larger piece is kept. For a `revolve` profile pass `{ lathe: true }`.
 *
 *     const body = revolve(curve(pts)) // or your own profile
 *     const inner = offsetOutline(pts, -wall, { lathe: true })
 */
export function offsetOutline(points: Vec2[], distance: number, opts: OffsetOptions = {}): Vec2[] {
  const where = "offsetOutline";
  knownKeys(where, opts, ["join", "miterLimit", "lathe"]);
  const d = num(where, "distance", distance);
  const join = opts.join ?? "miter";
  if (join !== "miter" && join !== "round") fail(where, `join must be "miter" or "round", got ${JSON.stringify(join)}`);
  const limit = opts.miterLimit === undefined ? 4 : pos(where, "miterLimit", opts.miterLimit);
  if (limit < 1) fail(where, `miterLimit must be at least 1, got ${limit}`);
  let pts = polygon(where, points).filter((p, i, a) => {
    const q = a[(i + 1) % a.length]!;
    return p[0] !== q[0] || p[1] !== q[1];
  });
  if (opts.lathe) pts.forEach((p, i) => p[0] < 0 && fail(where, `points[${i}] has radius ${p[0]} < 0 (with lathe, points are [radius, height])`));
  if (d === 0) return pts.map((p) => [p[0], p[1]]);
  // Work counterclockwise, so the outward normal of a side (a -> b) is (dy, -dx).
  const area = signedArea(pts);
  const ccw = area > 0;
  if (!ccw) pts = [...pts].reverse();
  const n = pts.length;
  let size = 0;
  for (const p of pts) size = Math.max(size, Math.abs(p[0] - pts[0]![0]), Math.abs(p[1] - pts[0]![1]));
  const eps = size * 1e-9;
  const onAxis = (i: number) => !!opts.lathe && Math.abs(pts[i]![0]) <= eps && Math.abs(pts[(i + 1) % n]![0]) <= eps;
  // Side i runs from pts[i] to pts[i + 1].
  const sides = pts.map((a, i) => {
    const b = pts[(i + 1) % n]!;
    const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
    const t: Vec2 = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
    return { t, nrm: [t[1], -t[0]] as Vec2, d: onAxis(i) ? 0 : d };
  });
  const out: Vec2[] = [];
  const arcStep = (8 * Math.PI) / 180;
  for (let i = 0; i < n; i++) {
    const v = pts[i]!;
    const A = sides[(i + n - 1) % n]!;
    const B = sides[i]!;
    const pa: Vec2 = [v[0] + A.nrm[0] * A.d, v[1] + A.nrm[1] * A.d];
    const pb: Vec2 = [v[0] + B.nrm[0] * B.d, v[1] + B.nrm[1] * B.d];
    const cross = A.t[0] * B.t[1] - A.t[1] * B.t[0];
    const dot = A.t[0] * B.t[0] + A.t[1] * B.t[1];
    if (Math.abs(cross) < 1e-9 && dot > 0) {
      // Straight on: the two moved sides line up.
      out.push([(pa[0] + pb[0]) / 2, (pa[1] + pb[1]) / 2]);
      continue;
    }
    // The moved sides open a gap here (an outer corner when growing, an inner one
    // when shrinking) unless one of them stays put (a side on the axis).
    const gap = cross * d > 0 && A.d !== 0 && B.d !== 0;
    if (gap && join === "round") {
      const a0 = Math.atan2(A.nrm[1], A.nrm[0]);
      let sweep = Math.atan2(B.nrm[1], B.nrm[0]) - a0;
      while (sweep > Math.PI) sweep -= 2 * Math.PI;
      while (sweep < -Math.PI) sweep += 2 * Math.PI;
      const k = Math.max(1, Math.ceil(Math.abs(sweep) / arcStep));
      const r = Math.abs(d);
      const sgn = Math.sign(d);
      for (let j = 0; j <= k; j++) {
        const a = a0 + (sweep * j) / k;
        out.push([v[0] + sgn * r * Math.cos(a), v[1] + sgn * r * Math.sin(a)]);
      }
      continue;
    }
    // Where the two moved sides cross: pa + A.t * s.
    const s = Math.abs(cross) < 1e-12 ? 0 : ((pb[0] - pa[0]) * B.t[1] - (pb[1] - pa[1]) * B.t[0]) / cross;
    const m: Vec2 = [pa[0] + A.t[0] * s, pa[1] + A.t[1] * s];
    const reach = Math.hypot(m[0] - v[0], m[1] - v[1]);
    if (gap && reach > limit * Math.abs(d)) {
      // Too sharp: cut the tip flat at the limit.
      const mid: Vec2 = [(A.nrm[0] + B.nrm[0]) / 2, (A.nrm[1] + B.nrm[1]) / 2];
      const ml = Math.hypot(mid[0], mid[1]) || 1;
      const u: Vec2 = [mid[0] / ml, mid[1] / ml]; // toward the tip, for d > 0
      const sg = Math.sign(d);
      const c: Vec2 = [v[0] + u[0] * sg * limit * Math.abs(d), v[1] + u[1] * sg * limit * Math.abs(d)];
      // The flat cut runs across u through c; meet each moved side there.
      const hit = (p: Vec2, t: Vec2): Vec2 => {
        const den = t[0] * u[0] + t[1] * u[1];
        const k = Math.abs(den) < 1e-12 ? 0 : ((c[0] - p[0]) * u[0] + (c[1] - p[1]) * u[1]) / den;
        return [p[0] + t[0] * k, p[1] + t[1] * k];
      };
      out.push(hit(pa, A.t), hit(pb, B.t));
      continue;
    }
    if (!gap && Math.abs(cross) < 1e-9) {
      // A side doubling back on itself: both moved ends, in order.
      out.push(pa, pb);
      continue;
    }
    out.push(m);
  }
  let res = untangle(out);
  if (opts.lathe) res = clipAxis(res);
  if (res.length < 3 || Math.abs(signedArea(res)) <= 1e-12 * size * size)
    fail(where, `moving the outline by ${d} leaves nothing (it is thinner than ${2 * Math.abs(d)} everywhere)`);
  return ccw ? res : res.reverse();
}

function signedArea(pts: readonly Vec2[]): number {
  let a = 0;
  pts.forEach((p, i) => {
    const q = pts[(i + 1) % pts.length]!;
    a += p[0] * q[1] - q[0] * p[1];
  });
  return a / 2;
}

/**
 * A counterclockwise outline with its knots cut out: where it crosses itself, the
 * loop between the crossings is dropped when it runs clockwise (the swallowtail an
 * inward move makes at a tight inner bend); when both parts run counterclockwise
 * (the outline pinched in two) the larger one stays.
 */
function untangle(input: Vec2[]): Vec2[] {
  let pts = input.filter((p, i) => {
    const q = input[(i + 1) % input.length]!;
    return Math.hypot(p[0] - q[0], p[1] - q[1]) > 0;
  });
  const hit = (a: Vec2, b: Vec2, c: Vec2, e: Vec2): Vec2 | null => {
    const r: Vec2 = [b[0] - a[0], b[1] - a[1]];
    const q: Vec2 = [e[0] - c[0], e[1] - c[1]];
    const den = r[0] * q[1] - r[1] * q[0];
    if (den === 0) return null;
    const t = ((c[0] - a[0]) * q[1] - (c[1] - a[1]) * q[0]) / den;
    const u = ((c[0] - a[0]) * r[1] - (c[1] - a[1]) * r[0]) / den;
    // A touch at a corner counts too (each side owns its start, not its end).
    if (t < -1e-12 || t >= 1 - 1e-12 || u < -1e-12 || u >= 1 - 1e-12) return null;
    return [a[0] + r[0] * t, a[1] + r[1] * t];
  };
  for (let guard = 0; guard < 10000; guard++) {
    const n = pts.length;
    if (n < 3) return pts;
    let found = false;
    outer: for (let i = 0; i < n; i++) {
      const a = pts[i]!;
      const b = pts[(i + 1) % n]!;
      for (let j = i + 2; j < n; j++) {
        if (i === 0 && j === n - 1) continue; // neighbors around the end
        const x = hit(a, b, pts[j]!, pts[(j + 1) % n]!);
        if (!x) continue;
        // Two loops: x, pts[i+1..j] and x, pts[j+1..i].
        const inner: Vec2[] = [x, ...pts.slice(i + 1, j + 1)];
        const rest: Vec2[] = [x, ...pts.slice(j + 1), ...pts.slice(0, i + 1)];
        const ai = signedArea(inner);
        const ar = signedArea(rest);
        pts = ai <= 0 ? rest : ar <= 0 ? inner : ai >= ar ? inner : rest;
        pts = pts.filter((p, k) => {
          const q = pts[(k + 1) % pts.length]!;
          return Math.hypot(p[0] - q[0], p[1] - q[1]) > 0;
        });
        found = true;
        break outer;
      }
    }
    if (!found) return pts;
  }
  return pts;
}

/** A revolve profile cut off at the axis: only radius >= 0 stays. */
function clipAxis(pts: Vec2[]): Vec2[] {
  const out: Vec2[] = [];
  pts.forEach((p, i) => {
    const q = pts[(i + 1) % pts.length]!;
    if (p[0] >= 0) out.push(p[0] === 0 ? [0, p[1]] : p);
    if ((p[0] < 0) !== (q[0] < 0) && p[0] !== 0 && q[0] !== 0) {
      const t = p[0] / (p[0] - q[0]);
      out.push([0, p[1] + (q[1] - p[1]) * t]);
    }
  });
  return out.filter((p, i) => {
    const q = out[(i + 1) % out.length]!;
    return p[0] !== q[0] || p[1] !== q[1];
  });
}

/**
 * A repeatable random number maker: `const rnd = random(7)`, then each `rnd()` is a
 * number from 0 up to (not including) 1. The same seed always gives the same
 * numbers, so a model with scattered pebbles or leaves looks the same every build.
 * `rnd(a, b)` gives a number from a to b.
 */
export function random(seed = 1): (a?: number, b?: number) => number {
  // mulberry32
  let t = (Math.floor(num("random", "seed", seed)) >>> 0) + 0x6d2b79f5;
  return (a = 0, b = 1) => {
    t = (t + 0x6d2b79f5) >>> 0;
    let x = t;
    x = Math.imul(x ^ (x >>> 15), x | 1);
    x ^= x + Math.imul(x ^ (x >>> 7), x | 61);
    const u = ((x ^ (x >>> 14)) >>> 0) / 4294967296;
    return a + (b - a) * u;
  };
}

/** Hidden on a curve()'s points: the written point each one follows. */
const CURVE_FROM = Symbol("curveFrom");

/**
 * A smooth closed curve through the points of an outline, as many points as it
 * takes to look round (more where it bends). Use it anywhere an outline goes:
 * `extrude(curve([[0, 0], [1, 0.2], [1.2, 1], [0.2, 0.8]]), 0.1)` is a smooth
 * pebble-shaped slab, and a few points along a hull or a wing make a clean side
 * outline. The curve passes through every point; put two points close together for
 * a tight bend.
 *
 * `step` is how many degrees the curve may turn between two of its points (default
 * 3, about 120 points around a full loop). Every point costs build time, so for many
 * small pieces (feathers, leaves, scales) use 6 to 10; for a big smooth surface
 * seen close up, 1.5.
 */
export function curve(points: Vec2[], options: { step?: number } = {}): Vec2[] {
  knownKeys("curve", options, ["step"]);
  const step = options.step === undefined ? 3 : pos("curve", "step", options.step);
  if (step > 45) fail("curve", `step must be at most 45 degrees, got ${step}`);
  const from: number[] = [];
  const out = smoothOutline(polygon("curve", points), false, step, from);
  // Which written point each curve point follows, to say where it went wrong in
  // the written points (an outline that crosses itself after the curve swung out).
  Object.defineProperty(out, CURVE_FROM, { value: from, enumerable: false });
  return out;
}


/**
 * An outline made with curve() that crosses itself: says between which written
 * points, as the engine can only count the curve's own points.
 */
function curveCrossing(where: string, points: unknown): void {
  const from = (points as { [CURVE_FROM]?: number[] } | null)?.[CURVE_FROM];
  if (!from || !Array.isArray(points) || points.length > 2000 || from.length !== points.length) return;
  const p = points as Vec2[];
  const n = p.length;
  const orient = (a: Vec2, b: Vec2, c: Vec2) => Math.sign((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]));
  const written = Math.max(...from) + 1;
  for (let i = 0; i < n; i++) {
    for (let j = i + 2; j < n; j++) {
      if (i === 0 && j === n - 1) continue;
      const [a, b, c, d] = [p[i]!, p[(i + 1) % n]!, p[j]!, p[(j + 1) % n]!];
      if (orient(a, b, c) * orient(a, b, d) < 0 && orient(c, d, a) * orient(c, d, b) < 0) {
        const [x, y] = [from[i]!, from[j]!];
        const span = (k: number) => `${k} and ${(k + 1) % written}`;
        const r = (v: number) => +v.toFixed(4);
        fail(
          where,
          `the outline crosses itself after curve(): the curve between your points ${span(x)} meets the curve between your points ${span(y)}, near [${r(a[0])}, ${r(a[1])}] (points counted from 0 as written). ` +
            "A curve swings out past the straight lines between its points: move those points apart, add a point between them, or put two points close together for a tight bend",
        );
      }
    }
  }
}

/**
 * The native program's own versions of a few hot loops, when the library runs
 * inside it (they give the same bits as the TypeScript ones below).
 */
const NATIVE = (globalThis as { [k: symbol]: unknown })[Symbol.for("codeto3d.native")] as
  | { curveSpan?: typeof curveSpan }
  | undefined;

/**
 * The points one piece of a curve() keeps, from p1 to p2 (both left out), as
 * x, y, x, y...: the centripetal Catmull-Rom piece through q = p0..p3 (knots 0,
 * t1, t2, t3) sampled finely, and of those only the points needed so no straight
 * piece turns more than `maxTurn` (radians). `walls` (axis, value, side, three
 * numbers each) are flat lines the piece must not cross; `lathe` keeps x >= 0.
 * The native program has the same loop in Rust (js/mod.rs, curve_span).
 */
function curveSpan(q: number[], t1: number, t2: number, t3: number, walls: number[], lathe: boolean, maxTurn: number): number[] {
  const [x0, y0, x1, y1, x2, y2, x3, y3] = q as [number, number, number, number, number, number, number, number];
  const steps = 256;
  const fx = new Array<number>(steps + 1);
  const fy = new Array<number>(steps + 1);
  fx[0] = x1;
  fy[0] = y1;
  for (let k = 1; k < steps; k++) {
    const t = t1 + ((t2 - t1) * k) / steps;
    // Barry-Goldman: three lerps, two, then one (each (t - ta) / (tb - ta)).
    const wa1 = (t - 0) / (t1 - 0), wa2 = (t - t1) / (t2 - t1), wa3 = (t - t2) / (t3 - t2);
    const a1x = x0 + (x1 - x0) * wa1, a1y = y0 + (y1 - y0) * wa1;
    const a2x = x1 + (x2 - x1) * wa2, a2y = y1 + (y2 - y1) * wa2;
    const a3x = x2 + (x3 - x2) * wa3, a3y = y2 + (y3 - y2) * wa3;
    const wb1 = (t - 0) / (t2 - 0), wb2 = (t - t1) / (t3 - t1);
    const b1x = a1x + (a2x - a1x) * wb1, b1y = a1y + (a2y - a1y) * wb1;
    const b2x = a2x + (a3x - a2x) * wb2, b2y = a2y + (a3y - a2y) * wb2;
    const wc = (t - t1) / (t2 - t1);
    const c = [b1x + (b2x - b1x) * wc, b1y + (b2y - b1y) * wc];
    for (let w = 0; w < walls.length; w += 3) {
      const ax = walls[w]!, v = walls[w + 1]!, side = walls[w + 2]!;
      if ((c[ax]! - v) * side < 0) c[ax] = v;
    }
    fx[k] = lathe ? Math.max(0, c[0]!) : c[0]!;
    fy[k] = c[1]!;
  }
  fx[steps] = x2;
  fy[steps] = y2;
  const dir = (a: number, b: number) => Math.atan2(fy[b]! - fy[a]!, fx[b]! - fx[a]!);
  const turn = (x: number, y: number) => Math.abs(Math.atan2(Math.sin(y - x), Math.cos(y - x)));
  const kept: number[] = [];
  let last = 0;
  let first = dir(0, 1); // from the last kept point to the next one
  for (let k = 2; k <= steps; k++) {
    // Would a straight piece from the last kept point to k miss the turn at k-1?
    const here = dir(k - 1, k);
    if (turn(dir(last, k - 1), here) > maxTurn || turn(first, here) > maxTurn) {
      kept.push(fx[k - 1]!, fy[k - 1]!);
      last = k - 1;
      first = here;
    }
  }
  return kept;
}

/**
 * A closed outline turned into a smooth curve through its points (centripetal
 * Catmull-Rom). With `lathe` (a revolve profile): edges with both ends on the axis
 * (radius 0) stay straight, the curve leaves the axis at a right angle (no dent at
 * the pole), and it never crosses the axis. The curve is drawn as short straight
 * pieces, more where it bends: each piece turns at most `stepDegrees` (1.5 for
 * revolve, so the facets do not show in the shading).
 */
/** Two outline points at the same height or the same x (but not the same point). */
function flatEdge(a: Vec2, b: Vec2): boolean {
  return (a[0] === b[0]) !== (a[1] === b[1]);
}

/**
 * A stand-in for `far` (the far end of the flat edge `far`-`p`), placed so the
 * curve through `p` toward `q` leaves `p` along the flat edge: `q` mirrored across
 * the line through `p` at a right angle to the edge. If that would turn the curve
 * back on itself, `far` stays.
 */
function alongFlat(far: Vec2, p: Vec2, q: Vec2): Vec2 {
  const ax = far[1] === p[1] ? 0 : 1; // the axis the edge runs along
  const m: Vec2 = [q[0], q[1]];
  m[ax] = 2 * p[ax] - q[ax];
  return Math.sign(p[ax] - m[ax]) === Math.sign(p[ax] - far[ax]) ? m : far;
}

function smoothOutline(pts: Vec2[], lathe: boolean, stepDegrees = 1.5, from?: number[]): Vec2[] {
  const n = pts.length;
  const at = (i: number) => pts[((i % n) + n) % n]!;
  const out: Vec2[] = [];
  const knot = (a: Vec2, b: Vec2) => Math.max(Math.sqrt(Math.hypot(b[0] - a[0], b[1] - a[1])), 1e-6);
  const maxTurn = (stepDegrees * Math.PI) / 180;
  for (let i = 0; i < n; i++) {
    let [p0, p1, p2, p3] = [at(i - 1), at(i), at(i + 1), at(i + 2)];
    out.push(p1);
    from?.push(i);
    if (lathe && p1[0] === 0 && p2[0] === 0) continue;
    // Two neighbors at the same height (or the same x) make a flat edge: it stays
    // straight, and the curves on either side meet it smoothly without swinging
    // past it (a flat bottom stays on the floor).
    if (flatEdge(p1, p2)) continue;
    const before = p0, after = p3;
    // Where the curve leaves the axis, pretend the outline goes on as its own
    // mirror image, so it leaves straight out (a smooth round top, not a dent).
    if (lathe && p1[0] === 0 && p0[0] === 0) p0 = [-p2[0], p2[1]];
    else if (flatEdge(p0, p1)) p0 = alongFlat(p0, p1, p2);
    if (lathe && p2[0] === 0 && p3[0] === 0) p3 = [-p1[0], p1[1]];
    else if (flatEdge(p2, p3)) p3 = alongFlat(p3, p2, p1);
    // The flat lines this piece must not cross: axis, value, side (three numbers each).
    const walls: number[] = [];
    for (const [a, b, other] of [[before, p1, p2], [p2, after, p1]] as const) {
      if (!flatEdge(a, b)) continue;
      const ax = a[1] === b[1] ? 1 : 0;
      walls.push(ax, a[ax], Math.sign(other[ax] - a[ax]));
    }
    const t1 = knot(p0, p1);
    const t2 = t1 + knot(p1, p2);
    const t3 = t2 + knot(p2, p3);
    const kept = (NATIVE?.curveSpan ?? curveSpan)([...p0, ...p1, ...p2, ...p3], t1, t2, t3, walls, lathe, maxTurn);
    for (let k = 0; k < kept.length; k += 2) {
      out.push([kept[k]!, kept[k + 1]!]);
      from?.push(i);
    }
  }
  return out;
}

export function ellipsoid(radii: Vec3): Shape {
  const r = vec3("ellipsoid", "radii", radii);
  r.forEach((v) => pos("ellipsoid", "radii", v));
  return new Shape({ op: "ellipsoid", radii: r });
}

// ---- paths ----

/**
 * The rotation (degrees, X then Y then Z, as `rotate` takes) that turns +Y to
 * point from `a` toward `b`.
 */
function rotationFromY(where: string, a: Vec3, b: Vec3): Vec3 {
  let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
  const len = Math.hypot(d[0]!, d[1]!, d[2]!);
  if (len < 1e-12) fail(where, "the two points are the same");
  d = d.map((v) => v / len);
  // Axis-angle from +Y to d, as a matrix (Rodrigues).
  let [kx, ky, kz] = [d[2]!, 0, -d[0]!]; // Y x d
  const s = Math.hypot(kx, kz);
  const c = d[1]!;
  if (s < 1e-9) {
    // Already along Y, or straight down: turn half a circle around X.
    return c > 0 ? [0, 0, 0] : [180, 0, 0];
  }
  [kx, ky, kz] = [kx / s, ky / s, kz / s];
  const t = 1 - c;
  const R = [
    [t * kx * kx + c, t * kx * ky - s * kz, t * kx * kz + s * ky],
    [t * kx * ky + s * kz, t * ky * ky + c, t * ky * kz - s * kx],
    [t * kx * kz - s * ky, t * ky * kz + s * kx, t * kz * kz + c],
  ];
  // R = Rz(γ) · Ry(β) · Rx(α): the engine's order (X first).
  const deg = 180 / Math.PI;
  const beta = Math.asin(Math.max(-1, Math.min(1, -R[2]![0]!)));
  const alpha = Math.atan2(R[2]![1]!, R[2]![2]!);
  const gamma = Math.atan2(R[1]![0]!, R[0]![0]!);
  return [alpha * deg, beta * deg, gamma * deg];
}

/**
 * Degrees around X, then Y, then Z that turn +Y to point from `a` to `b` and +Z
 * as close to `front` as it can (`front` must not lie along the line).
 */
function rotationFromYFront(where: string, a: Vec3, b: Vec3, front: Vec3): Vec3 {
  const d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
  const len = Math.hypot(d[0]!, d[1]!, d[2]!);
  if (len < 1e-12) fail(where, "the two points are the same");
  const y = d.map((v) => v / len);
  const fd = front[0] * y[0]! + front[1] * y[1]! + front[2] * y[2]!;
  let z = [front[0] - fd * y[0]!, front[1] - fd * y[1]!, front[2] - fd * y[2]!];
  const zl = Math.hypot(z[0]!, z[1]!, z[2]!);
  if (zl < 1e-6 * Math.max(1, Math.hypot(front[0], front[1], front[2]))) fail(where, "front must not point along the line from `from` to `to`");
  z = z.map((v) => v / zl);
  // x = y × z
  const x = [y[1]! * z[2]! - y[2]! * z[1]!, y[2]! * z[0]! - y[0]! * z[2]!, y[0]! * z[1]! - y[1]! * z[0]!];
  // Columns of R are the turned X, Y, Z axes.
  const R = [
    [x[0]!, y[0]!, z[0]!],
    [x[1]!, y[1]!, z[1]!],
    [x[2]!, y[2]!, z[2]!],
  ];
  const deg = 180 / Math.PI;
  const r20 = R[2]![0]!;
  const beta = Math.asin(Math.max(-1, Math.min(1, -r20)));
  if (Math.abs(r20) > 0.999999) {
    // X straight up or down: only one of the other two turns matters.
    return [0, beta * deg, Math.atan2(-R[0]![1]!, R[1]![1]!) * deg];
  }
  return [Math.atan2(R[2]![1]!, R[2]![2]!) * deg, beta * deg, Math.atan2(R[1]![0]!, R[0]![0]!) * deg];
}

/** Points along a smooth curve through `points` (Catmull-Rom), `steps` per span. */
function smoothPath(points: Vec3[], steps: number, closed: boolean): Vec3[] {
  const n = points.length;
  const at = (i: number) => points[closed ? ((i % n) + n) % n : Math.max(0, Math.min(n - 1, i))]!;
  const spans = closed ? n : n - 1;
  const out: Vec3[] = [];
  for (let i = 0; i < spans; i++) {
    const [p0, p1, p2, p3] = [at(i - 1), at(i), at(i + 1), at(i + 2)];
    for (let k = 0; k < steps; k++) {
      const t = k / steps;
      const t2 = t * t;
      const t3 = t2 * t;
      out.push([0, 1, 2].map(
        (j) =>
          0.5 *
          (2 * p1[j]! + (-p0[j]! + p2[j]!) * t + (2 * p0[j]! - 5 * p1[j]! + 4 * p2[j]! - p3[j]!) * t2 + (-p0[j]! + 3 * p1[j]! - 3 * p2[j]! + p3[j]!) * t3),
      ) as Vec3);
    }
  }
  out.push(closed ? out[0]! : points[n - 1]!);
  return out;
}

export interface LineOptions {
  /** Width at the last point (default: same as the first): a line that tapers. */
  widthEnd?: number;
  /** Bend smoothly through the points instead of going straight between them. */
  smooth?: boolean;
  /** Join the last point back to the first (a ring, a frame). */
  closed?: boolean;
  /** With `smooth`: straight pieces per span between two points (default 8). */
  steps?: number;
}

export interface SpiralOptions {
  /** Angle of the outer end, in degrees counterclockwise from +x (default 0). */
  start?: number;
  /** Wind clockwise going in (default: counterclockwise). */
  clockwise?: boolean;
  /** How much of the radius is left at the inner end (default 0.15). */
  inner?: number;
  /** Width at the inner end (default: half the width). */
  widthEnd?: number;
}

type DrawnLine = Vec3[]; // [x, y, radius] points

/** `[a, b, c, d, e, f]`: a point [x, y] goes to [a x + c y + e, b x + d y + f]. */
type Affine2 = [number, number, number, number, number, number];

/**
 * A shared fill (a font's letter) put somewhere: the outlines are shared by every
 * copy, only the placement is its own. In the IR each outline is written once.
 */
interface PlacedFill {
  readonly outline: readonly Vec2[][];
  readonly m: Affine2;
}

const applyAffine = (m: Affine2, [x, y]: Vec2): Vec2 => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];

/** The IR fields for a drawing's fills: its own fills, the shared outlines once each, and where each copy goes. */
function drawingFillsIR(d: Drawing): { fills?: Vec2[][][]; glyphs?: Vec2[][][]; placed?: [number, Affine2][] } {
  const out: { fills?: Vec2[][][]; glyphs?: Vec2[][][]; placed?: [number, Affine2][] } = {};
  if (d.ownFills.length) out.fills = d.ownFills.map((f) => f.map((c) => c.map((p) => [...p])));
  if (d.placed.length) {
    const index = new Map<readonly Vec2[][], number>();
    const glyphs: Vec2[][][] = [];
    // Shared outlines are in font units: two decimals is far below anything seen.
    const r2 = (v: number) => Math.round(v * 100) / 100;
    out.placed = d.placed.map((p) => {
      let i = index.get(p.outline);
      if (i === undefined) {
        i = glyphs.length;
        index.set(p.outline, i);
        glyphs.push(p.outline.map((c) => c.map(([x, y]): Vec2 => [r2(x), r2(y)])));
      }
      return [i, [...p.m] as Affine2];
    });
    out.glyphs = glyphs;
  }
  return out;
}

/**
 * A flat 2D drawing: lines, spirals, leaves, dots and filled outlines, in [x, y]
 * units. Make it with `drawing()`, add pieces (each call returns a new drawing),
 * then turn it into a shape with `.shape(depth)` and paint with it:
 *
 *     const scroll = drawing()
 *       .line([[0, 0], [0.03, 0.01], [0.06, 0]], 0.002, { smooth: true, widthEnd: 0.001 })
 *       .spiral([0.07, 0.006], 0.008, 1.5, 0.0015)
 *       .leaf([0.03, 0.01], [0.04, 0.025], 0.006);
 *     panel.paint(scroll.add(scroll.flip("x")).shape(0.004).move(0, 0.2, front).material(gold))
 *
 * Thousands of pieces stay fast: a drawing is one shape, not a union of many.
 */
export class Drawing {
  /** @internal */
  constructor(
    readonly lines: readonly DrawnLine[] = [],
    /** Filled areas, each one or more closed outlines (a hole runs the other way round). */
    readonly ownFills: readonly Vec2[][][] = [],
    /** @internal Shared fills (a font's letters), each with its placement. */
    readonly placed: readonly PlacedFill[] = [],
  ) {}

  /** Every filled area, each one or more closed outlines (a hole runs the other way round). */
  get fills(): Vec2[][][] {
    return [
      ...this.ownFills.map((f) => f.map((c) => [...c])),
      ...this.placed.map((p) => {
        const flip = p.m[0] * p.m[3] - p.m[1] * p.m[2] < 0;
        return p.outline.map((c) => {
          const pts = c.map((q) => applyAffine(p.m, q));
          return flip ? pts.reverse() : pts;
        });
      }),
    ];
  }

  private get empty(): boolean {
    return this.lines.length === 0 && this.ownFills.length === 0 && this.placed.length === 0;
  }

  /** A line through `points`, `width` wide (its full width, not a radius). */
  line(points: Vec2[], width: number, opts: LineOptions = {}): Drawing {
    knownKeys("drawing.line", opts, ["widthEnd", "smooth", "closed", "steps"]);
    if (!Array.isArray(points) || points.length < 1) fail("drawing.line", "needs at least 1 point");
    const w0 = pos("drawing.line", "width", width);
    const w1 = opts.widthEnd === undefined ? w0 : nonNeg("drawing.line", "widthEnd", opts.widthEnd);
    const steps = opts.steps === undefined ? 8 : pos("drawing.line", "steps", opts.steps);
    if (!Number.isInteger(steps)) fail("drawing.line", "steps must be a whole number");
    const p0 = points.map((p, i): Vec3 => {
      if (!Array.isArray(p) || p.length !== 2) fail("drawing.line", `points[${i}] must be [x, y]`);
      return [num("drawing.line", `points[${i}][0]`, p[0]), num("drawing.line", `points[${i}][1]`, p[1]), 0];
    });
    const closed = !!opts.closed && p0.length > 2;
    let pts = opts.smooth && p0.length > 2 ? smoothPath(p0, steps, closed) : closed ? [...p0, p0[0]!] : p0;
    pts = pts.filter((p, i) => i === 0 || Math.hypot(p[0] - pts[i - 1]![0], p[1] - pts[i - 1]![1]) > 1e-9);
    const lens = [0];
    for (let i = 1; i < pts.length; i++) lens.push(lens[i - 1]! + Math.hypot(pts[i]![0] - pts[i - 1]![0], pts[i]![1] - pts[i - 1]![1]));
    const total = lens[lens.length - 1]! || 1;
    const stroke = pts.map((p, i): Vec3 => [p[0], p[1], (w0 + (w1 - w0) * (lens[i]! / total)) / 2]);
    return new Drawing([...this.lines, stroke], this.ownFills, this.placed);
  }

  /**
   * A spiral (a scroll's curl) around `center`: starts `radius` out and winds
   * `turns` times inward. `width` is the line's width at the outer end.
   */
  spiral(center: Vec2, radius: number, turns: number, width: number, opts: SpiralOptions = {}): Drawing {
    knownKeys("drawing.spiral", opts, ["start", "clockwise", "inner", "widthEnd"]);
    const [cx, cy] = [num("drawing.spiral", "center[0]", center?.[0]), num("drawing.spiral", "center[1]", center?.[1])];
    const r = pos("drawing.spiral", "radius", radius);
    const t = pos("drawing.spiral", "turns", turns);
    const w0 = pos("drawing.spiral", "width", width);
    const w1 = opts.widthEnd === undefined ? w0 / 2 : nonNeg("drawing.spiral", "widthEnd", opts.widthEnd);
    const inner = opts.inner === undefined ? 0.15 : nonNeg("drawing.spiral", "inner", opts.inner);
    if (inner >= 1) fail("drawing.spiral", `inner must be below 1, got ${inner}`);
    const a0 = ((opts.start === undefined ? 0 : num("drawing.spiral", "start", opts.start)) * Math.PI) / 180;
    const dir = opts.clockwise ? -1 : 1;
    const n = Math.max(8, Math.ceil(t * 48));
    const stroke: DrawnLine = [];
    for (let i = 0; i <= n; i++) {
      const k = i / n;
      const a = a0 + dir * k * t * 2 * Math.PI;
      const rr = r * (1 - (1 - inner) * k);
      stroke.push([cx + rr * Math.cos(a), cy + rr * Math.sin(a), (w0 + (w1 - w0) * k) / 2]);
    }
    return new Drawing([...this.lines, stroke], this.ownFills, this.placed);
  }

  /** A round dot, `size` across. */
  dot(at: Vec2, size: number): Drawing {
    const p: Vec3 = [num("drawing.dot", "at[0]", at?.[0]), num("drawing.dot", "at[1]", at?.[1]), pos("drawing.dot", "size", size) / 2];
    return new Drawing([...this.lines, [p]], this.ownFills, this.placed);
  }

  /** A pointed leaf (or petal, or flame) from `from` to its tip at `to`, `width` across at its widest. */
  leaf(from: Vec2, to: Vec2, width: number): Drawing {
    const [ax, ay] = [num("drawing.leaf", "from[0]", from?.[0]), num("drawing.leaf", "from[1]", from?.[1])];
    const [bx, by] = [num("drawing.leaf", "to[0]", to?.[0]), num("drawing.leaf", "to[1]", to?.[1])];
    const w = pos("drawing.leaf", "width", width) / 2;
    const len = Math.hypot(bx - ax, by - ay);
    if (len <= 0) fail("drawing.leaf", "from and to are the same point");
    const [ux, uy] = [(bx - ax) / len, (by - ay) / len];
    const n = 16;
    const pts: Vec2[] = [];
    for (let side = 1; side >= -1; side -= 2) {
      for (let i = 0; i < n; i++) {
        const k = side > 0 ? i / n : 1 - i / n;
        // Widest a third of the way along, pointed at the tip.
        const half = w * Math.pow(Math.sin(Math.PI * Math.pow(k, 0.75)), 0.9) * side;
        pts.push([ax + ux * len * k - uy * half, ay + uy * len * k + ux * half]);
      }
    }
    return this.fill(pts);
  }

  /**
   * A filled outline: corners of a closed polygon (use `curve()` for a smooth one).
   * Or a list of outlines filled together, as fonts do: an outline inside another
   * running the other way round is a hole (a ring, a letter "O"); outlines running
   * the same way just join.
   */
  fill(points: Vec2[] | Vec2[][]): Drawing {
    if (!Array.isArray(points) || points.length === 0) fail("drawing.fill", "needs points, or a list of outlines");
    const many = Array.isArray(points[0]) && Array.isArray((points[0] as unknown[])[0]);
    const contours = many
      ? (points as Vec2[][]).map((c, i) => polygon(`drawing.fill (outline ${i})`, c))
      : [polygon("drawing.fill", points)];
    return new Drawing(this.lines, [...this.ownFills, contours], this.placed);
  }

  /** This drawing with others added on top. */
  add(...others: Drawing[]): Drawing {
    for (const o of others) if (!(o instanceof Drawing)) fail("drawing.add", "expected drawings");
    return new Drawing(
      [...this.lines, ...others.flatMap((o) => o.lines)],
      [...this.ownFills, ...others.flatMap((o) => o.ownFills)],
      [...this.placed, ...others.flatMap((o) => o.placed)],
    );
  }

  /** A copy with every point moved by `m` (line widths scale by `k`; `flip` for a mirror). */
  private map(m: Affine2, k: number, flip: boolean): Drawing {
    const f = (x: number, y: number) => applyAffine(m, [x, y]);
    const fills = this.ownFills.map((f2) => f2.map((pts) => (flip ? [...pts].reverse() : pts).map(([x, y]) => f(x, y))));
    // m after p.m: [a c e; b d f] times [a' c' e'; b' d' f'].
    const placed = this.placed.map((p): PlacedFill => {
      const q = p.m;
      return {
        outline: p.outline,
        m: [
          m[0] * q[0] + m[2] * q[1],
          m[1] * q[0] + m[3] * q[1],
          m[0] * q[2] + m[2] * q[3],
          m[1] * q[2] + m[3] * q[3],
          m[0] * q[4] + m[2] * q[5] + m[4],
          m[1] * q[4] + m[3] * q[5] + m[5],
        ],
      };
    });
    return new Drawing(this.lines.map((l) => l.map(([x, y, r]): Vec3 => [...f(x, y), r * k])), fills, placed);
  }

  /** A moved copy. */
  move(x: number, y: number): Drawing {
    const [dx, dy] = [num("drawing.move", "x", x), num("drawing.move", "y", y)];
    return this.map([1, 0, 0, 1, dx, dy], 1, false);
  }

  /** A copy turned `degrees` counterclockwise around [0, 0] (or `pivot`). */
  rotate(degrees: number, pivot: Vec2 = [0, 0], ...rest: unknown[]): Drawing {
    if (!Array.isArray(pivot) || pivot.length !== 2 || rest.length > 0)
      fail(
        "drawing.rotate",
        `a drawing is flat: it turns by one angle in its own plane, drawing.rotate(degrees) or drawing.rotate(degrees, [px, py]) around a pivot, got rotate(${[degrees, pivot, ...rest].map((v) => JSON.stringify(v)).join(", ")}). To turn it in 3D (flip it over, stand it up), make the shape first: drawing.shape(depth).rotate(x, y, z)`,
      );
    const a = (num("drawing.rotate", "degrees", degrees) * Math.PI) / 180;
    const [c, s] = [Math.cos(a), Math.sin(a)];
    const [px, py] = pivot;
    return this.map([c, s, -s, c, px - px * c + py * s, py - px * s - py * c], 1, false);
  }

  /** A copy scaled around [0, 0]; line widths scale too. */
  scale(factor: number): Drawing {
    const k = pos("drawing.scale", "factor", factor);
    return this.map([k, 0, 0, k, 0, 0], k, false);
  }

  /** A mirrored copy: "x" turns x into -x (left becomes right), "y" turns y into -y. */
  flip(axis: "x" | "y"): Drawing {
    if (axis !== "x" && axis !== "y") fail("drawing.flip", `axis must be "x" or "y", got ${JSON.stringify(axis)}`);
    return this.map(axis === "x" ? [-1, 0, 0, 1, 0, 0] : [1, 0, 0, -1, 0, 0], 1, true);
  }

  /**
   * The drawing as a shape: a stamp `depth` thick, from -depth/2 to +depth/2. Paint
   * with it where it crosses a surface (or add it for raised lines, cut it for
   * engraved ones). `axis`: "z" (default) the drawing faces front; "y" it lies
   * flat and reads the right way round from above, its top toward the back (its
   * [x, y] lands on [x, -z]: text on a table or a map reads for someone standing
   * in front); "x" it faces the side ([z, y]).
   * For a curved face, make it deep enough to reach the surface everywhere.
   */
  shape(depth: number, axis: "x" | "y" | "z" = "z"): Shape {
    if (this.empty) fail("drawing.shape", "the drawing is empty");
    const node: ShapeNode = { op: "drawing", depth: pos("drawing.shape", "depth", depth) };
    if (this.lines.length) node.lines = this.lines.map((l) => l.map((p) => [...p]));
    Object.assign(node, drawingFillsIR(this));
    const s = new Shape(node);
    switch (axis) {
      case "z":
        return s;
      case "y":
        // Its top toward -z: seen from above (the back far up the picture)
        // it reads as drawn, not mirrored.
        return s.rotate(-90, 0, 0);
      case "x":
        return s.rotate(0, -90, 0);
      default:
        fail("drawing.shape", `axis must be "x", "y" or "z", got ${JSON.stringify(axis)}`);
    }
  }
}

export interface StickerOptions {
  /** Where the projector stands (in the painted shape's frame). */
  from: Vec3;
  /** Where it aims: the drawing's origin (0, 0) lands here. */
  toward: Vec3;
  /** Up in the drawing (default +Y; -Z when aiming straight down). */
  up?: Vec3;
  /**
   * Angle in degrees between the surface and the projector's direction past
   * which the sticker stops (default 80): round the side of a bottle a sticker
   * ends instead of stretching thin.
   */
  fade?: number;
}

/**
 * A drawing (lines, text, a logo) laid on the surface like a slide projector at
 * `from`, aimed at `toward`, throws it: `shoe.paint(sticker(logo, { from: [0.2, 0.05,
 * -0.1], toward: [0, 0.05, -0.1] }).material(white))`. It goes only on the first
 * surface the projector meets, where that faces it, so there is no depth to guess
 * on a curved face and the back of a thin part stays clean. The drawing keeps its
 * size (in meters): x runs right and y up as seen from `from`. Paint with it only
 * (it is not a shape); give it `.color()` or `.material()`.
 */
export function sticker(art: Drawing, opts: StickerOptions): Shape {
  const where = "sticker";
  if (!(art instanceof Drawing)) fail(where, "the first argument must be a drawing (drawing(), or font(...).text(...))");
  if (art.lines.length === 0 && art.ownFills.length === 0 && art.placed.length === 0) fail(where, "the drawing is empty");
  if (typeof opts !== "object" || opts === null) fail(where, "needs options: { from, toward }");
  knownKeys(where, opts, ["from", "toward", "up", "fade"]);
  const from = vec3(where, "from", opts.from);
  const toward = vec3(where, "toward", opts.toward);
  if (from.every((v, i) => v === toward[i])) fail(where, "from and toward must be different points");
  const node: ShapeNode = { op: "sticker", from, toward };
  if (art.lines.length) node.lines = art.lines.map((l) => l.map((p) => [...p]));
  Object.assign(node, drawingFillsIR(art));
  if (opts.up !== undefined) node.up = vec3(where, "up", opts.up);
  if (opts.fade !== undefined) {
    const f = num(where, "fade", opts.fade);
    if (!(f > 0 && f <= 90)) fail(where, `fade must be more than 0 and at most 90 degrees, got ${f}`);
    node.fade = f;
  }
  return new Shape(node);
}

/** An empty 2D drawing to add lines, spirals, leaves and dots to; see `Drawing`. */
export function drawing(): Drawing {
  return new Drawing();
}

// ---- fonts ----

export interface FontTextOptions {
  /** How tall capital letters are (default 1). */
  height?: number;
  /** Extra space between letters, as a share of the height (default 0). */
  spacing?: number;
  /** Which way the lines line up on x = 0 (default "center"). */
  align?: "left" | "center" | "right";
  /** Distance between baselines, as a share of the height (default: the font's own). */
  lineHeight?: number;
  /** Use the font's pair spacing ("AV" closer than "AH"); default true. */
  kerning?: boolean;
  /**
   * The widest the text may be (meters): if its longest line is wider, all of it
   * shrinks to fit (a name on a plate, a label that must stay inside its border).
   */
  maxWidth?: number;
}

/**
 * A TrueType font (.ttf, or the first font in a .ttc), from `font()`. Its letters
 * are exact outlines with their holes ("O", "A", "&"), any character the font has.
 */
export class Font {
  private readonly cache = new Map<number, Glyph>();
  /** @internal */
  constructor(
    /** Where the font came from (a file path, or "bytes"). */
    readonly source: string,
    private readonly file: FontFile,
  ) {}

  /**
   * Text as a `Drawing` of filled letters, in the XY plane: the first line's
   * baseline at y = 0, more lines ("\n") going down. Turn it into a shape with
   * `.shape(depth)` to paint it, raise it or engrave it, or move, turn and add it
   * to other drawings first.
   */
  text(str: string, opts: FontTextOptions = {}): Drawing {
    if (typeof str !== "string") fail("font.text", "expected a string");
    if (typeof opts === "object" && opts !== null && "depth" in opts)
      fail(
        "font.text",
        "font.text makes a flat drawing, which has no depth yet: give the depth when making the shape, font.text(str, { height }).shape(depth), or use text(str, { font, height, depth }), which makes the shape at once",
      );
    knownKeys("font.text", opts, ["height", "spacing", "align", "lineHeight", "kerning", "maxWidth"]);
    if (opts.maxWidth !== undefined) {
      const max = pos("font.text", "maxWidth", opts.maxWidth);
      const { maxWidth: _m, ...rest } = opts;
      const w = this.width(str, rest);
      return w > max ? this.text(str, { ...rest, height: (rest.height ?? 1) * (max / w) }) : this.text(str, rest);
    }
    const f = this.file;
    const h = opts.height === undefined ? 1 : pos("font.text", "height", opts.height);
    const spacing = opts.spacing === undefined ? 0 : num("font.text", "spacing", opts.spacing);
    const align = opts.align ?? "center";
    if (!["left", "center", "right"].includes(align)) fail("font.text", `align must be "left", "center" or "right", got ${JSON.stringify(align)}`);
    const k = h / f.capHeight; // meters per font unit
    const lineH = opts.lineHeight === undefined ? ((f.ascender - f.descender + f.lineGap) * k) : pos("font.text", "lineHeight", opts.lineHeight) * h;
    const kern = opts.kerning ?? true;
    const missing = new Set<string>();
    const out: PlacedFill[] = [];
    str.split("\n").forEach((line, li) => {
      const placed: { contours: Vec2[][]; x: number }[] = [];
      let x = 0;
      let prev = -1;
      for (const ch of line.replace(/\r$/, "")) {
        const cp = ch === "\t" ? 32 : ch.codePointAt(0)!;
        let g = f.glyphIndex(cp);
        if (g === 0) {
          if (/\s/.test(ch)) {
            x += f.unitsPerEm * 0.25 * k + spacing * h;
            prev = -1;
            continue;
          }
          missing.add(ch);
          continue;
        }
        if (kern && prev >= 0) x += f.kerning(prev, g) * k;
        const gl = this.glyph(g);
        if (gl.contours.length) placed.push({ contours: gl.contours, x });
        // A letter the font lists but draws as nothing (an empty stand-in):
        // as good as missing, or it vanishes without a word. Spaces and
        // invisible characters are meant to be empty.
        else if (!/[\s\p{Cf}\p{Cc}]/u.test(ch)) missing.add(ch);
        x += gl.advance * k + spacing * h;
        prev = g;
      }
      const width = Math.max(0, x - spacing * h);
      const shift = align === "left" ? 0 : align === "right" ? -width : -width / 2;
      const y = -li * lineH;
      for (const p of placed) out.push({ outline: p.contours, m: [k, 0, 0, k, p.x + shift, y] });
    });
    if (missing.size)
      fail(
        "font.text",
        `the font ${this.source} has no letter for ${[...missing].map((c) => `${JSON.stringify(c)} (U+${c.codePointAt(0)!.toString(16).toUpperCase().padStart(4, "0")})`).join(", ")}: it would draw nothing there. Use another character, or a font that has it`,
      );
    return new Drawing([], [], out);
  }

  /** How wide `str` comes out (its longest line) at a cap height of `height`. */
  width(str: string, opts: FontTextOptions = {}): number {
    const d = this.text(str, { ...opts, align: "left" });
    let [lo, hi] = [Infinity, -Infinity];
    for (const c of d.fills.flat(2)) {
      lo = Math.min(lo, c[0]);
      hi = Math.max(hi, c[0]);
    }
    return hi > lo ? hi - lo : 0;
  }

  private glyph(g: number): Glyph {
    let gl = this.cache.get(g);
    if (!gl) {
      // Curves within 1/700 of the cap height: smooth even on big letters.
      gl = this.file.glyph(g, this.file.capHeight / 700);
      this.cache.set(g, gl);
    }
    return gl;
  }
}

const loadedFonts = new Map<string, Font>();

function fontDirs(): string[] {
  const env = (globalThis as { process?: { env?: Record<string, string | undefined>; platform?: string } }).process;
  const home = env?.env?.HOME ?? env?.env?.USERPROFILE ?? "";
  const win = env?.env?.WINDIR ?? "C:/Windows";
  return [
    `${win}/Fonts`,
    `${env?.env?.LOCALAPPDATA ?? ""}/Microsoft/Windows/Fonts`,
    "/usr/share/fonts",
    "/usr/local/share/fonts",
    `${home}/.fonts`,
    `${home}/.local/share/fonts`,
    "/Library/Fonts",
    "/System/Library/Fonts",
    "/System/Library/Fonts/Supplemental",
    `${home}/Library/Fonts`,
  ];
}

/**
 * Loads a TrueType font: a file path ("fonts/Oswald-Bold.ttf", relative to where
 * you run the command), a name installed on this computer ("arial", "arialbd",
 * "DejaVuSans-Bold": the file's name without .ttf), or the file's bytes.
 * Only TrueType outlines are read (.ttf and most fonts); CFF .otf files are not.
 *
 *     const f = font("arial");
 *     sign.paint(f.text("BÄCKEREI & CAFÉ", { height: 0.08 }).shape(0.01).move(0, 1.2, front).material(gold))
 */
export function font(source: string | Uint8Array): Font {
  if (source instanceof Uint8Array) {
    try {
      return new Font("bytes", parseFont(source));
    } catch (e) {
      fail("font", (e as Error).message);
    }
  }
  if (typeof source !== "string" || !source) fail("font", "expected a font name, a file path or the file's bytes");
  const hit = loadedFonts.get(source);
  if (hit) return hit;
  const proc = (globalThis as { process?: { getBuiltinModule?: (m: string) => unknown } }).process;
  const fs = proc?.getBuiltinModule?.("node:fs") as typeof import("node:fs") | undefined;
  if (!fs) fail("font", "reading font files needs Node; pass the file's bytes instead");
  let path: string | undefined;
  if (/[\\/]/.test(source) || /\.(ttf|ttc|otf)$/i.test(source)) {
    if (!fs.existsSync(source)) fail("font", `no font file at ${source}`);
    path = source;
  } else {
    const want = source.toLowerCase().replace(/[^a-z0-9]/g, "");
    const all: string[] = [];
    const walk = (dir: string, depth: number) => {
      let names: import("node:fs").Dirent[];
      try {
        names = fs.readdirSync(dir, { withFileTypes: true });
      } catch {
        return;
      }
      for (const d of names) {
        if (d.isDirectory() && depth < 4) walk(`${dir}/${d.name}`, depth + 1);
        else if (/\.(ttf|ttc)$/i.test(d.name)) all.push(`${dir}/${d.name}`);
      }
    };
    for (const d of fontDirs()) walk(d, 0);
    const key = (p: string) => p.slice(p.lastIndexOf("/") + 1).replace(/\.[^.]*$/, "").toLowerCase().replace(/[^a-z0-9]/g, "");
    path = all.find((p) => key(p) === want) ?? all.find((p) => key(p) === `${want}regular`);
    if (!path) {
      const near = all.map(key).filter((k) => k.startsWith(want.slice(0, 3))).slice(0, 12);
      fail("font", `no font named ${JSON.stringify(source)} on this computer${near.length ? ` (close: ${near.join(", ")})` : ""}; give a .ttf file path instead`);
    }
  }
  let f: Font;
  try {
    f = new Font(path, parseFont(new Uint8Array(fs.readFileSync(path))));
  } catch (e) {
    fail("font", `${path}: ${(e as Error).message}`);
  }
  loadedFonts.set(source, f);
  return f;
}

// ---------------------------------------------------------------------------
// Shapes from mesh files
// ---------------------------------------------------------------------------

/** A mesh file's bytes (.glb). Written once into the scene however often it is used. */
class MeshFile {
  private b64?: string;
  constructor(
    readonly name: string,
    readonly bytes: Uint8Array,
  ) {
    if (!(bytes[0] === 0x67 && bytes[1] === 0x6c && bytes[2] === 0x54 && bytes[3] === 0x46)) {
      fail("meshShape", `${name} is not a .glb file (binary glTF); export the model as .glb`);
    }
  }
  base64(): string {
    return (this.b64 ??= fastBase64(this.bytes));
  }
  /** Never the bytes themselves when a shape is printed or compared as text. */
  toJSON(): string {
    return `meshFile:${this.name}`;
  }
}

/** Node's own base64 when there is one: a 50 MB file in a fraction of a second. */
function fastBase64(b: Uint8Array): string {
  const buf = (globalThis as { Buffer?: { from(a: ArrayBufferLike, o: number, n: number): { toString(enc: string): string } } }).Buffer;
  return buf ? buf.from(b.buffer, b.byteOffset, b.byteLength).toString("base64") : base64(b);
}

const loadedMeshes = new Map<string, MeshFile>();

/**
 * The folder of the model file that called into this module (the first file
 * on the call stack that is not this one), for paths relative to it.
 */
function callerDir(): string | undefined {
  const proc = (globalThis as { process?: { getBuiltinModule?: (m: string) => unknown } }).process;
  const url = proc?.getBuiltinModule?.("node:url") as typeof import("node:url") | undefined;
  const path = proc?.getBuiltinModule?.("node:path") as typeof import("node:path") | undefined;
  if (!url || !path) return undefined;
  const own = (() => {
    try {
      return url.fileURLToPath(import.meta.url);
    } catch {
      return "";
    }
  })();
  for (const line of (new Error().stack ?? "").split("\n").slice(1)) {
    const m = /(file:\/\/[^\s()]+?|[A-Za-z]:[\\/][^\s()]+?|\/[^\s()]+?):\d+:\d+\)?\s*$/.exec(line.trim());
    if (!m) continue;
    let f = m[1]!;
    if (f.startsWith("file:")) {
      try {
        f = url.fileURLToPath(f);
      } catch {
        continue;
      }
    }
    if (path.resolve(f) === path.resolve(own) || f.startsWith("node:")) continue;
    return path.dirname(f);
  }
  return undefined;
}

function meshFile(where: string, src: unknown): MeshFile {
  if (src instanceof Uint8Array) return new MeshFile("the bytes", src);
  if (src instanceof URL) src = src.href;
  if (typeof src !== "string" || !src) fail(where, "expected a .glb file path (relative to the model file), a file: URL, or the file's bytes");
  const proc = (globalThis as { process?: { getBuiltinModule?: (m: string) => unknown } }).process;
  const path = proc?.getBuiltinModule?.("node:path") as typeof import("node:path") | undefined;
  const url = proc?.getBuiltinModule?.("node:url") as typeof import("node:url") | undefined;
  const fs = nodeFs(where);
  let file = src;
  let base: string | undefined;
  if (file.startsWith("file:") && url) file = url.fileURLToPath(file);
  else if (path && !path.isAbsolute(file)) {
    base = callerDir();
    file = path.resolve(base ?? ".", file);
  }
  const hit = loadedMeshes.get(file);
  if (hit) return hit;
  if (!fs.existsSync(file)) {
    fail(where, `no file at ${file}${base ? ` (a relative path is read from the model file's folder, ${base})` : ""}`);
  }
  if (fs.statSync(file).isDirectory()) fail(where, `${file} is a folder, not a .glb file`);
  const name = path ? path.basename(file) : file;
  const f = new MeshFile(name, new Uint8Array(fs.readFileSync(file)));
  loadedMeshes.set(file, f);
  return f;
}

export interface MeshShapeOptions {
  /** Only this node of the file (its name, or a path of names from the root:
   * "body/head") and what hangs under it. Default: every mesh in the file. */
  node?: string;
  /** Scale the file's model (0.01 for a file in centimeters). Same as `.scale()`. */
  scale?: number | Vec3;
  /** Carry the file's own look (colors, roughness, normal map) onto the surface
   * the file makes (default true). */
  look?: boolean;
  /** Meters (default 0.002): where another shape joins the file's surface or
   * cuts it, the file's look hands over to that shape's own look over this
   * width. The look covers only the surface the file makes in the shape tree
   * (the side that wins each join or cut): never a part blended on or the
   * walls of a cut, however near the old surface they lie. */
  lookBlend?: number;
  /** No file's look inside this shape (in the file's own frame): the surface
   * shows its own material there (to paint over a painted eye, say). */
  lookOff?: Shape;
  /** Meters (default 0.005): the look comes back over this width outside `lookOff`. */
  lookOffFade?: number;
}

/**
 * The triangles of a mesh file (.glb) as a solid shape: use it as any shape
 * (booleans, smooth blends, paint, `on`/`avoid` for strands, query). Meant for
 * models from other tools (an image-to-3D model, a scan): one merged mesh,
 * open in places, crossing itself, is fine.
 *
 *     const boy = meshShape("source.glb");
 *     export default object("boy", subtract(boy, sphere(0.01).move(0, 1.6, 0.1)))
 *       .maxTriangles(80000);
 *
 * Inside and outside come from how much of the surface wraps around a point
 * (its winding number), so small holes close over and stray inner shells do
 * not matter. The file's pictures (base color, roughness and metalness, normal
 * map) are read where the remeshed surface lies on the file's, and baked into
 * the new mesh's textures (they turn on by themselves); parts blended on, cut
 * faces and paint with its own material keep their own look.
 *
 * `src` is relative to the model file that calls it (or absolute, a file: URL,
 * or the bytes). The file's bytes go into the scene, so what is kept between
 * commands follows them.
 */
export function meshShape(src: string | URL | Uint8Array, opts: MeshShapeOptions = {}): Shape {
  const where = "meshShape";
  if (typeof opts !== "object" || opts === null) fail(where, "options must be an object: { node?, scale?, look?, lookBlend?, lookOff?, lookOffFade? }");
  knownKeys(where, opts, ["node", "scale", "look", "lookBlend", "lookOff", "lookOffFade"]);
  const file = meshFile(where, src);
  const ir: ShapeNode = { op: "meshShape", file };
  if (opts.node !== undefined) {
    if (typeof opts.node !== "string" || !opts.node) fail(where, "node must be a node name or path");
    ir.node = opts.node;
  }
  if (opts.look !== undefined) {
    if (typeof opts.look !== "boolean") fail(where, "look must be true or false");
    if (!opts.look) ir.look = false;
  }
  if (opts.lookBlend !== undefined) ir.lookBlend = nonNeg(where, "lookBlend", opts.lookBlend);
  if (opts.lookOff !== undefined) {
    if (!(opts.lookOff instanceof Shape)) fail(where, `lookOff must be a shape (where the file's look is switched off), got ${JSON.stringify(opts.lookOff)}`);
    const [r] = shapes(where, [opts.lookOff]);
    ir.lookOff = r!;
  }
  if (opts.lookOffFade !== undefined) ir.lookOffFade = nonNeg(where, "lookOffFade", opts.lookOffFade);
  const s = new Shape(ir);
  return opts.scale === undefined ? s : s.scale(opts.scale);
}

// ---------------------------------------------------------------------------
// Pictures on surfaces
// ---------------------------------------------------------------------------

/** A picture file's bytes (PNG or JPEG). Written once into the scene however often it is used. */
class PictureFile {
  private b64?: string;
  constructor(
    readonly where: string,
    readonly bytes: Uint8Array,
  ) {
    const png = bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47;
    const jpeg = bytes[0] === 0xff && bytes[1] === 0xd8;
    if (!png && !jpeg) fail("image", `${where} is not a PNG or JPEG file`);
  }
  base64(): string {
    return (this.b64 ??= base64(this.bytes));
  }
}

const B64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

function base64(b: Uint8Array): string {
  const out: string[] = [];
  for (let i = 0; i < b.length; i += 3) {
    const n = (b[i]! << 16) | ((b[i + 1] ?? 0) << 8) | (b[i + 2] ?? 0);
    out.push(B64[(n >> 18) & 63]!, B64[(n >> 12) & 63]!, i + 1 < b.length ? B64[(n >> 6) & 63]! : "=", i + 2 < b.length ? B64[n & 63]! : "=");
  }
  return out.join("");
}

function nodeFs(where: string): typeof import("node:fs") {
  const proc = (globalThis as { process?: { getBuiltinModule?: (m: string) => unknown } }).process;
  const fs = proc?.getBuiltinModule?.("node:fs") as typeof import("node:fs") | undefined;
  if (!fs) fail(where, "reading files needs Node; pass the file's bytes instead");
  return fs;
}

const loadedPictures = new Map<string, PictureFile>();

function pictureFile(where: string, src: unknown): PictureFile {
  if (src instanceof Uint8Array) return new PictureFile("the bytes", src);
  if (typeof src !== "string" || !src) fail(where, "expected a PNG or JPEG file path, or the file's bytes");
  const hit = loadedPictures.get(src);
  if (hit) return hit;
  const fs = nodeFs(where);
  if (!fs.existsSync(src)) fail(where, `no picture file at ${src}`);
  const f = new PictureFile(src, new Uint8Array(fs.readFileSync(src)));
  loadedPictures.set(src, f);
  return f;
}

interface PictureView {
  image: PictureFile;
  from: Vec3;
  toward: Vec3;
  up?: Vec3;
  width: number;
  height?: number;
  perspective?: boolean;
}

/** Where a picture goes besides its projector: shared by `image` and `fromViews`. */
export interface PictureLimits {
  /** Only inside this shape (placed like a paint region, in the painted shape's frame). */
  region?: Shape;
  /** Only on surfaces of this material. */
  material?: Material;
  /** Angle in degrees from facing the projector at which the picture is gone (default 80): it is full up to about 0.6 of that. */
  fade?: number;
  /** 0 to 1 (default 1). */
  opacity?: number;
  /** Where the picture covers the surface, this roughness (0 to 1; default: the surface's own). A paper label on steel: 0.6. */
  roughness?: number;
  /** Where the picture covers the surface, this metalness (0 to 1; default: the surface's own). A paper label on steel: 0. */
  metallic?: number;
}

export interface ImageOptions extends PictureLimits {
  /** Where the projector stands. */
  from: Vec3;
  /** The point it aims at: the middle of the picture. */
  toward: Vec3;
  /** Which way is up in the picture (default +Y; -Z when aiming straight down). */
  up?: Vec3;
  /** Width in meters, or [width, height] (default height: from the picture's proportions). */
  size: number | [number, number];
  /** Spread from `from` like a real projector, `size` measured at `toward` (default: straight, the same size at every distance). */
  perspective?: boolean;
}

/** A picture to lay on a surface with `shape.paint(...)`. */
export class Picture {
  readonly kind = "picture" as const;
  constructor(
    readonly views: PictureView[],
    readonly opts: { region?: Shape; material?: Material; fade?: number; opacity?: number; roughness?: number; metallic?: number; space?: "world" },
  ) {}
}

function isPicture(x: unknown): x is Picture {
  return typeof x === "object" && x !== null && (x as Picture).kind === "picture";
}

function pictureLimits(where: string, o: PictureLimits): Picture["opts"] {
  const out: Picture["opts"] = {};
  if (o.region !== undefined) {
    if (!isShape(o.region)) fail(where, "region must be a shape");
    out.region = o.region;
  }
  if (o.material !== undefined) {
    if (!isMaterial(o.material)) fail(where, "material must be a material(...)");
    out.material = o.material;
  }
  if (o.fade !== undefined) {
    const f = num(where, "fade", o.fade);
    if (f <= 0 || f > 90) fail(where, `fade must be an angle above 0 and at most 90 degrees, got ${f}`);
    out.fade = f;
  }
  for (const k of ["opacity", "roughness", "metallic"] as const) {
    if (o[k] === undefined) continue;
    const a = num(where, k, o[k]);
    if (a < 0 || a > 1) fail(where, `${k} must be between 0 and 1, got ${a}`);
    out[k] = a;
  }
  return out;
}

/**
 * A picture (PNG or JPEG: a file path or the file's bytes) to lay on a surface
 * with `shape.paint(...)`, thrown from `from` toward `toward` like a slide
 * projector: a label, a logo, a photo. Only surfaces facing the projector get
 * it, fading out as they turn away (`fade`), none on the back, and nothing that
 * another part hides from the projector. Transparent pixels leave the surface as
 * it was. `from`, `toward` and `region` are in the painted shape's own frame, so
 * the picture moves with it. Shows in `render` and is baked into the .glb's
 * textures (which turn on by themselves).
 *
 *     body.paint(image("label.png", { from: [0, 0.1, 1], toward: [0, 0.1, 0], size: 0.08 }))
 */
export function image(src: string | Uint8Array, opts: ImageOptions): Picture {
  const where = "image";
  if (typeof opts !== "object" || opts === null) fail(where, "needs options: { from, toward, size }");
  knownKeys(where, opts, ["from", "toward", "up", "size", "perspective", "region", "material", "fade", "opacity", "roughness", "metallic"]);
  const file = pictureFile(where, src);
  const from = vec3(where, "from", opts.from);
  const toward = vec3(where, "toward", opts.toward);
  if (from.every((v, i) => v === toward[i])) fail(where, "from and toward must be different points");
  const view: PictureView = { image: file, from, toward, width: 0 };
  if (opts.up !== undefined) view.up = vec3(where, "up", opts.up);
  if (typeof opts.size === "number") view.width = pos(where, "size", opts.size);
  else if (Array.isArray(opts.size) && opts.size.length === 2) {
    view.width = pos(where, "size[0]", opts.size[0]);
    view.height = pos(where, "size[1]", opts.size[1]);
  } else fail(where, "size must be a width in meters or [width, height]");
  if (opts.perspective) view.perspective = true;
  return new Picture([view], pictureLimits(where, opts));
}

/** One camera of a `guides` folder's cameras.json. */
export interface GuideCamera {
  /** The view's name, also its pictures' names (front, right, iso, -30_15_35, ...). */
  view: string;
  position: Vec3;
  /** Which way the camera looks (unit length). */
  direction: Vec3;
  /** Up in the picture (unit length). */
  up: Vec3;
  /** Right in the picture (unit length). */
  right: Vec3;
  /** Lens angle across the picture in degrees; 0: no perspective (`width` says how wide it is). */
  fov: number;
  /** Without perspective: how wide (and tall) the picture is, in meters. */
  width?: number;
  /** Picture size in pixels: [width, height]. */
  pixels: [number, number];
}

export interface GuideCameras {
  cameras: GuideCamera[];
}

export interface FromViewsOptions extends PictureLimits {
  /** Only these views (default: every camera that has a picture). */
  views?: string[];
  /** The picture file for each view, with {view} for its name (default: {view}.png, else .jpg or .jpeg). */
  files?: string;
}

/**
 * Pictures made from the cameras of `codeto3d guides` (an AI image tool's
 * paintings of the guide views, say), laid back onto the model, as one picture
 * to `paint` with. Reads `cameras.json` and `<view>.png` (or .jpg) from `dir`,
 * or takes the cameras and pictures directly. Each spot takes its color mostly
 * from the view that sees it most squarely, blending smoothly between views, so
 * there are no seams; spots no view sees keep their own color. Paint the shape
 * the guides were made from, where it stood then: the cameras stay where they
 * were in the world, wherever the painted shape is moved later.
 *
 *     export default object("kettle", kettle.paint(fromViews("kettle-guides")))
 */
export function fromViews(dir: string | { cameras: GuideCameras; pictures: Record<string, Uint8Array> }, opts: FromViewsOptions = {}): Picture {
  const where = "fromViews";
  knownKeys(where, opts, ["views", "files", "region", "material", "fade", "opacity", "roughness", "metallic"]);
  let cams: GuideCameras;
  let picture: (view: string) => PictureFile | undefined;
  if (typeof dir === "string") {
    const fs = nodeFs(where);
    const file = `${dir}/cameras.json`;
    if (!fs.existsSync(file)) fail(where, `no ${file} (make one with: codeto3d guides model.ts -o ${dir})`);
    try {
      cams = JSON.parse(fs.readFileSync(file, "utf8")) as GuideCameras;
    } catch (e) {
      fail(where, `${file}: ${(e as Error).message}`);
    }
    const patterns = opts.files ? [opts.files] : ["{view}.png", "{view}.jpg", "{view}.jpeg"];
    picture = (view) => {
      for (const p of patterns) {
        const path = `${dir}/${p.replaceAll("{view}", view)}`;
        if (fs.existsSync(path)) return pictureFile(where, path);
      }
      return undefined;
    };
  } else {
    if (typeof dir !== "object" || dir === null || !dir.cameras || !dir.pictures) fail(where, "expected a folder, or { cameras, pictures }");
    cams = dir.cameras;
    picture = (view) => (dir.pictures[view] ? new PictureFile(`pictures.${view}`, dir.pictures[view]!) : undefined);
  }
  if (!Array.isArray(cams?.cameras)) fail(where, "cameras.json has no cameras list");
  const want = opts.views;
  const views: PictureView[] = [];
  for (const c of cams.cameras) {
    if (want && !want.includes(c.view)) continue;
    const img = picture(c.view);
    if (!img) {
      if (want) fail(where, `no picture for view ${c.view}`);
      continue;
    }
    const from = vec3(where, `${c.view}.position`, c.position);
    const dirv = vec3(where, `${c.view}.direction`, c.direction);
    const toward: Vec3 = [from[0] + dirv[0], from[1] + dirv[1], from[2] + dirv[2]];
    const [pw, ph] = c.pixels ?? [1, 1];
    const view: PictureView = { image: img, from, toward, up: vec3(where, `${c.view}.up`, c.up), width: 0 };
    if (c.fov > 0) {
      // One meter out, the picture is this wide.
      view.width = 2 * Math.tan((c.fov * Math.PI) / 360);
      view.perspective = true;
    } else view.width = pos(where, `${c.view}.width`, c.width);
    view.height = (view.width * ph) / pw;
    views.push(view);
  }
  if (want) for (const v of want) if (!cams.cameras.some((c) => c.view === v)) fail(where, `no camera named ${v} (cameras: ${cams.cameras.map((c) => c.view).join(", ")})`);
  if (!views.length) fail(where, `no pictures found for any camera (${cams.cameras.map((c) => c.view).join(", ")}); put <view>.png next to cameras.json`);
  // The cameras stood in the world, wherever the painted shape sits.
  return new Picture(views, { ...pictureLimits(where, opts), space: "world" });
}

export interface TubeOptions {
  /** Radius at the last point (default: same as the first): a tapering tube. */
  radiusEnd?: number;
  /** Bend smoothly through the points instead of going straight between them. */
  smooth?: boolean;
  /** Join the last point back to the first (a ring, a loop). */
  closed?: boolean;
  /** With `smooth`: straight pieces per span between two points (default 8). */
  steps?: number;
}

/**
 * A round tube through a list of points: cables, pipes, handles, tails, vines.
 * Straight from point to point, or a smooth curve with `smooth: true`.
 */
export function tube(points: Vec3[], radius: number, opts: TubeOptions = {}): Shape {
  if (!Array.isArray(points) || points.length < 2) fail("tube", "needs at least 2 points");
  knownKeys("tube", opts, ["radiusEnd", "smooth", "closed", "steps"]);
  const pts0 = points.map((p, i) => vec3("tube", `points[${i}]`, p));
  const r0 = pos("tube", "radius", radius);
  const r1 = opts.radiusEnd === undefined ? r0 : nonNeg("tube", "radiusEnd", opts.radiusEnd);
  const steps = opts.steps === undefined ? 8 : pos("tube", "steps", opts.steps);
  if (!Number.isInteger(steps)) fail("tube", "steps must be a whole number");
  const closed = !!opts.closed;
  let pts = opts.smooth ? smoothPath(pts0, steps, closed) : closed ? [...pts0, pts0[0]!] : pts0;
  // Drop repeated points (zero-length pieces).
  pts = pts.filter((p, i) => i === 0 || Math.hypot(p[0] - pts[i - 1]![0], p[1] - pts[i - 1]![1], p[2] - pts[i - 1]![2]) > 1e-9);
  if (pts.length < 2) fail("tube", "the points are all the same");
  // Radius changes with distance along the tube.
  const lens = [0];
  for (let i = 1; i < pts.length; i++) {
    const [a, b] = [pts[i - 1]!, pts[i]!];
    lens.push(lens[i - 1]! + Math.hypot(b[0] - a[0], b[1] - a[1], b[2] - a[2]));
  }
  const total = lens[lens.length - 1]!;
  const r = (i: number) => r0 + (r1 - r0) * (lens[i]! / total);
  const pieces: Shape[] = [];
  for (let i = 1; i < pts.length; i++) {
    const [ra, rb] = [r(i - 1), r(i)];
    pieces.push(capsule(pts[i - 1]!, pts[i]!, Math.max(ra, 1e-6), ra === rb ? undefined : rb));
  }
  return pieces.length === 1 ? pieces[0]! : union(...pieces);
}

/**
 * A coil spring (or a screw thread, a spiral staircase rail) around the Y axis,
 * starting at the origin and rising by `pitch` per turn. `wire` is the
 * thickness (radius) of the wire.
 */
export function helix(radius: number, pitch: number, turns: number, wire: number): Shape {
  const R = pos("helix", "radius", radius);
  const P = num("helix", "pitch", pitch);
  const T = pos("helix", "turns", turns);
  const W = pos("helix", "wire", wire);
  const n = Math.max(8, Math.ceil(T * 24));
  const pts: Vec3[] = [];
  for (let i = 0; i <= n; i++) {
    const a = (i / n) * T * 2 * Math.PI;
    pts.push([R * Math.cos(a), (P * a) / (2 * Math.PI), R * Math.sin(a)]);
  }
  return tube(pts, W);
}

/** A wheel a belt or chain wraps (see `beltPath`). */
export interface BeltWheel {
  /** Center, in the belt's plane. */
  at: Vec2;
  /** Radius where the belt runs (a sprocket's pitch radius). */
  radius: number;
  /** The belt runs past the wheel's outside edge pushed inward (a tensioner), not around it. */
  inside?: boolean;
}

/**
 * Evenly spaced points along a closed belt or chain wrapped around wheels in a
 * plane: a bike chain over a chainring, a cog and two derailleur pulleys, a fan
 * belt, a tank track. List the wheels in the order the belt meets them going
 * counterclockwise. `spacing` (a chain's link length) is stretched a little so a
 * whole number of points closes the loop. Each point has its place and the angle
 * (degrees, counterclockwise from +X) the belt runs there: put a link drawn along
 * +X at each with `.rotate(0, 0, p.angle).move(p.at[0], p.at[1], 0)`, or pass
 * the points to `tube` for a belt.
 */
export function beltPath(
  wheels: BeltWheel[],
  spacing: number,
): { points: { at: Vec2; angle: number }[]; length: number; spacing: number; band: (thickness: number) => { outer: Vec2[]; inner: Vec2[] } } {
  const where = "beltPath";
  if (!Array.isArray(wheels) || wheels.length < 2) fail(where, "give at least 2 wheels");
  const sp = pos(where, "spacing", spacing);
  const ws = wheels.map((w, i) => {
    knownKeys(`${where} wheel ${i}`, w, ["at", "radius", "inside"]);
    const at = w.at;
    if (!Array.isArray(at) || at.length !== 2 || !at.every((v) => typeof v === "number" && Number.isFinite(v))) fail(where, `wheel ${i}: at must be [x, y]`);
    const r = pos(where, `wheel ${i} radius`, w.radius);
    return { c: at, r: w.inside ? -r : r };
  });
  const n = ws.length;
  // The straight run from wheel i to the next: it leaves i and meets j at the
  // points where the belt touches each (a wheel's center on the belt's left,
  // an inside wheel's on its right).
  type Run = { from: Vec2; to: Vec2; angle: number };
  const runs: Run[] = [];
  for (let i = 0; i < n; i++) {
    const a = ws[i]!, b = ws[(i + 1) % n]!;
    const D = [b.c[0] - a.c[0], b.c[1] - a.c[1]];
    const len = Math.hypot(D[0]!, D[1]!);
    const dr = b.r - a.r;
    if (len <= Math.abs(dr) + 1e-9) fail(where, `wheels ${i} and ${(i + 1) % n} overlap, so no straight run joins them`);
    const th = Math.atan2(D[1]!, D[0]!) - Math.asin(dr / len);
    const L = [-Math.sin(th), Math.cos(th)];
    runs.push({
      from: [a.c[0] - a.r * L[0]!, a.c[1] - a.r * L[1]!],
      to: [b.c[0] - b.r * L[0]!, b.c[1] - b.r * L[1]!],
      angle: th,
    });
  }
  // Pieces: run i, then the arc on wheel i+1 from where run i meets it to where
  // run i+1 leaves it.
  type Piece = { len: number; at: (t: number) => [Vec2, number] };
  const pieces: Piece[] = [];
  const TAU = 2 * Math.PI;
  for (let i = 0; i < n; i++) {
    const run = runs[i]!;
    const rl = Math.hypot(run.to[0] - run.from[0], run.to[1] - run.from[1]);
    pieces.push({ len: rl, at: (t) => [[run.from[0] + (run.to[0] - run.from[0]) * (t / rl), run.from[1] + (run.to[1] - run.from[1]) * (t / rl)], run.angle] });
    const w = ws[(i + 1) % n]!;
    const next = runs[(i + 1) % n]!;
    const a0 = Math.atan2(run.to[1] - w.c[1], run.to[0] - w.c[0]);
    const a1 = Math.atan2(next.from[1] - w.c[1], next.from[0] - w.c[0]);
    const dir = w.r > 0 ? 1 : -1;
    let sweep = (((a1 - a0) * dir) % TAU + TAU) % TAU;
    if (sweep > TAU - 1e-9) sweep = 0;
    const rad = Math.abs(w.r);
    pieces.push({
      len: rad * sweep,
      at: (t) => {
        const a = a0 + (dir * t) / rad;
        return [[w.c[0] + rad * Math.cos(a), w.c[1] + rad * Math.sin(a)], a + (dir * Math.PI) / 2];
      },
    });
  }
  const total = pieces.reduce((s, p) => s + p.len, 0);
  const count = Math.max(3, Math.round(total / sp));
  const step = total / count;
  const points: { at: Vec2; angle: number }[] = [];
  let k = 0, start = 0;
  for (let m = 0; m < count; m++) {
    const d = m * step;
    while (k < pieces.length - 1 && d > start + pieces[k]!.len) {
      start += pieces[k]!.len;
      k++;
    }
    const [at, ang] = pieces[k]!.at(Math.min(d - start, pieces[k]!.len));
    let deg = (ang * 180) / Math.PI;
    deg = ((deg % 360) + 540) % 360 - 180;
    points.push({ at, angle: Math.round(deg * 1e6) / 1e6 });
  }
  // A flat belt: the path moved out and in by half the thickness, as two
  // closed outlines (counterclockwise) for `subtract(extrude(outer), extrude(inner))`.
  const band = (thickness: number) => {
    const h = pos(`${where}.band`, "thickness", thickness) / 2;
    const side = (k: number): Vec2[] =>
      points.map((p) => {
        const a = (p.angle * Math.PI) / 180;
        // The belt's left (inside of the loop) is (-sin, cos).
        return [p.at[0] + k * h * Math.sin(a), p.at[1] - k * h * Math.cos(a)];
      });
    return { outer: side(1), inner: side(-1) };
  };
  return { points, length: total, spacing: step, band };
}

/**
 * `count` copies of a shape around the Y axis, evenly spaced (copy 0 is the
 * shape itself). Unlike `radialRepeat`, copies may overlap each other and may
 * reach across the axis (petals, gear teeth that touch, spokes through the hub).
 * Costs one copy per count, so prefer `radialRepeat` for many small copies.
 */
export function around(shape: Shape, count: number): Shape {
  if (!isShape(shape)) fail("around", "expected a shape");
  const n = pos("around", "count", count);
  if (!Number.isInteger(n)) fail("around", "count must be a whole number");
  const copies: Shape[] = [];
  for (let i = 0; i < n; i++) copies.push(i === 0 ? shape : shape.rotate(0, (-360 * i) / n, 0));
  return copies.length === 1 ? shape : union(...copies);
}

// ---- text ----

type Stroke = number[][];
const O_: Stroke = [[1, 0], [0, 1], [0, 5], [1, 6], [3, 6], [4, 5], [4, 1], [3, 0], [1, 0]];
const P_: Stroke = [[0, 0], [0, 6], [3, 6], [4, 5], [4, 4], [3, 3], [0, 3]];
/**
 * A simple stroke font: each character is a few lines on a grid 4 wide and 6 tall
 * (baseline at 0). A stroke of one point is a dot.
 */
const FONT: Record<string, Stroke[]> = {
  A: [[[0, 0], [0, 4], [2, 6], [4, 4], [4, 0]], [[0, 2.6], [4, 2.6]]],
  B: [[[0, 0], [0, 6], [3, 6], [4, 5], [4, 4], [3, 3], [0, 3]], [[3, 3], [4, 2], [4, 1], [3, 0], [0, 0]]],
  C: [[[4, 5], [3, 6], [1, 6], [0, 5], [0, 1], [1, 0], [3, 0], [4, 1]]],
  D: [[[0, 0], [0, 6], [2, 6], [4, 4], [4, 2], [2, 0], [0, 0]]],
  E: [[[4, 6], [0, 6], [0, 0], [4, 0]], [[0, 3], [3, 3]]],
  F: [[[4, 6], [0, 6], [0, 0]], [[0, 3], [3, 3]]],
  G: [[[4, 5], [3, 6], [1, 6], [0, 5], [0, 1], [1, 0], [3, 0], [4, 1], [4, 3], [2, 3]]],
  H: [[[0, 0], [0, 6]], [[4, 0], [4, 6]], [[0, 3], [4, 3]]],
  I: [[[0, 6], [2, 6]], [[1, 6], [1, 0]], [[0, 0], [2, 0]]],
  J: [[[4, 6], [4, 1], [3, 0], [1, 0], [0, 1]]],
  K: [[[0, 0], [0, 6]], [[4, 6], [0, 2]], [[1.4, 3.4], [4, 0]]],
  L: [[[0, 6], [0, 0], [4, 0]]],
  M: [[[0, 0], [0, 6], [2, 3], [4, 6], [4, 0]]],
  N: [[[0, 0], [0, 6], [4, 0], [4, 6]]],
  O: [O_],
  P: [P_],
  Q: [O_, [[2.5, 1.5], [4, 0]]],
  R: [P_, [[2, 3], [4, 0]]],
  S: [[[4, 5], [3, 6], [1, 6], [0, 5], [0, 4], [1, 3], [3, 3], [4, 2], [4, 1], [3, 0], [1, 0], [0, 1]]],
  T: [[[0, 6], [4, 6]], [[2, 6], [2, 0]]],
  U: [[[0, 6], [0, 1], [1, 0], [3, 0], [4, 1], [4, 6]]],
  V: [[[0, 6], [2, 0], [4, 6]]],
  W: [[[0, 6], [1, 0], [2, 4], [3, 0], [4, 6]]],
  X: [[[0, 0], [4, 6]], [[0, 6], [4, 0]]],
  Y: [[[0, 6], [2, 3], [4, 6]], [[2, 3], [2, 0]]],
  Z: [[[0, 6], [4, 6], [0, 0], [4, 0]]],
  "0": [[[1, 0], [0, 1], [0, 5], [1, 6], [2, 6], [3, 5], [3, 1], [2, 0], [1, 0]]],
  "1": [[[0, 5], [1, 6], [1, 0]], [[0, 0], [2, 0]]],
  "2": [[[0, 5], [1, 6], [3, 6], [4, 5], [4, 4], [0, 0], [4, 0]]],
  "3": [[[0, 5], [1, 6], [3, 6], [4, 5], [4, 4], [3, 3], [1.5, 3]], [[3, 3], [4, 2], [4, 1], [3, 0], [1, 0], [0, 1]]],
  "4": [[[3, 0], [3, 6], [0, 2], [4, 2]]],
  "5": [[[4, 6], [0, 6], [0, 3.5], [3, 3.5], [4, 2.5], [4, 1], [3, 0], [1, 0], [0, 1]]],
  "6": [[[4, 5], [3, 6], [1, 6], [0, 5], [0, 1], [1, 0], [3, 0], [4, 1], [4, 2], [3, 3], [1, 3], [0, 2]]],
  "7": [[[0, 6], [4, 6], [1.5, 0]]],
  "8": [[[1, 3], [0, 4], [0, 5], [1, 6], [3, 6], [4, 5], [4, 4], [3, 3], [1, 3], [0, 2], [0, 1], [1, 0], [3, 0], [4, 1], [4, 2], [3, 3]]],
  "9": [[[0, 1], [1, 0], [3, 0], [4, 1], [4, 5], [3, 6], [1, 6], [0, 5], [0, 4], [1, 3], [3, 3], [4, 4]]],
  ".": [[[0, 0]]],
  ",": [[[0.5, 0.3], [0, -1]]],
  ":": [[[0, 1]], [[0, 4]]],
  ";": [[[0, 4]], [[0.5, 1], [0, -0.5]]],
  "!": [[[0, 6], [0, 2]], [[0, 0]]],
  "?": [[[0, 5], [1, 6], [3, 6], [4, 5], [4, 4], [2, 2.6], [2, 1.8]], [[2, 0]]],
  "'": [[[0, 6], [0, 4.5]]],
  '"': [[[0, 6], [0, 4.5]], [[1.4, 6], [1.4, 4.5]]],
  "-": [[[0, 3], [2.5, 3]]],
  "+": [[[0, 3], [3, 3]], [[1.5, 1.5], [1.5, 4.5]]],
  "=": [[[0, 2], [3, 2]], [[0, 4], [3, 4]]],
  "_": [[[0, -0.5], [4, -0.5]]],
  "/": [[[0, 0], [3, 6]]],
  "(": [[[1.4, 6.5], [0.4, 5], [0, 3], [0.4, 1], [1.4, -0.5]]],
  ")": [[[0, 6.5], [1, 5], [1.4, 3], [1, 1], [0, -0.5]]],
  "<": [[[3, 5], [0, 3], [3, 1]]],
  ">": [[[0, 5], [3, 3], [0, 1]]],
  "*": [[[1.5, 4.8], [1.5, 1.2]], [[0, 4], [3, 2]], [[0, 2], [3, 4]]],
  "#": [[[1, 0], [1.5, 6]], [[2.5, 0], [3, 6]], [[0, 2], [4, 2]], [[0, 4], [4, 4]]],
  "%": [[[0, 0], [4, 6]], [[0.5, 5]], [[3.5, 1]]],
  "°": [[[0, 5], [0.5, 5.5], [1, 5], [0.5, 4.5], [0, 5]]],
};

/** Signs drawn as more than one separate piece. */
const PIECES: Record<string, number> = { ":": 2, ";": 2, "!": 2, "?": 2, '"': 2, "=": 2, "%": 3 };

export interface TextOptions {
  /** How tall capital letters are (default 1). */
  height?: number;
  /** Stroke thickness as a share of the height (default 0.12). */
  weight?: number;
  /** Extra space between letters, as a share of the height (default 0). */
  spacing?: number;
  /** Which way the lines line up on x = 0 (default "center"). */
  align?: "left" | "center" | "right";
  /**
   * Make the letters this thick along z, with flat front and back faces: raised
   * letters on a panel, or a deep paint region that reaches a surface a little in
   * front of or behind z = 0. Without it the strokes are round and only
   * `height * weight` thick (half sunk into a surface they look like piped lettering).
   * With a `font`, the default is `height * 0.12`.
   */
  depth?: number;
  /**
   * Letters from a real font (`font("arial")`, or its name): exact filled outlines,
   * any character the font has. Without it, the built-in round-stroke letters.
   */
  font?: Font | string;
  /** With a `font`: distance between baselines, as a share of the height. */
  lineHeight?: number;
  /** With a `font`: the widest the text may be; wider text shrinks to fit. */
  maxWidth?: number;
}

/**
 * Text made of round strokes, standing in the XY plane and facing +Z (read from the
 * front). The first line's baseline is at y = 0; more lines ("\n") go down. Capital
 * letters, digits and common signs; lowercase letters are drawn as small capitals.
 * Use it as a shape (raised or cut letters) or as a `paint` region (printed labels).
 */
export function text(str: string, opts: TextOptions = {}): Shape {
  if (typeof str !== "string") fail("text", "expected a string");
  knownKeys("text", opts, ["height", "weight", "spacing", "align", "depth", "font", "lineHeight", "maxWidth"]);
  if (opts.font !== undefined) {
    if (opts.weight !== undefined) fail("text", "weight is for the built-in stroke letters; a font has its own (load a bold file for bold)");
    const f = opts.font instanceof Font ? opts.font : font(opts.font);
    const h = opts.height === undefined ? 1 : pos("text", "height", opts.height);
    const { font: _f, depth, weight: _w, ...rest } = opts;
    const d = f.text(str, rest);
    if (d.placed.length === 0) fail("text", "nothing to draw (the text is empty)");
    const shape = d.shape(depth === undefined ? h * 0.12 : pos("text", "depth", depth));
    // One piece per outline that is not a hole ("i" is two, "O" one), as long as
    // letters keep their normal spacing.
    let pieces = 0;
    for (const fill of d.fills) {
      const areas = fill.map((c) => c.reduce((a, p, i) => a + p[0] * c[(i + 1) % c.length]![1] - c[(i + 1) % c.length]![0] * p[1], 0));
      const big = areas.reduce((a, b) => (Math.abs(b) > Math.abs(a) ? b : a), 0);
      pieces += areas.filter((a) => a * big > 0).length;
    }
    return (opts.spacing ?? 0) >= 0 ? new Shape(shape.ir, pieces) : shape;
  }
  if (opts.lineHeight !== undefined || opts.maxWidth !== undefined) fail("text", "lineHeight and maxWidth need a font");
  const h = opts.height === undefined ? 1 : pos("text", "height", opts.height);
  const weight = opts.weight === undefined ? 0.12 : pos("text", "weight", opts.weight);
  const spacing = opts.spacing === undefined ? 0 : num("text", "spacing", opts.spacing);
  const align = opts.align ?? "center";
  if (!["left", "center", "right"].includes(align)) fail("text", `align must be "left", "center" or "right", got ${JSON.stringify(align)}`);
  const u = h / 6; // one grid unit
  const r = (weight * h) / 2;
  const gap = 2 * u + 2 * r + spacing * h;
  const parts: Shape[] = [];
  const lo = [Infinity, Infinity];
  const hi = [-Infinity, -Infinity];
  const lines = str.split("\n");
  // Separate pieces: one per letter, more for signs made of several bits (":").
  let pieces = 0;
  lines.forEach((line, li) => {
    const placed: { strokes: Stroke[]; x: number; s: number }[] = [];
    let x = 0;
    for (const ch of line) {
      if (ch === " " || ch === "\t") {
        x += 3 * u + gap / 2;
        continue;
      }
      const small = ch !== ch.toUpperCase();
      const g = FONT[ch.toUpperCase()];
      pieces += PIECES[ch.toUpperCase()] ?? 1;
      if (!g) fail("text", `no letter for ${JSON.stringify(ch)} (there are A-Z, 0-9 and ${Object.keys(FONT).filter((k) => !/[A-Z0-9]/.test(k)).join(" ")})`);
      const s = small ? 0.72 : 1;
      const xs = g.flat().map((p) => p[0]!);
      const x0 = Math.min(...xs);
      placed.push({ strokes: g.map((st) => st.map(([px, py]) => [px! - x0, py!])), x, s });
      x += (Math.max(...xs) - x0) * u * s + gap;
    }
    const width = Math.max(0, x - gap);
    const shift = align === "left" ? 0 : align === "right" ? -width : -width / 2;
    const y = -li * h * 1.6;
    for (const { strokes, x: gx, s } of placed) {
      for (const st of strokes) {
        const pts: Vec3[] = st.map(([px, py]) => [shift + gx + px! * u * s, y + py! * u * s, 0]);
        for (const p of pts) {
          lo[0] = Math.min(lo[0]!, p[0]);
          lo[1] = Math.min(lo[1]!, p[1]);
          hi[0] = Math.max(hi[0]!, p[0]);
          hi[1] = Math.max(hi[1]!, p[1]);
        }
        parts.push(pts.length === 1 ? sphere(r).move(...pts[0]!) : tube(pts, r));
      }
    }
  });
  if (parts.length === 0) fail("text", "nothing to draw (the text is empty)");
  const all = parts.length === 1 ? parts[0]! : union(...parts);
  // Letters only stay apart with the normal spacing.
  const hint = spacing >= 0 ? pieces : undefined;
  if (opts.depth === undefined) return new Shape(all.ir, hint);
  const d = pos("text", "depth", opts.depth);
  // Round strokes are only 2r thick; stretch them along z so a deep cut stays full.
  const stretch = d > 2 * r ? (d / (2 * r)) * 1.1 : 1;
  const body = stretch === 1 ? all : all.scale([1, 1, stretch]);
  const pad = 4 * r;
  const slab = box([hi[0]! - lo[0]! + pad, hi[1]! - lo[1]! + pad, d]).move((lo[0]! + hi[0]!) / 2, (lo[1]! + hi[1]!) / 2, 0);
  return new Shape(intersect(body, slab).ir, hint);
}

// ---- combinations ----

export function union(...s: Shape[]): Shape {
  return new Shape({ op: "union", children: shapes("union", s) });
}

/** Union that blends shapes together over a distance of `k` meters. */
export function smoothUnion(k: number, ...s: Shape[]): Shape {
  return new Shape({ op: "union", children: shapes("smoothUnion", s), smooth: nonNeg("smoothUnion", "k", k) });
}

/** Removes every cut from `base`. */
export function subtract(base: Shape, ...cuts: Shape[]): Shape {
  const [b] = shapes("subtract", [base]);
  return new Shape({ op: "subtract", base: b!, cuts: shapes("subtract", cuts) });
}

export function smoothSubtract(k: number, base: Shape, ...cuts: Shape[]): Shape {
  const [b] = shapes("smoothSubtract", [base]);
  return new Shape({
    op: "subtract",
    base: b!,
    cuts: shapes("smoothSubtract", cuts),
    smooth: nonNeg("smoothSubtract", "k", k),
  });
}

/** Keeps only the space inside all shapes. */
export function intersect(...s: Shape[]): Shape {
  return new Shape({ op: "intersect", children: shapes("intersect", s) });
}

export function smoothIntersect(k: number, ...s: Shape[]): Shape {
  return new Shape({
    op: "intersect",
    children: shapes("smoothIntersect", s),
    smooth: nonNeg("smoothIntersect", "k", k),
  });
}

// ---------------------------------------------------------------------------
// Objects: separate parts in the exported file (glTF nodes)
// ---------------------------------------------------------------------------

export interface ObjectOptions {
  shape?: Shape;
  position?: Vec3;
  rotation?: Vec3;
  scale?: number | Vec3;
  material?: Material | MaterialIR;
  children?: SceneObject[];
  voxelSize?: number;
  tolerance?: number;
  maxTriangles?: number;
  lods?: number[];
  collision?: CollisionKind;
  textureSize?: number;
  textures?: boolean;
  pieces?: number;
  setInto?: string[];
  layered?: boolean;
  skeleton?: Skeleton;
  attach?: string;
  aim?: AimIR;
  followSkin?: boolean;
  place?: PlaceIR[];
  scatter?: ScatterIR;
  rope?: RopeIR;
  strap?: StrapIR;
  cloth?: ClothIR;
  /** Paint on the cloth, in its flat frame (see `SceneObject.paint`). */
  clothPaint?: { region: Shape; blend: number }[];
  /** Strands grown on the object (see `SceneObject.strands`). */
  strands?: StrandsOptions;
}

// ---------------------------------------------------------------------------
// Rigging (spike): bones, skin weights from named parts, poses
// ---------------------------------------------------------------------------

export interface BoneOptions {
  /** The joint: the point this bone rotates around, in the object's space. */
  head: Vec3;
  /** The far end of the bone. */
  tail: Vec3;
  /**
   * Named shape parts (`shape.name(...)`) this bone moves. Vertices in a smooth join
   * between parts are shared by their bones. A part bound to several bones (a mirrored
   * pair, a chain, or one "hooves" part listed on all four pastern bones) is split
   * between them by distance: each spot of it goes with the nearest of those bones,
   * even when the bones also list other parts.
   */
  parts?: string[];
  /** Overrides the skeleton's `orient` for this bone. */
  orient?: Orient;
  /** Degrees of twist around the bone's length; turns its X and Z axes (orient "bone" only). */
  roll?: number;
  /**
   * How far (in the object's own units) this bone reaches past its parts, and how slowly it hands over
   * to the next bone along a chain. Overrides `skeleton.blend`. Bigger = softer bend.
   */
  blend?: number;
  /**
   * How hard this bone pulls where its reach overlaps other bones (default 1).
   * 2 pulls twice as hard, 0.5 half as hard. Use it to move a joint's crease.
   */
  strength?: number;
}

export class Bone {
  readonly kind = "bone" as const;
  constructor(
    readonly name: string,
    readonly opts: BoneOptions,
    readonly children: Bone[] = [],
  ) {
    const where = `bone "${name}"`;
    if (typeof name !== "string" || name.length === 0) fail("bone", "name must be a non-empty string");
    knownKeys(where, opts, ["head", "tail", "parts", "orient", "roll", "blend", "strength"]);
    vec3(where, "head", opts.head);
    vec3(where, "tail", opts.tail);
    if (opts.orient !== undefined && opts.orient !== "object" && opts.orient !== "bone") {
      fail(where, `orient must be "object" or "bone", got ${JSON.stringify(opts.orient)}`);
    }
    if (opts.roll !== undefined) num(where, "roll", opts.roll);
    if (opts.blend !== undefined) pos(where, "blend", opts.blend);
    if (opts.strength !== undefined) {
      const st = pos(where, "strength", opts.strength);
      if (st > 1000) fail(where, `strength must be at most 1000, got ${st}`);
    }
    if (opts.parts !== undefined) {
      if (!Array.isArray(opts.parts) || opts.parts.some((p) => typeof p !== "string" || p.length === 0)) {
        fail(where, 'parts must be a list of part names, like ["arm_l"]');
      }
    }
    for (const c of children) if (!(c instanceof Bone)) fail(where, "children must be bone(...)");
  }
}

/** A bone with child bones. Children rotate with their parent. */
export function bone(name: string, opts: BoneOptions, ...children: Bone[]): Bone {
  return new Bone(name, opts, children);
}

/** A bone's pose: `rotate` (X, Y, Z degrees) or `axis` + `angle`, and/or `translate`. */
export interface BonePose extends BonePoseIR {
  /** Turn around this direction (any length) by `angle` degrees, right-hand rule. */
  axis?: Vec3;
  angle?: number;
}

export type Pose = Record<string, BonePose>;

/**
 * Degrees around X, then Y, then Z (the engine's order) that turn `angle` degrees
 * around `axis`.
 */
function axisAngleToEuler(axis: Vec3, angle: number): Vec3 {
  const len = Math.hypot(axis[0], axis[1], axis[2]);
  const [x, y, z] = [axis[0] / len, axis[1] / len, axis[2] / len];
  const a = (angle * Math.PI) / 180;
  const c = Math.cos(a), sn = Math.sin(a), t = 1 - c;
  // Rotation matrix rows (Rodrigues).
  const r00 = t * x * x + c, r10 = t * x * y + sn * z;
  const r20 = t * x * z - sn * y, r21 = t * y * z + sn * x, r22 = t * z * z + c;
  // R = Rz * Ry * Rx.
  const ry = Math.asin(Math.max(-1, Math.min(1, -r20)));
  let rx: number, rz: number;
  if (Math.abs(r20) < 0.999999) {
    rx = Math.atan2(r21, r22);
    rz = Math.atan2(r10, r00);
  } else {
    // Straight up or down: only X - Z (or X + Z) matters.
    const r01 = t * x * y - sn * z, r11 = t * y * y + c;
    rx = 0;
    rz = Math.atan2(-r01, r11);
  }
  const deg = (v: number) => Math.round(((v * 180) / Math.PI) * 1e6) / 1e6;
  return [deg(rx), deg(ry), deg(rz)];
}

interface SkeletonSettings {
  poses: Record<string, Pose>;
  clips?: Record<string, ClipIR>;
  chainBlend?: number;
  blend?: number;
  smooth?: number;
  orient?: Orient;
}

export class Skeleton {
  readonly kind = "skeleton" as const;
  constructor(
    readonly roots: Bone[],
    readonly settings: SkeletonSettings = { poses: {} },
  ) {}

  private with(patch: Partial<SkeletonSettings>): Skeleton {
    return new Skeleton(this.roots, { ...this.settings, ...patch });
  }

  /** A named pose: bone name -> rotation (degrees) and/or translation from rest. */
  pose(name: string, bones: Pose): Skeleton {
    const known = new Set(this.toIR().bones.map((b) => b.name));
    const out: Pose = {};
    for (const [b, p] of Object.entries(bones)) {
      const where = `pose "${name}"`;
      knownKeys(`${where}.${b}`, p, ["rotate", "translate", "twist", "axis", "angle", "reach", "chain", "pole"]);
      if (!known.has(b)) fail(where, `unknown bone "${b}" (bones: ${[...known].join(", ")})`);
      if (p.rotate) vec3(where, `${b}.rotate`, p.rotate);
      if (p.translate) vec3(where, `${b}.translate`, p.translate);
      if (p.twist !== undefined) num(where, `${b}.twist`, p.twist);
      if (p.reach !== undefined && p.reach !== "rest") {
        if (!Array.isArray(p.reach)) fail(where, `${b}.reach must be a point [x, y, z] or "rest", got ${JSON.stringify(p.reach)}`);
        vec3(where, `${b}.reach`, p.reach);
      }
      if (p.pole) vec3(where, `${b}.pole`, p.pole);
      if (p.chain !== undefined && !(Number.isInteger(p.chain) && p.chain >= 1)) fail(where, `${b}.chain must be a whole number of bones, 1 or more, got ${JSON.stringify(p.chain)}`);
      if ((p.chain !== undefined || p.pole !== undefined) && p.reach === undefined) fail(where, `${b}: chain and pole go with reach`);
      const { axis, angle, ...rest } = p;
      if (axis !== undefined || angle !== undefined) {
        if (p.rotate) fail(where, `${b}: give either rotate or axis + angle, not both`);
        if (axis === undefined || angle === undefined) fail(where, `${b}: axis and angle go together`);
        vec3(where, `${b}.axis`, axis);
        num(where, `${b}.angle`, angle);
        if (Math.hypot(axis[0], axis[1], axis[2]) === 0) fail(where, `${b}: axis must not be [0, 0, 0]`);
        out[b] = { ...rest, rotate: axisAngleToEuler(axis, angle) };
      } else {
        out[b] = rest;
      }
    }
    return this.with({ poses: { ...this.settings.poses, [name]: out } });
  }

  /**
   * A named animation made of this skeleton's poses: `keys` are [seconds, pose
   * name] ("rest" is the rest pose), times going up. Exported as a glTF animation
   * (every bone keyed), so a player plays it by name. `loop: true` makes the
   * motion run on through the seam (give the last key the first key's pose);
   * `ease: "linear"` goes straight from key to key instead of along a smooth curve.
   *   rig.clip("walk", [[0, "step_l"], [0.5, "step_r"], [1, "step_l"]], { loop: true })
   */
  clip(name: string, keys: [number, string][], opts: { loop?: boolean; ease?: "smooth" | "linear" } = {}): Skeleton {
    const where = `clip "${name}"`;
    if (!Array.isArray(keys) || keys.length === 0) fail(where, "needs at least one [seconds, pose] key");
    knownKeys(where, opts, ["loop", "ease"]);
    let last = -Infinity;
    for (const k of keys) {
      if (!Array.isArray(k) || k.length !== 2 || typeof k[1] !== "string") fail(where, `each key is [seconds, "pose"], got ${JSON.stringify(k)}`);
      const t = num(where, "key time", k[0]);
      if (t < 0) fail(where, `key times are seconds from 0, got ${t}`);
      if (t <= last) fail(where, `key times must go up, ${t} comes after ${last}`);
      last = t;
      if (k[1] !== "rest" && !(k[1] in this.settings.poses)) fail(where, `unknown pose "${k[1]}" (poses: rest, ${Object.keys(this.settings.poses).join(", ")}); add the pose before the clip`);
    }
    if (opts.ease !== undefined && opts.ease !== "smooth" && opts.ease !== "linear") fail(where, `ease must be "smooth" or "linear", got ${JSON.stringify(opts.ease)}`);
    if (opts.loop && keys.length < 2) fail(where, "a looping clip needs at least two keys");
    const c: ClipIR = { keys: keys.map(([t, p]) => [t, p]) };
    if (opts.loop) c.loop = true;
    if (opts.ease) c.ease = opts.ease;
    return this.with({ clips: { ...(this.settings.clips ?? {}), [name]: c } });
  }

  /** How far (meters) a bone's influence reaches past its parts. */
  blend(meters: number): Skeleton {
    return this.with({ blend: pos("skeleton.blend", "meters", meters) });
  }

  /**
   * Softer bends along chains of bones (tentacles, tails, necks, cables): each
   * bone that moves the mesh next to its parent or child hands over along at
   * least `share` (0 to 1) of the shorter bone's length, instead of within a few
   * voxels (`blend`). 0.5 curls a 7-bone tentacle smoothly where it would fold in
   * sharp corners. Leave it off for machines that should bend at hard joints.
   */
  chainBlend(share: number): Skeleton {
    const v = num("skeleton.chainBlend", "share", share);
    if (!(v >= 0 && v <= 1)) fail("skeleton.chainBlend", `share must be from 0 to 1 (of each bone's length), got ${v}`);
    return this.with({ chainBlend: v });
  }

  /**
   * Blurs the skin weights along the mesh `rounds` times (0 to 100). A few rounds
   * (3 to 10) soften creases where parts meet; many rounds make everything rubbery.
   */
  smooth(rounds: number): Skeleton {
    const r = nonNeg("skeleton.smooth", "rounds", rounds);
    if (!Number.isInteger(r) || r > 100) fail("skeleton.smooth", `rounds must be a whole number from 0 to 100, got ${r}`);
    return this.with({ smooth: r });
  }

  /**
   * Rest orientation of every bone. "object" (default): pose rotations use the
   * object's axes. "bone": each bone's Y axis points from head to tail, as in Blender
   * and most animation tools, and pose rotations use the bone's own axes.
   */
  orient(mode: Orient): Skeleton {
    if (mode !== "object" && mode !== "bone") fail("skeleton.orient", `expected "object" or "bone", got ${JSON.stringify(mode)}`);
    return this.with({ orient: mode });
  }

  toIR(): SkeletonIR {
    const bones: BoneIR[] = [];
    const seen = new Set<string>();
    const walk = (b: Bone, parent?: string) => {
      const where = `bone "${b.name}"`;
      if (seen.has(b.name)) fail(where, "two bones have this name; bone names must be unique");
      seen.add(b.name);
      const orient = b.opts.orient ?? this.settings.orient ?? "object";
      if (b.opts.roll && orient !== "bone") fail(where, 'roll only works with orient "bone"');
      if (orient === "bone") {
        const [h, t] = [b.opts.head, b.opts.tail];
        if (Math.hypot(t[0] - h[0], t[1] - h[1], t[2] - h[2]) < 1e-6) {
          fail(where, 'head and tail are the same point; orient "bone" needs a direction');
        }
      }
      const ir: BoneIR = { name: b.name, head: b.opts.head, tail: b.opts.tail };
      if (parent) ir.parent = parent;
      if (b.opts.parts?.length) ir.parts = b.opts.parts;
      if (b.opts.orient) ir.orient = b.opts.orient;
      if (b.opts.roll) ir.roll = b.opts.roll;
      if (b.opts.blend !== undefined) ir.blend = b.opts.blend;
      if (b.opts.strength !== undefined) ir.strength = b.opts.strength;
      bones.push(ir);
      for (const c of b.children) walk(c, b.name);
    };
    for (const r of this.roots) walk(r);
    const ir: SkeletonIR = { bones };
    const st = this.settings;
    if (st.blend !== undefined) ir.blend = st.blend;
    if (st.chainBlend !== undefined) ir.chainBlend = st.chainBlend;
    if (st.smooth) ir.smooth = st.smooth;
    if (st.orient) ir.orient = st.orient;
    if (Object.keys(st.poses).length) ir.poses = st.poses;
    if (st.clips && Object.keys(st.clips).length) ir.clips = st.clips;
    return ir;
  }
}

/** A skeleton made of root bones (usually one). */
export function skeleton(...roots: Bone[]): Skeleton {
  if (roots.length === 0) fail("skeleton", "needs at least one bone");
  for (const r of roots) if (!(r instanceof Bone)) fail("skeleton", "arguments must be bone(...)");
  return new Skeleton(roots);
}

export class SceneObject {
  readonly kind = "object" as const;
  constructor(
    readonly name: string,
    readonly opts: ObjectOptions = {},
  ) {
    if (typeof name !== "string" || name.length === 0) fail("object", "name must be a non-empty string");
    if (name.includes("/")) fail(`object "${name}"`, 'names must not contain "/" (it separates parent and child in paths)');
    const names = new Set<string>();
    for (const c of opts.children ?? []) {
      if (!(c instanceof SceneObject)) {
        fail(`object "${name}"`, "children must be object(...) or group(...); wrap a shape with object(name, shape)");
      }
      if (names.has(c.name)) fail(`object "${name}"`, `two children are named "${c.name}"; sibling names must be unique`);
      names.add(c.name);
    }
  }

  private with(patch: Partial<ObjectOptions>): SceneObject {
    return new SceneObject(this.name, { ...this.opts, ...patch });
  }

  /** Sets where the object sits relative to its parent. Its shape stays in local space. */
  position(x: number | Vec3, y?: number, z?: number): SceneObject {
    return this.with({ position: xyz(`object "${this.name}".position`, x, y, z) });
  }

  /** Sets the object's rotation in degrees (around X, then Y, then Z). */
  rotation(x: number | Vec3, y?: number, z?: number): SceneObject {
    return this.with({ rotation: xyz(`object "${this.name}".rotation`, x, y, z) });
  }

  scale(x: number | Vec3, y?: number, z?: number): SceneObject {
    return this.with({ scale: xyz(`object "${this.name}".scale`, x, y, z, true) });
  }

  /**
   * Default material for the object's shape. Pass a `material(...)` to share it
   * between objects, or plain properties for a one-off material. On a group
   * (no shape of its own) it goes to every child without a material of its
   * own, and on through groups inside it. `change` changes the pattern for this
   * object only (its grain `axis`, say): see `Material.with`.
   */
  material(m: Material | MaterialOptions, change?: PatternChange): SceneObject {
    if (change !== undefined) m = (isMaterial(m) ? m : material(m)).with(change);
    if (isMaterial(m)) return this.with({ material: m });
    // A name makes it a real (named) material in the file.
    if ((m as MaterialOptions).name !== undefined) return this.with({ material: material(m) });
    const props = materialProps(`object "${this.name}".material`, m);
    const prev = this.opts.material;
    return this.with({ material: prev && !isMaterial(prev) ? { ...prev, ...props } : props });
  }

  /** Adds child objects. They move with this object. */
  add(...children: SceneObject[]): SceneObject {
    if (this.opts.followSkin) {
      fail(`object "${this.name}".add`, "a followSkin object cannot have children; add them to the skinned parent (with followSkin or attach)");
    }
    return this.with({ children: [...(this.opts.children ?? []), ...children] });
  }

  /** Mesh detail for this object only. */
  voxelSize(size: number): SceneObject {
    return this.with({ voxelSize: pos(`object "${this.name}".voxelSize`, "size", size) });
  }

  /** Simplification tolerance for this object only (meters; 0 = no simplification). */
  tolerance(meters: number): SceneObject {
    return this.with({ tolerance: nonNeg(`object "${this.name}".tolerance`, "meters", meters) });
  }

  /**
   * Triangle budget: keep simplifying past the tolerance until at most this many
   * triangles remain (e.g. for a low LOD).
   */
  /**
   * Size of this object's baked pictures (pixels per side, 64 to 8192): more
   * for a dial with fine print, less for small or plain parts. Each doubling
   * makes the file about four times bigger. It also bakes this object when the
   * scene's textures are automatic (see `textures`).
   */
  textureSize(pixels: number): SceneObject {
    const v = pos(`object "${this.name}".textureSize`, "pixels", pixels);
    if (!Number.isInteger(v) || v < 64 || v > 8192) fail(`object "${this.name}".textureSize`, `must be a whole number from 64 to 8192, got ${v}`);
    return this.with({ textureSize: v });
  }

  /**
   * Bake this object's surface into pictures (`true`), or not (`false`),
   * whatever the scene's `textures` setting says (unless the scene sets
   * `textures: false`). Painted ink, lines and labels then need no mesh edges
   * along their borders: sheet music drawn as paint went from 132,840
   * triangles to a few dozen.
   */
  textures(on = true): SceneObject {
    if (typeof on !== "boolean") fail(`object "${this.name}".textures`, "expects true or false");
    return this.with({ textures: on });
  }

  maxTriangles(n: number): SceneObject {
    const v = pos(`object "${this.name}".maxTriangles`, "n", n);
    if (!Number.isInteger(v)) fail(`object "${this.name}".maxTriangles`, "must be a whole number");
    return this.with({ maxTriangles: v });
  }

  /**
   * Lower-detail versions for far away: each a share of the full triangle count,
   * most detailed first. `.lods(0.5, 0.2)`: one at half the triangles, one at a
   * fifth. Written as glTF MSFT_lod (readers without it show the full mesh).
   */
  lods(...shares: number[]): SceneObject {
    const who = `object "${this.name}".lods`;
    if (shares.length < 1 || shares.length > 4) fail(who, `give 1 to 4 shares, got ${shares.length}`);
    shares.forEach((f, i) => {
      if (typeof f !== "number" || !(f > 0 && f < 1)) fail(who, `each share must be above 0 and below 1, got ${f}`);
      if (i > 0 && !(f < shares[i - 1]!)) fail(who, `shares must get smaller (most detailed first), got ${shares.join(", ")}`);
    });
    return this.with({ lods: shares });
  }

  /**
   * A collision shape for physics engines, fitted to the finished mesh and
   * written as glTF KHR_physics_rigid_bodies (a still collider; the engine can
   * make it move). "box", "sphere", "capsule" and "cylinder" are simple and fast;
   * "hull" wraps the object tightly with no dents (a cup's hull has no hole);
   * "mesh" is the triangles themselves, for still things like floors and
   * buildings; "auto" picks the simple shape that fits, else a hull; "none" for
   * no shape (to opt out of the scene's `collision`).
   */
  collision(kind: CollisionKind): SceneObject {
    if (!COLLISION_KINDS.includes(kind)) fail(`object "${this.name}".collision`, `must be one of ${COLLISION_KINDS.join(", ")}, got ${JSON.stringify(kind)}`);
    return this.with({ collision: kind });
  }

  /**
   * How many separate pieces this object is meant to be (a pair of eyes: 2, a
   * chain: its links). Inspect then warns only when the count is different.
   */
  pieces(n: number): SceneObject {
    const v = pos(`object "${this.name}".pieces`, "n", n);
    if (!Number.isInteger(v)) fail(`object "${this.name}".pieces`, "must be a whole number");
    return this.with({ pieces: v });
  }

  /**
   * Objects this one is set into on purpose, by name or path (frets in a fretboard,
   * a gauge sunk into a panel, feet pressed into a base). `check` lists those
   * overlaps apart, so the ones that are mistakes stand out. A name covers that
   * object and everything in it (`"deck"` and `"deck/*"` mean the same); on a
   * group, this covers everything in the group. `"*"`: set into anything (corals
   * sunk into rock and sand). A name that matches no object is an error.
   */
  setInto(...names: string[]): SceneObject {
    if (!names.length || names.some((n) => typeof n !== "string" || !n)) fail(`object "${this.name}".setInto`, 'give one or more object names (or "*" for anything)');
    return this.with({ setInto: [...(this.opts.setInto ?? []), ...names] });
  }

  /**
   * The objects in this group may overlap each other on purpose (layered armor
   * plates, shingles, a stack of cloth): `check` lists those overlaps apart.
   * Overlaps with things outside the group are still checked.
   */
  layered(): SceneObject {
    return this.with({ layered: true });
  }

  /** Bones that deform this object's mesh. Child objects can `attach` to them. */
  skeleton(sk: Skeleton): SceneObject {
    if (!(sk instanceof Skeleton)) fail(`object "${this.name}".skeleton`, "expected skeleton(...)");
    if (this.opts.followSkin) fail(`object "${this.name}".skeleton`, "an object that uses followSkin cannot have its own skeleton");
    return this.with({ skeleton: sk });
  }

  /**
   * Follow a bone of the parent object's skeleton rigidly (a hat on a head).
   *
   * `{ pivot, aim: [bone, point] }` also turns the object around `pivot` (a point
   * that moves with this bone) so it keeps pointing at `point` on another bone,
   * like one half of a piston between two bones: model it at rest pointing from
   * `pivot` at `point` (all points in the parent object's space, at rest). It
   * keeps its length; see `piston()` for both halves. (A rigged .glb carries
   * only the bone; posed renders and builds also turn it.)
   *
   *     object("cyl", cylinderShape).attach("thigh", { pivot: [0.7, 2, -0.16], aim: ["shin", [0.66, 0.95, -0.12]] })
   */
  attach(boneName: string, opts?: { pivot: Vec3; aim: [string, Vec3] }): SceneObject {
    const who = `object "${this.name}".attach`;
    if (typeof boneName !== "string" || boneName.length === 0) fail(who, "expected a bone name");
    if (this.opts.followSkin) fail(who, "use attach (rigid, one bone) or followSkin (bends), not both");
    if (opts === undefined) return this.with({ attach: boneName, aim: undefined });
    knownKeys(who, opts, ["pivot", "aim"]);
    const pivot = vec3(who, "pivot", opts.pivot);
    const a = opts.aim;
    if (!Array.isArray(a) || a.length !== 2 || typeof a[0] !== "string" || !a[0]) fail(who, 'aim must be [bone, [x, y, z]] (the bone and its point to keep pointing at)');
    const at = vec3(who, "aim point", a[1]);
    if (Math.hypot(at[0] - pivot[0], at[1] - pivot[1], at[2] - pivot[2]) < 1e-6) fail(who, "pivot and the aimed point are the same point");
    return this.with({ attach: boneName, aim: { pivot, bone: a[0], at } });
  }

  /**
   * Bend with the parent object's skeleton, like clothes on a body: each vertex
   * moves like the body just under it. Use `attach` instead for rigid things
   * (a hat, a helmet, eyes).
   */
  followSkin(): SceneObject {
    if (this.opts.attach) fail(`object "${this.name}".followSkin`, "use attach (rigid, one bone) or followSkin (bends), not both");
    if (this.opts.skeleton) fail(`object "${this.name}".followSkin`, "an object with its own skeleton cannot also followSkin");
    if (this.opts.children?.length) {
      fail(`object "${this.name}".followSkin`, "a followSkin object cannot have children; add them to the skinned parent (with followSkin or attach)");
    }
    return this.with({ followSkin: true });
  }

  private placed(step: PlaceIR): SceneObject {
    const before = this.opts.place ?? [];
    if (before.some((s) => "settle" in s)) fail(`object "${this.name}"`, "settle must be the last placing step (it turns the object)");
    return this.with({ place: [...before, step] });
  }

  /**
   * Puts the object on top of `target`: straight down until it rests on it
   * (lifted above it first if it starts lower). Only its height changes, so set
   * x and z with `position` first. The target is an object name or path, or a
   * named part ("shelf#low" for one board of a shelf). A name is that object's own
   * shape, not its children; "hull/*" is the hull with everything in it (a group's
   * name always is). `gap` leaves that much air
   * (below 0 it sinks in that far: a crown pressed into a heap of coins).
   * `by` says what of it rests there when parts hang lower than what should sit
   * (a saddle's stirrups and bags): `"self"` (its own shape, not its children),
   * a child's name (or path below it), or a named part (`"#seat"`); the whole
   * object still moves. Default: all of it.
   * The engine works out the height when it reads the scene; children come along.
   */
  onTop(target: string, opts: { gap?: number; by?: string } = {}): SceneObject {
    const who = `object "${this.name}".onTop`;
    if (typeof target !== "string" || !target) fail(who, "expected the name of an object (or part) to put it on");
    const step: { target: string; gap?: number; by?: string } = { target };
    if (opts.gap !== undefined) step.gap = num(who, "gap", opts.gap);
    if (opts.by !== undefined) {
      if (typeof opts.by !== "string" || !opts.by) fail(who, 'by must be "self", a child name or "#part"');
      step.by = opts.by;
    }
    return this.placed({ onTop: step });
  }

  /**
   * Hangs the object under a rope (an object made with `.rope(...)`) once the
   * rope hangs: the top middle of the object's box goes to the rope's underside
   * at `at` along it (0 at its `from` end, 1 at its `to` end, by length), `gap`
   * lower (a hook's or string's length). It follows the rope's sag, so fish on a
   * drying line or lanterns on a cable need no hand-drawn curve. See also
   * `alongRope` for many at once.
   *
   *     object("fish_3", fish).onRope("line_1", 0.4, { gap: 0.03 })
   */
  onRope(rope: string, at: number, opts: { gap?: number } = {}): SceneObject {
    const who = `object "${this.name}".onRope`;
    if (typeof rope !== "string" || !rope) fail(who, "expected the name of a rope object");
    const a = num(who, "at", at);
    if (a < 0 || a > 1) fail(who, `at must be from 0 (the rope's from end) to 1 (its to end), got ${a}`);
    const step: { rope: string; at: number; gap?: number } = { rope, at: a };
    if (opts.gap !== undefined) step.gap = num(who, "gap", opts.gap);
    return this.placed({ onRope: step });
  }

  /**
   * Slides the object along `dir` until it touches `target` (a cabinet against a
   * wall: `.against("wall", [-1, 0, 0])`). If it starts inside, it backs out
   * the way it came. `gap` leaves that much space (below 0 it presses in that far).
   */
  against(target: string, dir: Vec3, opts: { gap?: number } = {}): SceneObject {
    const who = `object "${this.name}".against`;
    if (typeof target !== "string" || !target) fail(who, "expected the name of an object (or part) to slide against");
    const d = xyz(who, dir);
    if (d[0] === 0 && d[1] === 0 && d[2] === 0) fail(who, "dir must not be [0, 0, 0]");
    const step: { target: string; dir: Vec3; gap?: number } = { target, dir: d };
    if (opts.gap !== undefined) step.gap = num(who, "gap", opts.gap);
    return this.placed({ against: step });
  }

  /**
   * Moves the object out of each target it overlaps: the shortest way, or along
   * `dir`. Does nothing where it already is clear.
   */
  apart(targets: string | string[], opts: { dir?: Vec3; gap?: number } = {}): SceneObject {
    const who = `object "${this.name}".apart`;
    const list = typeof targets === "string" ? [targets] : targets;
    if (!Array.isArray(list) || !list.length || list.some((t) => typeof t !== "string" || !t)) fail(who, "expected object names");
    const step: { targets: string[]; dir?: Vec3; gap?: number } = { targets: [...list] };
    if (opts.dir !== undefined) {
      step.dir = xyz(who, opts.dir);
      if (step.dir.every((v) => v === 0)) fail(who, "dir must not be [0, 0, 0]");
    }
    if (opts.gap !== undefined) step.gap = nonNeg(who, "gap", opts.gap);
    return this.placed({ apart: step });
  }

  /**
   * Drops the object straight down onto whatever is first below it: another
   * object, or the ground (y = 0). Things dropped onto each other settle from
   * the bottom up.
   */
  drop(opts: { gap?: number } = {}): SceneObject {
    const step: { gap?: number } = {};
    if (opts.gap !== undefined) step.gap = nonNeg(`object "${this.name}".drop`, "gap", opts.gap);
    return this.placed({ drop: step });
  }

  /**
   * Lets the object fall and tip over until it rests steadily, the way a real
   * thing would: a box on its corner falls onto a face, a plank leans on a wall,
   * a pile of things rests on each other. It turns the object as well as moving
   * it, so it must be the last step. Things settle lowest first; the same scene
   * always settles the same way. Needs parents scaled the same in every direction.
   */
  settle(): SceneObject {
    if (this.opts.scatter) fail(`object "${this.name}".settle`, "a scatter pattern places its own copies");
    return this.placed({ settle: {} });
  }

  /**
   * Makes this object a pattern: it is replaced by `count` copies, named
   * "name_1", "name_2", ..., spread at random over `on` (an object, a group or a
   * part like "table#top"), or over an `area` of the ground ([x0, z0, x1, z1] in
   * world x and z). Each copy comes straight down to rest on the surface, with its
   * middle over it, and keeps `gap` clear of the other copies and everything else
   * (it never overlaps anything). Copies are turned a random amount around up
   * unless `turn: false`. The same `seed` always gives the same copies. When not
   * all fit it is an error, unless `fill: true` (then as many as fit). Copies are
   * made after all other placing, so they land on the placed scene.
   */
  scatter(opts: ScatterIR): SceneObject {
    const who = `object "${this.name}".scatter`;
    if (!Number.isInteger(opts.count) || opts.count < 1 || opts.count > 10000) fail(who, `count must be a whole number from 1 to 10000, got ${opts.count}`);
    if (opts.on === undefined && opts.area === undefined) fail(who, "give `on` (what the copies rest on) or an `area` of the ground");
    if (opts.area !== undefined && (opts.area.length !== 4 || !opts.area.every(Number.isFinite))) fail(who, "area must be [x0, z0, x1, z1]");
    if (opts.seed !== undefined && (!Number.isInteger(opts.seed) || opts.seed < 0)) fail(who, `seed must be a whole number 0 or more, got ${opts.seed}`);
    if (this.opts.place?.length) fail(who, "a pattern cannot also have place steps; scatter places its copies");
    const sc: ScatterIR = { count: opts.count };
    if (opts.on !== undefined) sc.on = opts.on;
    if (opts.area !== undefined) sc.area = opts.area;
    if (opts.gap !== undefined) sc.gap = num(who, "gap", opts.gap);
    if (opts.seed !== undefined) sc.seed = opts.seed;
    if (opts.turn !== undefined) sc.turn = opts.turn;
    if (opts.fill !== undefined) sc.fill = opts.fill;
    return this.with({ scatter: sc });
  }

  /**
   * Makes this object a rope (or cable, or chain with `links`) hanging from
   * `from` to `to` (world points). It is `length` long (at least the distance
   * between the ends; longer sags more), or `slack` times that distance (1.1: 10%
   * longer), and `radius` thick. It hangs under its
   * weight and lies over what is below it (a table edge, a hook), worked out after
   * all other placing. Give the object no shape: the rope is its shape. `links`
   * makes a chain of oval links that long (outside, at least 9 times `radius`,
   * the wire's), each turned a quarter to the one before; the chain is a whole
   * number of links, so its length is the nearest that fits.
   *
   * Inside a skinned object, in a scene with a pose (`scene(...).pose()`): give
   * the ends at rest. An end on the body (or on an object attached to a bone)
   * goes where the pose takes it, an end away from it stays (on a post, a
   * deck), and the rope hangs between them in the posed scene. `fromBone` /
   * `toBone` name the bone an end moves with when it is not on the body.
   */
  rope(opts: Omit<RopeIR, "length"> & { length?: number; slack?: number }): SceneObject {
    const who = `object "${this.name}".rope`;
    if (this.opts.shape) fail(who, "the rope is the object's shape; give no shape");
    if (this.opts.strap || this.opts.cloth) fail(who, "give only one of rope, strap and cloth");
    if (this.opts.place?.length || this.opts.scatter) fail(who, "cannot also have place steps or scatter");
    const from = vec3(who, "from", opts.from);
    const to = vec3(who, "to", opts.to);
    const radius = pos(who, "radius", opts.radius);
    const gap = Math.hypot(to[0] - from[0], to[1] - from[1], to[2] - from[2]);
    // Either a length, or slack: the length as a share of the distance between
    // the ends (1.1 is 10% longer).
    if ((opts.length === undefined) === (opts.slack === undefined)) fail(who, "give either length or slack (1.1: 10% longer than the distance between the ends)");
    const length = opts.length !== undefined ? pos(who, "length", opts.length) : gap * pos(who, "slack", opts.slack);
    if (opts.slack !== undefined && opts.slack < 1) fail(who, `slack must be at least 1 (the rope can not be shorter than the distance between its ends), got ${opts.slack}`);
    if (length < gap * 0.999) fail(who, `length ${length} is shorter than the distance between the ends (${+gap.toFixed(4)})`);
    const r: RopeIR = { from, to, length, radius };
    for (const k of ["fromBone", "toBone"] as const) {
      const b = opts[k];
      if (b === undefined) continue;
      if (typeof b !== "string" || !b) fail(who, `${k} must be a bone name`);
      r[k] = b;
    }
    if (opts.links !== undefined) {
      r.links = pos(who, "links", opts.links);
      if (r.links < radius * 9) fail(who, `links must be at least 9 times the wire's radius (${radius * 9}), got ${r.links}, or the links cannot hook through each other`);
    }
    return this.with({ rope: r });
  }

  /**
   * Makes this object a flat band (a strap, a barrel hoop, a belt) wrapped
   * tightly around `around` (an object or a part like "barrel#body"), in the plane
   * through `at` facing `normal` (default up: a level band). The band is `width`
   * wide and `thickness` thick, `gap` away from the object (default 0). It follows
   * the object's outside without dents (like a stretched rubber band). Give the
   * object no shape: the band is its shape.
   */
  strap(opts: StrapIR): SceneObject {
    const who = `object "${this.name}".strap`;
    if (this.opts.shape) fail(who, "the band is the object's shape; give no shape");
    if (this.opts.rope || this.opts.cloth) fail(who, "give only one of rope, strap and cloth");
    if (this.opts.place?.length || this.opts.scatter) fail(who, "cannot also have place steps or scatter");
    if (typeof opts.around !== "string" || !opts.around) fail(who, "around must name an object or part");
    const st: StrapIR = { around: opts.around, at: vec3(who, "at", opts.at), width: pos(who, "width", opts.width), thickness: pos(who, "thickness", opts.thickness) };
    if (opts.normal !== undefined) {
      const n = vec3(who, "normal", opts.normal);
      if (Math.hypot(...n) < 1e-9) fail(who, "normal must not be [0, 0, 0]");
      st.normal = n;
    }
    if (opts.gap !== undefined) st.gap = nonNeg(who, "gap", opts.gap);
    return this.with({ strap: st });
  }

  /**
   * Makes this object a sheet of cloth (a tablecloth, a towel, a blanket, a
   * curtain): a flat sheet `size` [width along x, depth along z] whose middle
   * starts at `at` (a world point; `turn` turns it around the up axis first),
   * dropped onto the scene. It falls for `seconds` (default 3), lies over what
   * is under it and hangs down its sides, worked out after all other placing.
   * `pin: "back"` holds its back edge (-z before turning; also "front" +z,
   * "left" -x, "right" +x) where it starts (a curtain), `"corners"` its two back
   * corners. `pinWidth` holds only that much of the pinned edge's middle (a
   * strap), `pinPoints` holds the sheet's points nearest some world points (a
   * hook or two; each held point is moved onto its world point, so pins closer
   * together than the sheet is wide gather it, like a coat on a hanger), and
   * `hang: true` starts the sheet hanging straight down from `at` (the middle of
   * its top edge) instead of flat; held by `pinPoints` or `pinWidth` it starts
   * with a tiny ripple so it can buckle and fold. `thickness` (default 0.006, or 0.6 of the spacing when less; at most
   * 0.75 of it), `friction` (default 0.4, 0 to 2) and `spacing` (distance
   * between its points; default the longer side / 48) are optional. Give the
   * object no shape: the cloth is its shape.
   */
  cloth(opts: Omit<ClothIR, "paint">): SceneObject {
    const who = `object "${this.name}".cloth`;
    if (this.opts.shape) fail(who, "the cloth is the object's shape; give no shape");
    if (this.opts.rope || this.opts.strap) fail(who, "give only one of rope, strap and cloth");
    if (this.opts.place?.length || this.opts.scatter) fail(who, "cannot also have place steps or scatter");
    if (!Array.isArray(opts.size) || opts.size.length !== 2) fail(who, "size must be [width, depth]");
    const c: ClothIR = { size: [pos(who, "size[0]", opts.size[0]), pos(who, "size[1]", opts.size[1])], at: vec3(who, "at", opts.at) };
    if (opts.turn !== undefined) {
      if (typeof opts.turn !== "number" || !Number.isFinite(opts.turn)) fail(who, "turn must be a number of degrees");
      c.turn = opts.turn;
    }
    if (opts.thickness !== undefined) c.thickness = pos(who, "thickness", opts.thickness);
    if (opts.friction !== undefined) {
      c.friction = nonNeg(who, "friction", opts.friction);
      if (c.friction > 2) fail(who, `friction must be at most 2 (more grips no better), got ${c.friction}`);
    }
    if (opts.pin !== undefined) {
      if (!["back", "front", "left", "right", "corners", "none"].includes(opts.pin)) fail(who, `pin must be "back", "front", "left", "right", "corners" or "none", got ${JSON.stringify(opts.pin)}`);
      c.pin = opts.pin;
    }
    if (opts.pinWidth !== undefined) {
      c.pinWidth = pos(who, "pinWidth", opts.pinWidth);
      if (!["back", "front", "left", "right"].includes(c.pin ?? "none")) fail(who, 'pinWidth holds part of an edge: give pin "back", "front", "left" or "right" with it (or pinPoints for single points)');
    }
    if (opts.pinPoints !== undefined) {
      if (!Array.isArray(opts.pinPoints) || !opts.pinPoints.length) fail(who, "pinPoints must be a list of one or more [x, y, z] points");
      c.pinPoints = opts.pinPoints.map((p, i) => vec3(who, `pinPoints[${i}]`, p));
    }
    if (opts.hang !== undefined) {
      if (typeof opts.hang !== "boolean") fail(who, "hang must be true or false");
      if (opts.hang) c.hang = true;
    }
    if (opts.spacing !== undefined) c.spacing = pos(who, "spacing", opts.spacing);
    if (opts.seconds !== undefined) {
      c.seconds = pos(who, "seconds", opts.seconds);
      if (c.seconds > 30) fail(who, `seconds must be at most 30, got ${c.seconds}`);
    }
    if (opts.gather !== undefined) {
      const g = opts.gather;
      if (typeof g !== "object" || g === null) fail(who, "gather must be { width, pleats }");
      knownKeys(`${who}: gather`, g, ["width", "pleats"]);
      if (c.pin !== undefined || c.pinWidth !== undefined || c.pinPoints !== undefined) fail(who, "gather holds the top edge itself; give no pin, pinWidth or pinPoints with it");
      const width = pos(who, "gather.width", g.width);
      if (width >= c.size[0] * 0.98) fail(who, `gather.width ${width} must be less than the sheet's width ${c.size[0]} (the rod holds it gathered narrower)`);
      c.gather = { width };
      if (g.pleats !== undefined) {
        if (!Number.isInteger(g.pleats) || g.pleats < 1) fail(who, `gather.pleats must be a whole number 1 or more, got ${g.pleats}`);
        c.gather.pleats = g.pleats;
      }
      c.hang = true;
    }
    return this.with({ cloth: c });
  }

  /**
   * Grows strands (hair, fur, grass, a brush's bristles, tassels) from a
   * surface. Roots are spread at random over `on` (a shape, in this object's
   * own space), only inside `where` if given; each strand follows the
   * `guides` near its root (curves you write: lists of points from root to
   * tip, each a "lock" that sets the flow), blended by distance. The object
   * may also have a shape of its own (a scalp layer under the hair).
   *
   *     object("hair", scalp).material(skinDark).strands({
   *       on: skull, where: scalpArea, count: 60000, material: hairMat,
   *       guides: [[...points], [...points]],
   *       clumps: [{ count: 400, tightness: 0.6 }, { count: 60, tightness: 0.85 }],
   *       flyaways: { share: 0.01, amount: 0.012 },
   *     })
   *
   * Options: `count`; `points` per strand (default 16); `width` [root, tip]
   * meters (default [0.00012, 0.00003]); `length` (a share of the guides',
   * default 1) and `lengthRandom` (each up to this share shorter, default
   * 0.15); `gather` (0: each strand keeps its place beside the guides, 1: the
   * tips meet the guides' tips, for hair pulled into a tail); `clumps` (levels,
   * smaller ones gathered into bigger ones); `curl` ({ radius, every, random?,
   * flat? }); `frizz` (meters of fine wiggle toward the tips); `flyaways` ({
   * share, amount }); `fade` (meters: roots thin out inside `where`'s edge,
   * for a soft hairline); `avoid` (more shapes to stay out of); `gap` (how far
   * out of `on` and `avoid` they stay, default the root width); `material`;
   * `seed`. Strands never go into `on` or `avoid`: each point is pushed out
   * along the distance field.
   */
  strands(opts: StrandsOptions): SceneObject {
    const who = `object "${this.name}".strands`;
    if (this.opts.rope || this.opts.strap || this.opts.cloth) fail(who, "a rope, strap or cloth takes no strands");
    if (typeof opts !== "object" || opts === null) fail(who, "expected { on, count, guides, ... }");
    knownKeys(who, opts, ["on", "where", "fade", "avoid", "count", "guides", "points", "width", "length", "lengthRandom", "gather", "clumps", "curl", "frizz", "flyaways", "gap", "material", "seed"]);
    if (!isShape(opts.on)) fail(who, "on must be a shape (the surface the strands grow from)");
    if (opts.where !== undefined && !isShape(opts.where)) fail(who, "where must be a shape");
    if (opts.avoid !== undefined && !isShape(opts.avoid)) fail(who, "avoid must be a shape");
    if (opts.material !== undefined && !isMaterial(opts.material)) fail(who, "material must be a material(...)");
    const count = num(who, "count", opts.count);
    if (!Number.isInteger(count) || count < 1) fail(who, `count must be a whole number 1 or more, got ${count}`);
    if (!Array.isArray(opts.guides) || opts.guides.length === 0) fail(who, "guides must be a list of curves (each a list of [x, y, z] points, root first)");
    const guides = opts.guides.map((g, i) => {
      if (!Array.isArray(g) || g.length < 2) fail(who, `guides[${i}] must be a list of at least 2 points, root first`);
      return g.map((p, k) => vec3(who, `guides[${i}][${k}]`, p));
    });
    const o: StrandsOptions = { on: opts.on, count, guides };
    if (opts.where !== undefined) o.where = opts.where;
    if (opts.avoid !== undefined) o.avoid = opts.avoid;
    if (opts.material !== undefined) o.material = opts.material;
    if (opts.fade !== undefined) o.fade = nonNeg(who, "fade", opts.fade);
    if (opts.points !== undefined) {
      const p = num(who, "points", opts.points);
      if (!Number.isInteger(p) || p < 2 || p > 256) fail(who, `points must be a whole number from 2 to 256, got ${p}`);
      o.points = p;
    }
    if (opts.width !== undefined) {
      if (!Array.isArray(opts.width) || opts.width.length !== 2) fail(who, "width must be [root, tip] in meters");
      o.width = [pos(who, "width[0]", opts.width[0]), nonNeg(who, "width[1]", opts.width[1])];
    }
    if (opts.length !== undefined) o.length = pos(who, "length", opts.length);
    if (opts.lengthRandom !== undefined) o.lengthRandom = unit(who, "lengthRandom", opts.lengthRandom);
    if (opts.gather !== undefined) o.gather = unit(who, "gather", opts.gather);
    if (opts.clumps !== undefined) {
      if (!Array.isArray(opts.clumps)) fail(who, "clumps must be a list of { count, tightness?, shape?, random? }");
      o.clumps = opts.clumps.map((c, i) => {
        const cw = `${who}: clumps[${i}]`;
        knownKeys(cw, c, ["count", "tightness", "shape", "random"]);
        const n = num(cw, "count", c.count);
        if (!Number.isInteger(n) || n < 1) fail(cw, `count must be a whole number 1 or more, got ${n}`);
        const out: ClumpIR = { count: n };
        if (c.tightness !== undefined) out.tightness = unit(cw, "tightness", c.tightness);
        if (c.shape !== undefined) out.shape = pos(cw, "shape", c.shape);
        if (c.random !== undefined) out.random = unit(cw, "random", c.random);
        return out;
      });
    }
    if (opts.curl !== undefined) {
      const cw = `${who}: curl`;
      knownKeys(cw, opts.curl, ["radius", "every", "random", "flat"]);
      const c: CurlIR = { radius: nonNeg(cw, "radius", opts.curl.radius), every: pos(cw, "every", opts.curl.every) };
      if (opts.curl.random !== undefined) c.random = unit(cw, "random", opts.curl.random);
      if (opts.curl.flat) c.flat = true;
      o.curl = c;
    }
    if (opts.frizz !== undefined) o.frizz = nonNeg(who, "frizz", opts.frizz);
    if (opts.flyaways !== undefined) {
      const fw = `${who}: flyaways`;
      knownKeys(fw, opts.flyaways, ["share", "amount"]);
      o.flyaways = { share: unit(fw, "share", opts.flyaways.share), amount: nonNeg(fw, "amount", opts.flyaways.amount) };
    }
    if (opts.gap !== undefined) o.gap = nonNeg(who, "gap", opts.gap);
    if (opts.seed !== undefined) {
      const n = num(who, "seed", opts.seed);
      if (!Number.isInteger(n) || n < 0) fail(who, `seed must be a whole number 0 or more, got ${n}`);
      o.seed = n;
    }
    return this.with({ strands: o });
  }

  /**
   * Paints a cloth (an object made with `.cloth(...)`) in the sheet's own flat
   * frame, so the paint follows its folds: a name on a banner, a stripe along a
   * tablecloth's hem, a logo on a curtain. Place `region` (a shape with a
   * material or color, like `shape.paint`) on the sheet as it is before it falls:
   * x across it (0 in the middle), y down it (0 at the top edge of a hanging
   * sheet, the back edge of a lying one; -depth at the other), z out of its
   * front face (toward +z when it hangs, before `turn`; up when it lies flat).
   * Give the region some depth in z (`text(...).shape(0.02)`, a box 0.02 deep)
   * so it reaches both faces. `blend` softens its edge over that distance.
   *
   *     object("banner").cloth({ size: [1, 1.6], at: [0, 3, 0], hang: true, pin: "back" })
   *       .material(red)
   *       .paint(font.text("OPEN", { height: 0.25 }).shape(0.02).move(0, -0.5, 0).color("#f0d060"))
   */
  paint(region: Shape, blend = 0): SceneObject {
    const who = `object "${this.name}".paint`;
    if (!this.opts.cloth) fail(who, `only a cloth object takes paint this way (in its flat frame); otherwise paint goes on the shape, before object(): object("${this.name}", shape.paint(region)), not object(...).paint(region)`);
    if (!isShape(region)) fail(who, "region must be a shape (with a material or color), like text(...).shape(0.02).color(\"#ffffff\")");
    return this.with({ clothPaint: [...(this.opts.clothPaint ?? []), { region, blend: nonNeg(who, "blend", blend) }] });
  }

  toIR(w: Writer): ObjectIR {
    const o = this.opts;
    const ir: ObjectIR = { name: this.name };
    if (o.shape) ir.shape = w.node(o.shape.ir);
    const t: TransformIR = {};
    if (o.position) t.translate = o.position;
    if (o.rotation) t.rotate = o.rotation;
    if (o.scale !== undefined) t.scale = typeof o.scale === "number" ? [o.scale, o.scale, o.scale] : o.scale;
    if (Object.keys(t).length) ir.transform = t;
    if (o.material) ir.material = isMaterial(o.material) ? w.material(o.material) : o.material;
    if (o.children?.length) ir.children = o.children.map((c) => c.toIR(w));
    if (o.voxelSize !== undefined) ir.voxelSize = o.voxelSize;
    if (o.tolerance !== undefined) ir.tolerance = o.tolerance;
    if (o.maxTriangles !== undefined) ir.maxTriangles = o.maxTriangles;
    if (o.lods !== undefined) ir.lods = o.lods;
    if (o.collision !== undefined) ir.collision = o.collision;
    if (o.textureSize !== undefined) ir.textureSize = o.textureSize;
    if (o.textures !== undefined) ir.textures = o.textures;
    if (o.pieces !== undefined) ir.pieces = o.pieces;
    if (o.setInto?.length) ir.setInto = o.setInto;
    if (o.layered) ir.layered = true;
    if (o.pieces === undefined && o.shape?.pieceHint !== undefined && o.shape.pieceHint > 1) ir.pieces = o.shape.pieceHint;
    if (o.skeleton) ir.skeleton = o.skeleton.toIR();
    if (o.attach) ir.attach = o.attach;
    if (o.aim) ir.aim = o.aim;
    if (o.followSkin) ir.followSkin = true;
    if (o.place?.length) ir.place = o.place;
    if (o.scatter) ir.scatter = o.scatter;
    if (o.rope) ir.rope = o.rope;
    if (o.strap) ir.strap = o.strap;
    if (o.cloth) ir.cloth = o.cloth;
    if (o.strands) {
      const { on, where, avoid, material: mat, ...rest } = o.strands;
      const st: StrandsIR = { on: w.node(on.ir), ...rest };
      if (where) st.where = w.node(where.ir);
      if (avoid) st.avoid = w.node(avoid.ir);
      if (mat) st.material = w.material(mat);
      ir.strands = st;
    }
    if (o.cloth && o.clothPaint?.length) {
      ir.cloth = { ...o.cloth, paint: o.clothPaint.map((p) => (p.blend ? { region: w.node(p.region.ir), blend: p.blend } : { region: w.node(p.region.ir) })) };
    }
    return ir;
  }
}

/**
 * `count` objects hung evenly along a rope (see `SceneObject.onRope`), none at
 * its very ends: `make(i, at)` makes the i-th (0 to count - 1), and each is hung
 * at `at` = (i + 1) / (count + 1) of the way along. `gap` hangs them that much
 * lower; give `from` and `to` (0 to 1) to use only that stretch of the rope.
 *
 *     ...alongRope("line_1", 9, (i) => object(`fish_${i}`, fish.rotate(0, i * 20, 0)).material(scales))
 */
export function alongRope(
  rope: string,
  count: number,
  make: (i: number, at: number) => SceneObject,
  opts: { gap?: number; from?: number; to?: number } = {},
): SceneObject[] {
  const who = `alongRope("${rope}")`;
  if (!Number.isInteger(count) || count < 1) fail(who, `count must be a whole number 1 or more, got ${count}`);
  if (typeof make !== "function") fail(who, "make must be a function (i, at) => object(...)");
  const from = opts.from ?? 0;
  const to = opts.to ?? 1;
  if (!(from >= 0 && to <= 1 && from < to)) fail(who, `from and to must be 0 to 1 with from < to, got ${from} and ${to}`);
  return Array.from({ length: count }, (_, i) => {
    const at = from + ((to - from) * (i + 1)) / (count + 1);
    const o = make(i, at);
    if (!(o instanceof SceneObject)) fail(who, `make(${i}) must return an object(...)`);
    return o.onRope(rope, at, opts.gap === undefined ? {} : { gap: opts.gap });
  });
}

/** A named, separate object made from a shape. */
export function object(name: string, shape?: Shape): SceneObject {
  if (shape !== undefined && !isShape(shape)) fail(`object "${name}"`, "second argument must be a shape");
  return new SceneObject(name, shape ? { shape } : {});
}

/** A named object with no shape of its own, holding other objects. */
export function group(name: string, ...children: SceneObject[]): SceneObject {
  return new SceneObject(name, { children });
}

export interface PistonOptions {
  /** The cylinder's end: a bone and the point on it (at rest, in the skinned object's space). */
  from: [string, Vec3];
  /** The rod's end: a bone and the point on it. */
  to: [string, Vec3];
  /** The cylinder's radius (default: a twelfth of the distance between the ends at rest). The rod is 0.55 of it. */
  radius?: number;
  /** The cylinder's length (default 0.55 of the distance between the ends at rest). */
  body?: number;
  /** The rod's length (default 0.5 of that distance). */
  rod?: number;
  /** Looks of the cylinder and of the rod (default: the parent's material). */
  material?: Material | MaterialOptions;
  rodMaterial?: Material | MaterialOptions;
}

/**
 * A hydraulic piston between two bones of a skinned object: a cylinder that
 * moves with the bone in `from` and a rod that moves with the bone in `to`, each
 * turning to keep pointing at the other's end, so the rod slides in and out of
 * the cylinder as the joint bends. Returns the two objects
 * (`<name>_body`, `<name>_rod`) to add to the skinned object:
 *
 *     object("mech", frame).skeleton(rig).add(
 *       ...piston("knee_piston", { from: ["thigh", [0.74, 2.0, -0.16]], to: ["shin", [0.66, 0.95, -0.12]], radius: 0.05 }),
 *     )
 *
 * It holds together while the ends are between `rod` and `body + rod` apart
 * (0.5 to 1.05 times their distance at rest, by default: a bending joint mostly
 * pulls them closer). For a custom shape, use
 * `attach(bone, { pivot, aim })` on your own objects.
 */
export function piston(name: string, opts: PistonOptions): SceneObject[] {
  const who = `piston "${name}"`;
  knownKeys(who, opts, ["from", "to", "radius", "body", "rod", "material", "rodMaterial"]);
  const end = (k: "from" | "to"): [string, Vec3] => {
    const e = opts[k];
    if (!Array.isArray(e) || e.length !== 2 || typeof e[0] !== "string" || !e[0]) fail(who, `${k} must be [bone, [x, y, z]]`);
    return [e[0], vec3(who, `${k} point`, e[1])];
  };
  const [boneA, a] = end("from");
  const [boneB, b] = end("to");
  const d = Math.hypot(b[0] - a[0], b[1] - a[1], b[2] - a[2]);
  if (d < 1e-6) fail(who, "from and to are the same point");
  const r = opts.radius !== undefined ? pos(who, "radius", opts.radius) : d / 12;
  const body = opts.body !== undefined ? pos(who, "body", opts.body) : d * 0.55;
  const rod = opts.rod !== undefined ? pos(who, "rod", opts.rod) : d * 0.5;
  const along = (radius: number, length: number) => cylinder(radius, length).move(0, length / 2, 0);
  // Made standing up at the origin and placed by the object (position and
  // rotation), not aimed inside the shape: a left and a right piston of one
  // size are then the same shape, made once and sharing one mesh.
  let bodyShape = union(along(r, body), along(r * 1.2, Math.min(r, body * 0.2)).move(0, body - Math.min(r, body * 0.2), 0), sphere(r * 1.05));
  let rodShape = union(along(r * 0.55, rod), sphere(r * 0.8));
  if (opts.material !== undefined) bodyShape = bodyShape.material(opts.material);
  if (opts.rodMaterial !== undefined) rodShape = rodShape.material(opts.rodMaterial);
  return [
    object(`${name}_body`, bodyShape).position(a).rotation(rotationFromY(who, a, b)).attach(boneA, { pivot: a, aim: [boneB, b] }),
    object(`${name}_rod`, rodShape).position(b).rotation(rotationFromY(who, b, a)).attach(boneB, { pivot: b, aim: [boneA, a] }),
  ];
}

// ---------------------------------------------------------------------------
// Scene
// ---------------------------------------------------------------------------

export class Scene {
  readonly kind = "scene" as const;
  constructor(
    readonly objects: SceneObject[],
    readonly settingsIR: SettingsIR = {},
  ) {}

  settings(s: SettingsIR): Scene {
    knownKeys("settings", s, ["voxelSize", "resolution", "tolerance", "textures", "lods", "collision", "ground", "pose", "layers", "lights"]);
    if (s.pose !== undefined) return this.pose(s.pose).settings({ ...s, pose: undefined });
    if (s.ground !== undefined && typeof s.ground !== "boolean") fail("settings", `ground must be true or false, got ${JSON.stringify(s.ground)}`);
    if (s.collision !== undefined && !COLLISION_KINDS.includes(s.collision))
      fail("settings", `collision must be one of ${COLLISION_KINDS.join(", ")}, got ${JSON.stringify(s.collision)}`);
    if (s.lods !== undefined) {
      const l = s.lods;
      if (!Array.isArray(l) || l.length < 1 || l.length > 4 || l.some((f, i) => typeof f !== "number" || !(f > 0 && f < 1) || (i > 0 && !(f < (l[i - 1] as number)))))
        fail("settings", `lods must be 1 to 4 shares of the full triangle count, each above 0 and below 1, getting smaller (like [0.5, 0.2]), got ${JSON.stringify(l)}`);
    }
    if (s.textures !== undefined && typeof s.textures !== "boolean") {
      if (typeof s.textures !== "object" || s.textures === null) fail("settings", `textures must be true, false or { size }, got ${JSON.stringify(s.textures)}`);
      knownKeys("settings.textures", s.textures, ["size"]);
      const n = num("settings.textures", "size", s.textures.size);
      if (!Number.isInteger(n) || n < 64 || n > 8192) fail("settings", `textures size must be a whole number from 64 to 8192, got ${n}`);
    }
    if (s.voxelSize !== undefined) pos("settings", "voxelSize", s.voxelSize);
    if (s.tolerance !== undefined) nonNeg("settings", "tolerance", s.tolerance);
    if (s.resolution !== undefined) {
      const r = num("settings", "resolution", s.resolution);
      if (!Number.isInteger(r) || r < 8 || r > 4096) fail("settings", `resolution must be a whole number from 8 to 4096, got ${r}`);
    }
    const { pose: _pose, ...rest } = s;
    if (s.layers !== undefined) {
      if (!Array.isArray(s.layers)) fail("settings", "layers must be a list of layers");
      rest.layers = s.layers.map((l, i) => {
        const out = layerProps(`settings.layers[${i}]`, l);
        if (out.alpha !== undefined) fail(`settings.layers[${i}]`, "alpha is for a see-through material's own layers, not the scene's");
        return out;
      });
    }
    if (s.lights !== undefined) {
      if (!Array.isArray(s.lights)) fail("settings", "lights must be a list of { at, color?, strength?, range? }");
      rest.lights = s.lights.map((l, i) => {
        const w = `settings.lights[${i}]`;
        if (typeof l !== "object" || l === null) fail(w, `must be { at, color?, strength?, range? }, got ${JSON.stringify(l)}`);
        knownKeys(w, l, ["name", "at", "color", "strength", "range"]);
        const out: LightIR = { at: vec3(w, "at", l.at) };
        if (l.name !== undefined) {
          if (typeof l.name !== "string" || !l.name) fail(w, "name must be a non-empty string");
          out.name = l.name;
        }
        if (l.color !== undefined) out.color = color(`${w}: color`, l.color);
        if (l.strength !== undefined) out.strength = nonNeg(w, "strength", l.strength);
        if (l.range !== undefined) out.range = pos(w, "range", l.range);
        return out;
      });
    }
    return new Scene(this.objects, { ...this.settingsIR, ...rest });
  }

  /**
   * The skeleton pose this scene is meant to be seen in (a mech kneeling in its
   * bay). Placing (onTop, drop, ...), scatter, ropes, cloth and `check` then see
   * every skinned object in this pose, and render and build show it (unless
   * told another pose; `--pose rest` shows the rest pose). Model at rest as
   * usual: no need to work out where the pose puts things.
   *
   * A rope inside a skinned object gives its ends at rest: an end on the body
   * (or on an object attached to a bone) goes where the pose takes it, an end
   * away from it stays, and the rope hangs between them in the posed scene.
   * Placing, ropes and check see skinned objects as pieces, each bone's in
   * slices along it moved by the skin weights there (close to the posed mesh,
   * not exact), joined as smoothly as at rest.
   */
  pose(name: string): Scene {
    if (typeof name !== "string" || !name) fail("scene.pose", "expected a pose name");
    const all = new Set<string>();
    const walk = (o: SceneObject) => {
      for (const p of Object.keys(o.opts.skeleton?.settings.poses ?? {})) all.add(p);
      for (const c of o.opts.children ?? []) walk(c);
    };
    this.objects.forEach(walk);
    if (!all.has(name)) fail("scene.pose", all.size ? `no skeleton has a pose "${name}" (poses: ${[...all].join(", ")})` : `no skeleton in the scene has poses`);
    return new Scene(this.objects, { ...this.settingsIR, pose: name });
  }

  toIR(): SceneIR {
    const w = new Writer();
    for (const o of this.objects) w.count(o);
    const objects = this.objects.map((o) => o.toIR(w));
    return {
      version: 2,
      ...(Object.keys(this.settingsIR).length ? { settings: this.settingsIR } : {}),
      ...(w.materials.size ? { materials: Object.fromEntries([...w.materials].map(([m, id]) => [id, m.props])) } : {}),
      ...(Object.keys(w.defs).length ? { defs: w.defs } : {}),
      ...(w.images.size ? { images: Object.fromEntries([...w.images].map(([f, id]) => [id, f.base64()])) } : {}),
      ...(w.meshes.size ? { meshes: Object.fromEntries([...w.meshes].map(([f, id]) => [id, { name: f.name, data: f.base64() }])) } : {}),
      objects,
    };
  }
}

const CHILD_FIELDS = ["child", "base", "region", "target", "children", "cuts"] as const;
/** Small primitives are written inline even when shared. (extrude/revolve are not
 * listed: their point lists are worth sharing through defs.) */
const PRIMITIVES = new Set(["sphere", "box", "cylinder", "capsule", "cone", "torus", "ellipsoid"]);

function childNodes(n: ShapeNode): ShapeNode[] {
  const out: ShapeNode[] = [];
  for (const f of CHILD_FIELDS) {
    const v = n[f];
    if (Array.isArray(v)) out.push(...(v as ShapeNode[]));
    else if (v) out.push(v as ShapeNode);
  }
  return out;
}

/**
 * Serializes shape trees. A shape value used in several places (the same JS
 * object) is written once under `defs` and referenced, so the IR stays small and
 * the reuse is explicit. Materials get ids by identity.
 */
class Writer {
  readonly materials: Map<Material, string> = new Map();
  readonly defs: Record<string, NodeIR> = {};
  /** Picture files by identity, and their ids. */
  readonly images: Map<PictureFile, string> = new Map();
  /** Mesh files by identity, and their ids. */
  readonly meshes: Map<MeshFile, string> = new Map();
  private uses = new Map<ShapeNode, number>();
  private defIds = new Map<ShapeNode, string>();
  private ids = new Set<string>();
  /** Each def's written text, to its id: the same shape made twice (a helper called again) is one def. */
  private defByText = new Map<string, string>();
  /** Names of all named materials in the scene, so auto ids never clash with them. */
  private names = new Set<string>();

  /** Counts how many parents point at each node; shared subtrees are walked once. */
  count(o: SceneObject): void {
    const visit = (n: ShapeNode) => {
      const seen = this.uses.get(n) ?? 0;
      this.uses.set(n, seen + 1);
      const m = n.material;
      if (isMaterial(m) && m.name !== undefined) this.names.add(m.name);
      if (seen === 0) childNodes(n).forEach(visit);
    };
    if (o.opts.shape) visit(o.opts.shape.ir);
    o.opts.clothPaint?.forEach((p) => visit(p.region.ir));
    const st = o.opts.strands;
    if (st) {
      [st.on, st.where, st.avoid].forEach((x) => x && visit(x.ir));
      if (st.material?.name !== undefined) this.names.add(st.material.name);
    }
    const m = o.opts.material;
    if (m && isMaterial(m) && m.name !== undefined) this.names.add(m.name);
    o.opts.children?.forEach((c) => this.count(c));
  }

  image(f: PictureFile): string {
    let id = this.images.get(f);
    if (id === undefined) {
      id = `image${this.images.size}`;
      this.images.set(f, id);
    }
    return id;
  }

  mesh(f: MeshFile): string {
    let id = this.meshes.get(f);
    if (id === undefined) {
      id = `mesh${this.meshes.size}`;
      this.meshes.set(f, id);
    }
    return id;
  }

  material(m: Material): string {
    let id = this.materials.get(m);
    if (id !== undefined) return id;
    if (m.name !== undefined) {
      for (const [other, otherId] of this.materials) {
        if (otherId !== m.name || other === m) continue;
        // The same settings made twice (a helper called again): one material.
        if (sameSettings(other.props, m.props)) {
          this.materials.set(m, otherId);
          return otherId;
        }
        fail("scene", `two different materials are named "${m.name}" (their settings differ: give one another name, or make them once and use it twice)`);
      }
      id = m.name;
    } else {
      let i = 0;
      // Skip ids taken, or named by a material written later.
      do id = `material${i++}`;
      while ([...this.materials.values()].includes(id) || this.names.has(id));
    }
    this.materials.set(m, id);
    return id;
  }

  node(n: ShapeNode): NodeIR {
    if ((this.uses.get(n) ?? 0) > 1 && !PRIMITIVES.has(n.op)) {
      let id = this.defIds.get(n);
      if (id === undefined) {
        // Written first (its own shared parts become refs), then shared with
        // an equal def written before: three wheel sets from one helper
        // are then the same shape, and share one mesh.
        const written = this.write(n);
        const text = JSON.stringify(written);
        id = this.defByText.get(text);
        if (id === undefined) {
          const base = n.name ?? "shape";
          let i = 0;
          id = n.name;
          while (id === undefined || this.ids.has(id)) id = `${base}${i++}`;
          this.ids.add(id);
          this.defs[id] = written;
          this.defByText.set(text, id);
        }
        this.defIds.set(n, id);
      }
      return { op: "ref", def: id };
    }
    return this.write(n);
  }

  private write(n: ShapeNode): NodeIR {
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(n)) {
      if (k === "child" || k === "base" || k === "region" || k === "target") out[k] = this.node(v as ShapeNode);
      else if (k === "children" || k === "cuts") out[k] = (v as ShapeNode[]).map((c) => this.node(c));
      else if (k === "views") out[k] = (v as PictureView[]).map((pv) => ({ ...pv, image: this.image(pv.image) }));
      else if (k === "file" && v instanceof MeshFile) out[k] = this.mesh(v);
      else if (k === "material" && isMaterial(v)) out[k] = this.material(v);
      else out[k] = v;
    }
    return out as unknown as NodeIR;
  }
}

export type SceneInput = Scene | SceneObject | Shape | Array<SceneObject | Shape>;

/** Creates a scene. Bare shapes become objects named "shape0", "shape1", ... */
export function scene(...items: Array<SceneObject | Shape>): Scene {
  let n = 0;
  return new Scene(
    items.map((it) => {
      if (isShape(it)) return object(`shape${n++}`, it);
      if (it && (it as SceneObject).kind === "object") return it as SceneObject;
      fail("scene", "items must be objects or shapes");
    }),
  );
}

/** Turns anything a model file may export into the scene IR. */
export function toIR(input: SceneInput): SceneIR {
  const x = input as { kind?: string };
  if (Array.isArray(input)) return scene(...input).toIR();
  if (x?.kind === "scene") return (input as Scene).toIR();
  if (x?.kind === "object" || x?.kind === "shape") return scene(input as SceneObject | Shape).toIR();
  fail("toIR", "expected a scene, an object, a shape, or an array of objects/shapes");
}
