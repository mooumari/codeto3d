//! Look compare: once the model and the picture are lined up, how close are the
//! colors and the fine surface detail, part by part? The picture's object is split
//! into a few color areas ("the dark brown part"), and each area is checked on the
//! model: lighter or darker, grayer or more colorful, another hue, smoother or
//! rougher.

/// One color area of the picture's object, and how the model does there.
#[derive(Debug, Clone)]
pub struct LookRegion {
    /// A plain color name for the area in the picture ("dark brown").
    pub name: String,
    /// Where most of it is, in the object's box ("top left", "middle").
    pub place: String,
    /// Share of the compared area, 0..1.
    pub area: f32,
    /// Mean color in the picture and on the model, "#rrggbb".
    pub picture: String,
    pub model: String,
    /// Color distance (Oklab, about 0.02 is just visible, 0.1 is clearly another color).
    pub color_diff: f32,
    /// Fine surface detail (grain, speckles, scratches): mean lightness change
    /// against the nearby average, in the picture and on the model.
    pub detail_picture: f32,
    pub detail_model: f32,
    /// What differs, in words (empty when the area matches).
    pub says: String,
}

pub struct Look {
    /// 0..1: 1 = same colors and the same amount of fine detail everywhere.
    pub score: f32,
    pub regions: Vec<LookRegion>,
    /// Plain-language notes, biggest first.
    pub notes: Vec<String>,
    /// A picture of the color difference (n x n): gray where it matches,
    /// yellow to red where it does not, area borders drawn dark.
    pub heat: Vec<[f32; 3]>,
}

fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// sRGB 0..1 to Oklab.
pub fn oklab(c: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = c.map(to_linear);
    let l = 0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b;
    let m = 0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b;
    let s = 0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b;
    let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// Oklab to sRGB 0..1.
pub fn from_oklab([ll, a, b]: [f32; 3]) -> [f32; 3] {
    let l = (ll + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (ll - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (ll - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
    .map(to_srgb)
}

fn hex(c: [f32; 3]) -> String {
    let c = from_oklab(c).map(|v| (v * 255.0).round() as u8);
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// A plain name for an Oklab color: "dark brown", "light gray", "red".
pub fn color_name([l, a, b]: [f32; 3]) -> String {
    let chroma = (a * a + b * b).sqrt();
    let hue = b.atan2(a).to_degrees().rem_euclid(360.0);
    if chroma < 0.035 {
        return match l {
            l if l < 0.25 => "black",
            l if l < 0.45 => "dark gray",
            l if l < 0.7 => "gray",
            l if l < 0.9 => "light gray",
            _ => "white",
        }
        .into();
    }
    let base = match hue {
        h if !(10.0..350.0).contains(&h) => "pink-red",
        h if h < 45.0 => "red",
        h if h < 75.0 => "orange",
        h if h < 115.0 => "yellow",
        h if h < 160.0 => "green",
        h if h < 215.0 => "teal",
        h if h < 280.0 => "blue",
        h if h < 320.0 => "purple",
        _ => "pink",
    };
    // Dull or dark oranges, reds and yellows are what people call brown or tan.
    let browny = (20.0..115.0).contains(&hue);
    let base = if browny && chroma < 0.13 && (l < 0.6 || chroma < 0.09) {
        if l < 0.72 { "brown" } else { "tan" }
    } else if base == "yellow" && chroma < 0.08 {
        "beige"
    } else if base == "green" && chroma < 0.07 && l > 0.4 {
        "olive"
    } else {
        base
    };
    let shade = if base == "tan" || base == "beige" {
        ""
    } else if l < 0.4 {
        "dark "
    } else if l > 0.8 {
        "light "
    } else {
        ""
    };
    let dull = if chroma < 0.06 && base != "brown" && base != "tan" && base != "beige" && base != "olive" { "grayish " } else { "" };
    format!("{shade}{dull}{base}")
}

/// Box blur of one channel inside `mask` (pixels outside do not count).
fn blur(v: &[f32], mask: &[bool], n: usize, r: usize) -> Vec<f32> {
    // Summed-area tables of value and count.
    let w = n + 1;
    let mut sv = vec![0f64; w * w];
    let mut sc = vec![0f64; w * w];
    for y in 0..n {
        for x in 0..n {
            let i = y * n + x;
            let (val, k) = if mask[i] { (v[i] as f64, 1.0) } else { (0.0, 0.0) };
            sv[(y + 1) * w + x + 1] = val + sv[y * w + x + 1] + sv[(y + 1) * w + x] - sv[y * w + x];
            sc[(y + 1) * w + x + 1] = k + sc[y * w + x + 1] + sc[(y + 1) * w + x] - sc[y * w + x];
        }
    }
    let mut out = vec![0f32; n * n];
    for y in 0..n {
        for x in 0..n {
            let (x0, y0, x1, y1) = (x.saturating_sub(r), y.saturating_sub(r), (x + r + 1).min(n), (y + r + 1).min(n));
            let sum = |t: &[f64]| t[y1 * w + x1] - t[y0 * w + x1] - t[y1 * w + x0] + t[y0 * w + x0];
            let k = sum(&sc);
            out[y * n + x] = if k > 0.0 { (sum(&sv) / k) as f32 } else { v[y * n + x] };
        }
    }
    out
}

fn blur3(v: &[[f32; 3]], mask: &[bool], n: usize, r: usize) -> Vec<[f32; 3]> {
    let ch: Vec<Vec<f32>> = (0..3).map(|c| blur(&v.iter().map(|p| p[c]).collect::<Vec<_>>(), mask, n, r)).collect();
    (0..n * n).map(|i| [ch[0][i], ch[1][i], ch[2][i]]).collect()
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Compares the colors and fine detail of the picture and the model render,
/// both already lined up on an n x n canvas (sRGB 0..1, each with its object
/// mask). `bx`: the picture object's box (x0, y0, x1, y1). None when they share
/// too little area to say anything.
pub fn look(pic: &[[f32; 3]], pic_mask: &[bool], model: &[[f32; 3]], model_mask: &[bool], n: usize, bx: (f32, f32, f32, f32)) -> Option<Look> {
    // Compare only well inside both outlines: edges are blurred and a pixel or
    // two of misalignment would read as a color difference.
    let both: Vec<bool> = (0..n * n).map(|i| pic_mask[i] && model_mask[i]).collect();
    let r = (n / 160).max(1);
    let inner = super::compare::erode_mask(&both, n, r + 1);
    let count = inner.iter().filter(|&&v| v).count();
    if count < 200 {
        return None;
    }
    let p: Vec<[f32; 3]> = pic.iter().map(|&c| oklab(c)).collect();
    let m: Vec<[f32; 3]> = model.iter().map(|&c| oklab(c)).collect();

    // Smoothed colors (for areas and color) and fine detail (what smoothing removes).
    let ps = blur3(&p, &inner, n, r);
    let detail = |v: &[[f32; 3]], s: &[[f32; 3]]| -> Vec<f32> { (0..n * n).map(|i| (v[i][0] - s[i][0]).abs()).collect() };

    // Color areas of the picture: k-means on the smoothed picture colors, with
    // chroma counted a bit more than lightness (shading changes lightness).
    let w = [1.0f32, 1.6, 1.6];
    let feat = |c: [f32; 3]| [c[0] * w[0], c[1] * w[1], c[2] * w[2]];
    let idx: Vec<usize> = (0..n * n).filter(|&i| inner[i]).collect();
    let step = (idx.len() / 6000).max(1);
    let sample: Vec<[f32; 3]> = idx.iter().step_by(step).map(|&i| feat(ps[i])).collect();
    // Seeds: farthest points first (no randomness: the same picture gives the same areas).
    let mean = |s: &[[f32; 3]]| {
        let k = s.len().max(1) as f32;
        let t = s.iter().fold([0.0; 3], |a, c| [a[0] + c[0], a[1] + c[1], a[2] + c[2]]);
        t.map(|v| v / k)
    };
    let mut centers = vec![mean(&sample)];
    while centers.len() < 5 {
        let (far, d) = sample
            .iter()
            .map(|&c| (c, centers.iter().map(|&k| dist(c, k)).fold(f32::MAX, f32::min)))
            .fold(([0.0; 3], 0.0), |a, b| if b.1 > a.1 { b } else { a });
        if d < 0.06 {
            break;
        }
        centers.push(far);
    }
    let nearest = |c: [f32; 3], centers: &[[f32; 3]]| (0..centers.len()).min_by(|&a, &b| dist(c, centers[a]).total_cmp(&dist(c, centers[b]))).unwrap();
    for _ in 0..12 {
        let mut groups = vec![Vec::new(); centers.len()];
        for &c in &sample {
            groups[nearest(c, &centers)].push(c);
        }
        centers = groups.iter().zip(&centers).filter(|(g, _)| !g.is_empty()).map(|(g, _)| mean(g)).collect();
    }
    // Drop tiny areas (highlights, specks): their pixels join the nearest big one.
    loop {
        let mut sizes = vec![0usize; centers.len()];
        for &c in &sample {
            sizes[nearest(c, &centers)] += 1;
        }
        let (small, sz) = sizes.iter().enumerate().min_by_key(|(_, &s)| s).map(|(i, &s)| (i, s)).unwrap();
        if centers.len() == 1 || sz as f32 >= 0.04 * sample.len() as f32 {
            break;
        }
        centers.remove(small);
    }
    // Areas with the same color name are one area to a person ("the blue
    // part"), even when light and shade split it: group them.
    let unfeat = |c: [f32; 3]| [c[0] / w[0], c[1] / w[1], c[2] / w[2]];
    let names: Vec<String> = centers.iter().map(|&c| color_name(unfeat(c))).collect();
    let group: Vec<usize> = names.iter().map(|nm| names.iter().position(|o| o == nm).unwrap()).collect();
    let label: Vec<usize> = (0..n * n).map(|i| if inner[i] { group[nearest(feat(ps[i]), &centers)] } else { usize::MAX }).collect();

    // Overall lightness: the light in a photo is not the preview's light, so
    // even it out first (and say so when it is far off). The shift is the one
    // most of the object agrees on (area-weighted median over the color areas),
    // so one wrongly painted part does not drag the rest along.
    let mut per: Vec<(f32, f32, f32, f32)> = vec![(0.0, 0.0, 0.0, 0.0); centers.len()]; // (k, picture L, model L, -)
    for &i in &idx {
        let a = &mut per[label[i]];
        a.0 += 1.0;
        a.1 += p[i][0];
        a.2 += m[i][0];
    }
    let mut shifts: Vec<(f32, f32)> = per.iter().filter(|a| a.0 > 0.0).map(|a| ((a.1 - a.2) / a.0, a.0)).collect();
    // Ties go to the smaller shift.
    shifts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.0.abs().total_cmp(&b.0.abs())));
    let total: f32 = shifts.iter().map(|s| s.1).sum();
    let mut shift = 0.0;
    let mut run = 0.0;
    for (j, &(sv, k)) in shifts.iter().enumerate() {
        run += k;
        if run >= total * 0.5 - 1e-3 {
            // Exactly half: between this one and the next, pick the smaller.
            shift = if (run - total * 0.5).abs() < 1e-3 && j + 1 < shifts.len() && shifts[j + 1].0.abs() < sv.abs() { shifts[j + 1].0 } else { sv };
            break;
        }
    }
    let mut notes = Vec::new();
    if shift.abs() > 0.06 {
        let mean = |v: usize| per.iter().map(|a| [a.1, a.2][v]).sum::<f32>() / total;
        notes.push(format!(
            "overall the model is {} than the picture (lightness {:.0} against {:.0} of 100): darker or lighter paint, or just other light; the notes below even this out",
            if shift > 0.0 { "darker" } else { "lighter" },
            mean(1) * 100.0,
            mean(0) * 100.0
        ));
    }
    let m: Vec<[f32; 3]> = m.iter().map(|c| [c[0] + shift, c[1], c[2]]).collect();
    let ms = blur3(&m, &inner, n, r);

    let (pd, md) = (detail(&p, &ps), detail(&m, &ms));

    // Per pixel color match, and per area sums.
    struct Acc {
        k: f32,
        p: [f32; 3],
        m: [f32; 3],
        pd: f32,
        md: f32,
        x: f32,
        y: f32,
    }
    let mut acc: Vec<Acc> = centers.iter().map(|_| Acc { k: 0.0, p: [0.0; 3], m: [0.0; 3], pd: 0.0, md: 0.0, x: 0.0, y: 0.0 }).collect();
    let mut heat = vec![[0.93f32, 0.93, 0.94]; n * n];
    let mut color_score = 0.0f32;
    for &i in &idx {
        let a = &mut acc[label[i]];
        a.k += 1.0;
        for c in 0..3 {
            a.p[c] += ps[i][c];
            a.m[c] += ms[i][c];
        }
        a.pd += pd[i];
        a.md += md[i];
        a.x += (i % n) as f32;
        a.y += (i / n) as f32;
        let d = dist(ps[i], ms[i]);
        color_score += (1.0 - d / 0.2).max(0.0);
        // Gray (the picture, faint) where it matches; yellow to red as it differs.
        let t = (d / 0.15).min(1.0);
        let g = 0.55 + 0.4 * from_oklab(p[i])[1];
        heat[i] = if t < 0.15 { [g; 3] } else { [g + (1.0 - g) * t, g * (1.0 - 0.5 * t) + 0.35 * t * (1.0 - t), g * (1.0 - t)] };
    }
    // Area borders, and the parts compared nowhere (edges) in a lighter gray.
    for i in 0..n * n {
        if !inner[i] && (pic_mask[i] || model_mask[i]) {
            heat[i] = [0.84, 0.85, 0.87];
        }
        let (x, y) = (i % n, i / n);
        if inner[i] && x + 1 < n && y + 1 < n && (label[i] != label[i + 1] || label[i] != label[i + n]) && inner[i + 1] && inner[i + n] {
            heat[i] = [0.25, 0.25, 0.3];
        }
    }
    let color_score = color_score / idx.len() as f32;

    let (pw, ph) = ((bx.2 - bx.0).max(1.0), (bx.3 - bx.1).max(1.0));
    let rows = ["top", "middle", "bottom"];
    let cols = ["left", "center", "right"];
    let mut regions = Vec::new();
    let mut detail_score = 0.0;
    for a in &acc {
        if a.k == 0.0 {
            continue;
        }
        let pc = a.p.map(|v| v / a.k);
        let mc = a.m.map(|v| v / a.k);
        let (dp, dm) = (a.pd / a.k, a.md / a.k);
        let area = a.k / idx.len() as f32;
        // Detail only counts once it is visible at all (about 1% lightness).
        let (dp1, dm1) = (dp.max(0.01), dm.max(0.01));
        detail_score += area * dp1.min(dm1) / dp1.max(dm1);
        let cx = (((a.x / a.k - bx.0) / pw * 3.0).floor() as i64).clamp(0, 2) as usize;
        let cy = (((a.y / a.k - bx.1) / ph * 3.0).floor() as i64).clamp(0, 2) as usize;
        let place = if cx == 1 && cy == 1 { "middle".to_string() } else { format!("{} {}", rows[cy], cols[cx]) };
        let mut what: Vec<String> = Vec::new();
        let dl = mc[0] - pc[0];
        if dl.abs() > 0.04 {
            what.push(format!("{} ({:.0} against {:.0} of 100)", if dl > 0.0 { "lighter" } else { "darker" }, mc[0] * 100.0, pc[0] * 100.0));
        }
        let (pch, mch) = ((pc[1].powi(2) + pc[2].powi(2)).sqrt(), (mc[1].powi(2) + mc[2].powi(2)).sqrt());
        let hue_off = pch > 0.035 && mch > 0.035 && {
            let hue = |c: [f32; 3]| c[2].atan2(c[1]).to_degrees();
            let dh = (hue(mc) - hue(pc) + 540.0).rem_euclid(360.0) - 180.0;
            dh.abs() * pch.min(mch) > 1.2 && dh.abs() > 12.0
        };
        // With another hue, "more colorful" is noise unless it is a big step.
        if (mch - pch).abs() > if hue_off { 0.06 } else { 0.025 } {
            what.push(if mch > pch { "more colorful".into() } else if mch < 0.035 { "gray where the picture has color".into() } else { "grayer".into() });
        }
        // A hue step matters more on a strong color.
        if hue_off {
            what.push(format!("another hue (closer to {})", color_name(mc).replace("dark ", "").replace("light ", "").replace("grayish ", "")));
        }
        if dp > 0.012 && dp > dm * 1.8 {
            what.push(format!("smoother: the picture has {:.1}x the fine detail here (grain, speckles, scratches, small parts)", dp / dm.max(0.002)));
        } else if dm > 0.012 && dm > dp * 1.8 {
            what.push(format!("busier: the model has {:.1}x the fine detail of the picture here", dm / dp.max(0.002)));
        }
        let color_diff = dist(pc, mc);
        let says = if what.is_empty() { String::new() } else { format!("the model is {}", what.join(", ")) };
        regions.push(LookRegion {
            name: color_name(pc),
            place,
            area,
            picture: hex(pc),
            model: hex([mc[0] - shift, mc[1], mc[2]]),
            color_diff,
            detail_picture: dp,
            detail_model: dm,
            says,
        });
    }
    regions.sort_by(|a, b| b.area.total_cmp(&a.area));
    // Two areas with the same name: tell them apart by place.
    let mut ranked: Vec<(f32, String)> = Vec::new();
    for r in &regions {
        if r.says.is_empty() || r.area < 0.03 {
            continue;
        }
        let weight = r.area * (r.color_diff + 0.03 * (r.detail_picture.max(0.002) / r.detail_model.max(0.002)).ln().abs());
        ranked.push((weight, format!("the {} part ({}, {:.0}% of the object, picture {} model {}): {}", r.name, r.place, r.area * 100.0, r.picture, r.model, r.says)));
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    notes.extend(ranked.into_iter().map(|(_, s)| s));
    Some(Look { score: 0.7 * color_score + 0.3 * detail_score, regions, notes, heat })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklab_round_trips() {
        for c in [[0.2, 0.5, 0.8], [1.0, 1.0, 1.0], [0.0, 0.0, 0.0], [0.9, 0.3, 0.1]] {
            let back = from_oklab(oklab(c));
            for k in 0..3 {
                assert!((back[k] - c[k]).abs() < 2e-3, "{c:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn names_are_plain() {
        let name = |r: f32, g: f32, b: f32| color_name(oklab([r, g, b]));
        assert_eq!(name(0.45, 0.28, 0.15), "brown");
        assert_eq!(name(0.5, 0.5, 0.5), "gray");
        assert_eq!(name(0.8, 0.1, 0.1), "red");
        assert_eq!(name(0.1, 0.3, 0.8), "blue");
        assert_eq!(name(0.1, 0.4, 0.15), "green");
        assert_eq!(name(0.03, 0.15, 0.04), "dark green");
        assert_eq!(name(0.97, 0.97, 0.96), "white");
    }

    /// Two halves: the left one matches, the right one is the wrong color and
    /// has no speckles. The notes must name the right half, and only it.
    #[test]
    fn finds_the_wrong_half() {
        let n = 200;
        let mut pic = vec![[0.0; 3]; n * n];
        let mut model = vec![[0.0; 3]; n * n];
        let mask: Vec<bool> = (0..n * n).map(|i| (20..180).contains(&(i % n)) && (20..180).contains(&(i / n))).collect();
        for i in 0..n * n {
            let (x, y) = (i % n, i / n);
            if x < 100 {
                pic[i] = [0.2, 0.3, 0.7];
                model[i] = [0.2, 0.3, 0.7];
            } else {
                // Rusty speckles on brown in the picture; plain red on the model.
                let speck = ((x * 7 + y * 13) % 5 == 0) as u8 as f32 * 0.15;
                pic[i] = [0.45 - speck, 0.28 - speck, 0.15 - speck * 0.5];
                model[i] = [0.8, 0.15, 0.12];
            }
        }
        let l = look(&pic, &mask, &model, &mask, n, (20.0, 20.0, 180.0, 180.0)).expect("a look");
        assert_eq!(l.regions.len(), 2, "{:?}", l.regions);
        assert_eq!(l.notes.len(), 1, "{:?}", l.notes);
        let note = &l.notes[0];
        assert!(note.contains("brown") && note.contains("right"), "{note}");
        assert!(note.contains("smoother") && note.contains("colorful"), "{note}");
        assert!(l.score < 0.8 && l.score > 0.3, "{}", l.score);
        // The same picture on both sides is a full match.
        let same = look(&pic, &mask, &pic, &mask, n, (20.0, 20.0, 180.0, 180.0)).unwrap();
        assert!(same.score > 0.99 && same.notes.is_empty(), "{} {:?}", same.score, same.notes);
    }
}
