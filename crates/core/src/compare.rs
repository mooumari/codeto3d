//! Compares a model with a picture of the real thing: finds the object in the
//! picture (by its plain background, or a PNG's transparency), draws the model
//! from the same angle, lines the two outlines up, and says where they differ.

use crate::font::draw_text;
use crate::{Error, Result};

/// A decoded picture, sRGB 0..1.
pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<[f32; 3]>,
    /// Present when the picture has transparency.
    pub alpha: Option<Vec<f32>>,
}

/// Reads a PNG or JPEG.
pub fn decode(bytes: &[u8]) -> Result<Picture> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        decode_png(bytes)
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        decode_jpeg(bytes)
    } else {
        Err(Error("the picture must be a PNG or JPEG file".into()))
    }
}

fn decode_png(bytes: &[u8]) -> Result<Picture> {
    let mut dec = png::Decoder::new(bytes);
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| Error(format!("could not read the PNG: {e}")))?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| Error(format!("could not read the PNG: {e}")))?;
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err(Error("could not read the PNG's palette".into())),
    };
    let mut rgb = Vec::with_capacity(w * h);
    let mut alpha = (ch == 2 || ch == 4).then(|| Vec::with_capacity(w * h));
    for px in buf[..w * h * ch].chunks_exact(ch) {
        let f = |v: u8| v as f32 / 255.0;
        rgb.push(if ch < 3 { [f(px[0]); 3] } else { [f(px[0]), f(px[1]), f(px[2])] });
        if let Some(a) = alpha.as_mut() {
            a.push(f(px[ch - 1]));
        }
    }
    // A fully solid alpha channel says nothing about where the object is.
    if alpha.as_ref().is_some_and(|a| a.iter().all(|&v| v > 0.99)) {
        alpha = None;
    }
    Ok(Picture { w, h, rgb, alpha })
}

fn decode_jpeg(bytes: &[u8]) -> Result<Picture> {
    let mut dec = jpeg_decoder::Decoder::new(bytes);
    let px = dec.decode().map_err(|e| Error(format!("could not read the JPEG: {e}")))?;
    let info = dec.info().ok_or_else(|| Error("could not read the JPEG".into()))?;
    let (w, h) = (info.width as usize, info.height as usize);
    let f = |v: u8| v as f32 / 255.0;
    let rgb = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => px.chunks_exact(3).map(|p| [f(p[0]), f(p[1]), f(p[2])]).collect(),
        jpeg_decoder::PixelFormat::L8 => px.iter().map(|&v| [f(v); 3]).collect(),
        jpeg_decoder::PixelFormat::L16 => px.chunks_exact(2).map(|p| [f(p[0]); 3]).collect(),
        jpeg_decoder::PixelFormat::CMYK32 => px
            .chunks_exact(4)
            .map(|p| {
                let k = 1.0 - f(p[3]);
                [(1.0 - f(p[0])) * k, (1.0 - f(p[1])) * k, (1.0 - f(p[2])) * k]
            })
            .collect(),
    };
    Ok(Picture { w, h, rgb, alpha: None })
}

/// A square working canvas: colors (sRGB 0..1) and which pixels are the object.
struct Canvas {
    rgb: Vec<[f32; 3]>,
    mask: Vec<bool>,
}

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

