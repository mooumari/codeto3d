// Strands: a ball with a side-parted mop of hair, grown from guide curves.
import { material, object, scene, sphere, box, type Vec3 } from "codeto3d";

const head = sphere(0.1);
const skin = material({ name: "skin", color: "#e8b996", roughness: 0.5 });
const hair = material({
  name: "hair", color: "#6b3a22", roughness: 0.3,
  hair: { rootColor: "#3a1e10", tipColor: "#8a5634", variation: 0.2 },
});

// Guides: from the crown down over the sides, each a short arc.
const D2R = Math.PI / 180;
const guide = (az: number): Vec3[] => {
  const pts: Vec3[] = [];
  for (let i = 0; i <= 6; i++) {
    const el = 70 - i * 22;
    const r = 0.1 + 0.004 + i * 0.0025;
    const a = (az + i * 6) * D2R;
    pts.push([r * Math.cos(el * D2R) * Math.sin(a), r * Math.sin(el * D2R), r * Math.cos(el * D2R) * Math.cos(a)]);
  }
  return pts;
};

export default scene(
  object("head", head).material(skin),
  object("hair").strands({
    on: head,
    where: box([0.3, 0.2, 0.3]).move(0, 0.12, -0.02),
    fade: 0.01,
    count: 20000,
    guides: Array.from({ length: 12 }, (_, i) => guide(i * 30)),
    clumps: [{ count: 300, tightness: 0.5 }, { count: 40, tightness: 0.8 }],
    curl: { radius: 0.003, every: 0.05, flat: true },
    flyaways: { share: 0.01, amount: 0.015 },
    material: hair,
  }),
);