/// Fits the picture into an n x n canvas and finds the object in it.
fn picture_canvas(p: &Picture, n: usize) -> (Canvas, Option<String>) {
    // Background: the middle color of the picture's border.
    let mut border = Vec::new();
    for x in 0..p.w {
        border.push(p.rgb[x]);
        border.push(p.rgb[(p.h - 1) * p.w + x]);
    }
    for y in 0..p.h {
        border.push(p.rgb[y * p.w]);
        border.push(p.rgb[y * p.w + p.w - 1]);
    }
    let bg = [0, 1, 2].map(|c| median(border.iter().map(|b| b[c]).collect()));
    let show_bg = if p.alpha.is_some() { [0.91, 0.918, 0.925] } else { bg };
    let scale = n as f32 / p.w.max(p.h) as f32;
    let (ox, oy) = ((n as f32 - p.w as f32 * scale) * 0.5, (n as f32 - p.h as f32 * scale) * 0.5);
    let mut rgb = vec![show_bg; n * n];
    let mut mask = vec![false; n * n];
    for y in 0..n {
        for x in 0..n {
            // Average the picture pixels under this canvas pixel (box filter).
            let (sx0, sy0) = ((x as f32 - ox) / scale, (y as f32 - oy) / scale);
            let (sx1, sy1) = (sx0 + 1.0 / scale, sy0 + 1.0 / scale);
            if sx1 <= 0.0 || sy1 <= 0.0 || sx0 >= p.w as f32 || sy0 >= p.h as f32 {
                continue;
            }
            let (ax, ay) = (sx0.max(0.0) as usize, sy0.max(0.0) as usize);
            let (bx, by) = ((sx1.ceil() as usize).clamp(ax + 1, p.w), (sy1.ceil() as usize).clamp(ay + 1, p.h));
            let (mut c, mut a, mut k) = ([0.0f32; 3], 0.0, 0.0);
            for py in ay..by {
                for px in ax..bx {
                    let i = py * p.w + px;
                    for ch in 0..3 {
                        c[ch] += p.rgb[i][ch];
                    }
                    a += p.alpha.as_ref().map_or(1.0, |al| al[i]);
                    k += 1.0;
                }
            }
            let c = c.map(|v| v / k);
            let a = a / k;
            let i = y * n + x;
            if p.alpha.is_some() {
                rgb[i] = [0, 1, 2].map(|ch| c[ch] * a + show_bg[ch] * (1.0 - a));
                mask[i] = a > 0.5;
            } else {
                rgb[i] = c;
                let d = (0..3).map(|ch| (c[ch] - bg[ch]).abs()).fold(0.0, f32::max);
                mask[i] = d > 0.1;
            }
        }
    }
    keep_big_parts(&mut mask, n);
    let filled = mask.iter().filter(|&&m| m).count() as f32 / (n * n) as f32;
    let note = if filled < 0.003 {
        Some("could not find the object in the picture: use a plain background that differs from the object, or a PNG with a transparent background".to_string())
    } else if filled > 0.9 {
        Some("the object seems to fill the whole picture: the background is probably not plain, so the outline match means little. Use a plain background or a transparent PNG".to_string())
    } else {
        None
    };
    (Canvas { rgb, mask }, note)
}

/// Pixels whose whole square of radius `r` is in the mask.
pub(crate) fn erode_mask(mask: &[bool], n: usize, r: usize) -> Vec<bool> {
    erode(mask, n, r)
}

/// Pixels whose whole square of radius `r` is in the mask.
fn erode(mask: &[bool], n: usize, r: usize) -> Vec<bool> {
    let mut out = vec![false; n * n];
    for y in r..n.saturating_sub(r) {
        for x in r..n.saturating_sub(r) {
            out[y * n + x] = (y - r..=y + r).all(|yy| (x - r..=x + r).all(|xx| mask[yy * n + xx]));
        }
    }
    out
}

/// Pixels within a square of radius `r` of the mask.
fn dilate(mask: &[bool], n: usize, r: usize) -> Vec<bool> {
    let mut out = vec![false; n * n];
    for (i, _) in mask.iter().enumerate().filter(|(_, &v)| v) {
        let (x, y) = (i % n, i / n);
        for yy in y.saturating_sub(r)..(y + r + 1).min(n) {
            for xx in x.saturating_sub(r)..(x + r + 1).min(n) {
                out[yy * n + xx] = true;
            }
        }
    }
    out
}

/// Drops specks: keeps the largest connected part and others at least 2% its size.
fn keep_big_parts(mask: &mut [bool], n: usize) {
    let mut label = vec![u32::MAX; n * n];
    let mut sizes = Vec::new();
    let mut stack = Vec::new();
    for start in 0..n * n {
        if !mask[start] || label[start] != u32::MAX {
            continue;
        }
        let id = sizes.len() as u32;
        let mut count = 0usize;
        label[start] = id;
        stack.push(start);
        while let Some(i) = stack.pop() {
            count += 1;
            let (x, y) = (i % n, i / n);
            let mut visit = |j: usize| {
                if mask[j] && label[j] == u32::MAX {
                    label[j] = id;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < n {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - n);
            }
            if y + 1 < n {
                visit(i + n);
            }
        }
        sizes.push(count);
    }
    let big = sizes.iter().copied().max().unwrap_or(0);
    for i in 0..n * n {
        if mask[i] && sizes[label[i] as usize] * 50 < big {
            mask[i] = false;
        }
    }
}

/// Pixel box of the object: (x0, y0, x1, y1), ends exclusive.
fn bbox(mask: &[bool], n: usize) -> Option<(f32, f32, f32, f32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for (i, &m) in mask.iter().enumerate() {
        if m {
            let (x, y) = (i % n, i / n);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    (x0 != usize::MAX).then_some((x0 as f32, y0 as f32, x1 as f32, y1 as f32))
}

/// What `compare` found.
#[derive(Debug, Clone, Default)]
pub struct CompareReport {
    /// Outline match: shared area over combined area (1 = the same outline).
    pub outline_match: f32,
    /// Plain-language differences, biggest first.
    pub notes: Vec<String>,
    /// The view compared (as you would write it for `--view`).
    pub view: String,
    /// When several views were tried: each one (as written for `--view`) and its
    /// outline match, best first.
    pub tried: Vec<(String, f32)>,
    /// Look match: how close the colors and fine surface detail are where both
    /// have the object (0..1), once the overall lightness is evened out. None
    /// when the outlines share too little area.
    pub look_match: Option<f32>,
    /// What differs in color and detail, in words, biggest first.
    pub look_notes: Vec<String>,
    /// The picture's color areas and how the model does in each, biggest first.
    pub regions: Vec<crate::look::LookRegion>,
}

/// A picture made ready for scoring many model renders quickly.
pub struct Target {
    canvas: Canvas,
    n: usize,
}

pub fn target(picture: &Picture, n: usize) -> Target {
    Target { canvas: picture_canvas(picture, n).0, n }
}

/// The outline match of one model render (`m` x `m` RGB on the preview
/// background) against the picture (0 when the model drew nothing), and how far
/// the colors are apart where both have the object (0..1, mean per channel):
/// an outline looks the same from the front and the back, the colors do not.
pub fn outline_match(t: &Target, model_rgb: &[u8], m: usize) -> (f32, f32) {
    let n = t.n;
    let Some((model, _, _, _)) = fit(&t.canvas, model_rgb, m, n) else { return (0.0, 1.0) };
    let (mut both, mut either, mut color) = (0usize, 0usize, 0.0f32);
    for i in 0..n * n {
        let (a, b) = (t.canvas.mask[i], model.mask[i]);
        if a && b {
            both += 1;
            color += (0..3).map(|c| (t.canvas.rgb[i][c] - model.rgb[i][c]).abs()).sum::<f32>() / 3.0;
        }
        either += (a || b) as usize;
    }
    (both as f32 / either.max(1) as f32, if both > 0 { color / both as f32 } else { 1.0 })
}

/// Scales and moves the model render onto the picture's canvas: same center,
/// and the longer side of the object's box the same length. Returns the model
/// canvas and the picture's and model's boxes (x0, y0, x1, y1).
#[allow(clippy::type_complexity)]
fn fit(pic: &Canvas, model_rgb: &[u8], m: usize, n: usize) -> Option<(Canvas, (f32, f32, f32, f32), (f32, f32, f32, f32), f32)> {
    // Model pixels: anything that is not the plain preview background.
    let bg: Vec<[u8; 3]> = (0..m).map(|y| crate::render::background_rgb8(y, m)).collect();
    let model_mask: Vec<bool> = (0..m * m).map(|i| model_rgb[i * 3..i * 3 + 3] != bg[i / m]).collect();
    let mb = bbox(&model_mask, m)?;
    let pb = bbox(&pic.mask, n).unwrap_or((0.0, 0.0, n as f32, n as f32));
    let (pw, ph) = (pb.2 - pb.0, pb.3 - pb.1);
    let (mw, mh) = (mb.2 - mb.0, mb.3 - mb.1);
    // Two ways to line up: the boxes (same center, the longer side the same
    // length), or the solid area (same amount, same center of mass), which one
    // long thin part (a cable, a pole) cannot throw off. Keep the better fit.
    let by_box = (if ph >= pw { ph / mh } else { pw / mw }, ((pb.0 + pb.2) * 0.5, (pb.1 + pb.3) * 0.5), ((mb.0 + mb.2) * 0.5, (mb.1 + mb.3) * 0.5));
    let mass = |mask: &[bool], w: usize| {
        let (mut sx, mut sy, mut k) = (0.0f64, 0.0f64, 0.0f64);
        for (i, _) in mask.iter().enumerate().filter(|(_, &v)| v) {
            sx += (i % w) as f64 + 0.5;
            sy += (i / w) as f64 + 0.5;
            k += 1.0;
        }
        (k, ((sx / k.max(1.0)) as f32, (sy / k.max(1.0)) as f32))
    };
    let ((pa, pcm), (ma, mcm)) = (mass(&pic.mask, n), mass(&model_mask, m));
    let by_area = (((pa / ma.max(1.0)).sqrt()) as f32, pcm, mcm);
    let a = place(model_rgb, &model_mask, m, n, by_box);
    let b = place(model_rgb, &model_mask, m, n, by_area);
    let iou = |c: &Canvas| {
        let (both, either) = (0..n * n).fold((0usize, 0usize), |(b, e), i| (b + (pic.mask[i] && c.mask[i]) as usize, e + (pic.mask[i] || c.mask[i]) as usize));
        both as f32 / either.max(1) as f32
    };
    let (model, s) = if pa > 0.0 && iou(&b) > iou(&a) + 0.005 { (b, by_area.0) } else { (a, by_box.0) };
    Some((model, pb, mb, s))
}

/// Draws the model render onto an n x n canvas, scaled by `s` about the model
/// point `mc`, which lands on the canvas point `pc`.
fn place(model_rgb: &[u8], model_mask: &[bool], m: usize, n: usize, (s, (pcx, pcy), (mcx, mcy)): (f32, (f32, f32), (f32, f32))) -> Canvas {
    let mut model = Canvas { rgb: vec![[0.91, 0.918, 0.925]; n * n], mask: vec![false; n * n] };
    for y in 0..n {
        for x in 0..n {
            // Average the model pixels under this canvas pixel.
            let sx0 = (x as f32 - pcx) / s + mcx;
            let sy0 = (y as f32 - pcy) / s + mcy;
            let step = (1.0 / s).max(1.0);
            let (mut c, mut hit, mut k) = ([0.0f32; 3], 0.0, 0.0);
            let taps = step.ceil() as usize;
            for ty in 0..taps {
                for tx in 0..taps {
                    let (sx, sy) = (sx0 + (tx as f32 + 0.5) * step / taps as f32, sy0 + (ty as f32 + 0.5) * step / taps as f32);
                    if sx < 0.0 || sy < 0.0 || sx >= m as f32 || sy >= m as f32 {
                        continue;
                    }
                    let j = sy as usize * m + sx as usize;
                    if model_mask[j] {
                        for ch in 0..3 {
                            c[ch] += model_rgb[j * 3 + ch] as f32 / 255.0;
                        }
                        hit += 1.0;
                    }
                    k += 1.0;
                }
            }
            if k > 0.0 && hit / k >= 0.5 {
                let i = y * n + x;
                model.mask[i] = true;
                model.rgb[i] = c.map(|v| v / hit);
            }
        }
    }
    model
}

/// Compares the model render (`model_rgb`, `m` x `m`, with the preview
/// background) with the picture. Returns the comparison image (PNG) and a report.
pub fn compare(picture: &Picture, model_rgb: &[u8], m: usize, n: usize) -> Result<(Vec<u8>, CompareReport)> {
    let (pic, pic_note) = picture_canvas(picture, n);
    let mut notes = Vec::new();
    notes.extend(pic_note);
    let Some((model, pb, mb, _)) = fit(&pic, model_rgb, m, n) else {
        return Err(Error("the model drew nothing from this angle".into()));
    };
    let (pw, ph) = (pb.2 - pb.0, pb.3 - pb.1);
    let (mw, mh) = (mb.2 - mb.0, mb.3 - mb.1);

    // Scores.
    let (mut both, mut either) = (0usize, 0usize);
    let mut cells = [[(0usize, 0usize); 3]; 3]; // (missing, extra) per region
    let cell = |x: usize, y: usize| {
        let cx = (((x as f32 - pb.0) / pw * 3.0).floor() as i64).clamp(0, 2) as usize;
        let cy = (((y as f32 - pb.1) / ph * 3.0).floor() as i64).clamp(0, 2) as usize;
        (cx, cy)
    };
    for i in 0..n * n {
        let (a, b) = (pic.mask[i], model.mask[i]);
        if a && b {
            both += 1;
        }
        if a || b {
            either += 1;
        }
        if a != b {
            let (cx, cy) = cell(i % n, i / n);
            if a {
                cells[cy][cx].0 += 1;
            } else {
                cells[cy][cx].1 += 1;
            }
        }
    }
    let outline_match = both as f32 / either.max(1) as f32;
    let area = pic.mask.iter().filter(|&&v| v).count().max(1) as f32;
    // Proportions: width over height, model against picture.
    let ratio = (mw / mh) / (pw / ph);
    if (ratio - 1.0).abs() > 0.03 {
        let pct = ((ratio - 1.0).abs() * 100.0).round();
        let way = if ratio > 1.0 { "wider" } else { "narrower" };
        notes.push(format!(
            "the model is {pct}% {way} for its height than the object in the picture (if its shape looks right, the angle or lens may be off: try --view auto)"
        ));
    }
    // Where the object's area sits inside its box: a shift means a part is in
    // the wrong place (or the model's box is stretched by one long part).
    let centroid = |mask: &[bool]| {
        let (mut sx, mut sy, mut k) = (0.0f32, 0.0f32, 0.0f32);
        for (i, _) in mask.iter().enumerate().filter(|(_, &v)| v) {
            sx += (i % n) as f32;
            sy += (i / n) as f32;
            k += 1.0;
        }
        (sx / k.max(1.0), sy / k.max(1.0))
    };
    let (pc, mc) = (centroid(&pic.mask), centroid(&model.mask));
    let (dx, dy) = ((mc.0 - pc.0) / pw, (mc.1 - pc.1) / ph);
    for (d, more, less, axis) in [(dx, "right", "left", "width"), (dy, "down", "up", "height")] {
        if d.abs() > 0.03 {
            notes.push(format!(
                "the model's bulk sits {:.0}% of the {axis} further {} than the picture's: a part is in the wrong place or too big, or one thin part stretches the model's box",
                d.abs() * 100.0,
                if d > 0.0 { more } else { less }
            ));
        }
    }
    // Thin parts (rods, bars, cables): a few pixels off there costs a lot.
    let open = |mask: &[bool]| dilate(&erode(mask, n, 2), n, 2);
    let (po, mo) = (open(&pic.mask), open(&model.mask));
    let (b2, e2) = (0..n * n).fold((0usize, 0usize), |(b, e), i| (b + (po[i] && mo[i]) as usize, e + (po[i] || mo[i]) as usize));
    let thick_match = b2 as f32 / e2.max(1) as f32;
    if thick_match - outline_match > 0.04 {
        notes.push(format!(
            "much of the difference is in thin parts (rods, bars, cables): without them the outline match is {:.0}%",
            thick_match * 100.0
        ));
    }
    let rows = ["top", "middle", "bottom"];
    let cols = ["left", "center", "right"];
    let mut spots: Vec<(f32, String)> = Vec::new();
    for (cy, row) in cells.iter().enumerate() {
        for (cx, &(miss, ext)) in row.iter().enumerate() {
            let place = if cy == 1 && cx == 1 { "middle".to_string() } else { format!("{} {}", rows[cy], cols[cx]) };
            for (count, what) in [(miss, "missing"), (ext, "extra")] {
                let f = count as f32 / area;
                if f > 0.015 {
                    let msg = if what == "missing" {
                        format!("{place}: the picture has object where the model has none ({:.1}% of the object's area)", f * 100.0)
                    } else {
                        format!("{place}: the model has parts where the picture shows none ({:.1}% of the object's area)", f * 100.0)
                    };
                    spots.push((f, msg));
                }
            }
        }
    }
    spots.sort_by(|a, b| b.0.total_cmp(&a.0));
    notes.extend(spots.into_iter().take(6).map(|(_, s)| s));

    let look = crate::look::look(&pic.rgb, &pic.mask, &model.rgb, &model.mask, n, pb);

    // The picture: PICTURE | MODEL | DIFFERENCE | LOOK, then the notes.
    let mut lines: Vec<String> = std::iter::once(format!("outline match {:.0}%  (blue: only in the picture, red: only in the model)", outline_match * 100.0))
        .chain(notes.iter().cloned())
        .collect();
    if let Some(l) = &look {
        lines.push(format!("look match {:.0}%  (colors and fine detail where both have the object; LOOK: yellow to red where colors differ)", l.score * 100.0));
        lines.extend(l.notes.iter().cloned());
    }
    // Long notes wrap.
    let max_chars = ((n * if look.is_some() { 4 } else { 3 } + 12 - 16) / 6).max(40);
    let lines: Vec<String> = lines.iter().flat_map(|l| wrap(l, max_chars)).collect();
    let text_h = 10 + lines.len() * 12;
    let gap = 4;
    let panels = if look.is_some() { 4 } else { 3 };
    let w = n * panels + gap * (panels - 1);
    let h = n + text_h;
    let mut img = vec![255u8; w * h * 3];
    let put = |img: &mut [u8], x: usize, y: usize, c: [f32; 3]| {
        let i = (y * w + x) * 3;
        for ch in 0..3 {
            img[i + ch] = (c[ch].clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    };
    for y in 0..n {
        for x in 0..n {
            let i = y * n + x;
            put(&mut img, x, y, pic.rgb[i]);
            put(&mut img, n + gap + x, y, model.rgb[i]);
            let luma = 0.3 * pic.rgb[i][0] + 0.59 * pic.rgb[i][1] + 0.11 * pic.rgb[i][2];
            let g = 0.55 + 0.4 * luma;
            let c = match (pic.mask[i], model.mask[i]) {
                (true, false) => [0.2, 0.5, 1.0],
                (false, true) => [0.95, 0.25, 0.2],
                (true, true) => [g * 0.8; 3],
                (false, false) => [g; 3],
            };
            put(&mut img, 2 * (n + gap) + x, y, c);
            if let Some(l) = &look {
                put(&mut img, 3 * (n + gap) + x, y, l.heat[i]);
            }
        }
    }
    let scale = if n >= 256 { 2 } else { 1 };
    for (k, label) in ["PICTURE", "MODEL", "DIFFERENCE", "LOOK"].iter().take(panels).enumerate() {
        draw_text(&mut img, w, k * (n + gap) + 8, 8, label, scale, [60, 60, 70]);
    }
    for (k, line) in lines.iter().enumerate() {
        draw_text(&mut img, w, 8, n + 6 + k * 12, &line.to_uppercase(), 1, [40, 40, 50]);
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| Error(e.to_string()))?;
        writer.write_image_data(&img).map_err(|e| Error(e.to_string()))?;
    }
    let (look_match, look_notes, regions) = match look {
        Some(l) => (Some(l.score), l.notes, l.regions),
        None => (None, Vec::new(), Vec::new()),
    };
    Ok((out, CompareReport { outline_match, notes, look_match, look_notes, regions, ..CompareReport::default() }))
}

/// Splits a line at spaces so no piece is longer than `max` characters.
fn wrap(line: &str, max: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    for word in line.split(' ') {
        let cur = out.last_mut().unwrap();
        if !cur.is_empty() && cur.len() + 1 + word.len() > max {
            out.push(format!("   {word}"));
        } else {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
        }
    }
    out
}
