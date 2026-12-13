use glam::Vec3;

pub const DEFAULT_COLOR: Vec3 = Vec3::new(0.8, 0.8, 0.8);

pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// Parses "#rgb" or "#rrggbb" (sRGB) into a linear color.
pub fn parse_color(s: &str) -> Result<Vec3, String> {
    let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("invalid color {s:?}, expected \"#rrggbb\""));
    }
    let expanded: String = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).collect(),
        6 => hex.to_string(),
        _ => return Err(format!("invalid color {s:?}, expected \"#rrggbb\"")),
    };
    let v = u32::from_str_radix(&expanded, 16).map_err(|_| format!("invalid color {s:?}"))?;
    let ch = |shift: u32| srgb_to_linear(((v >> shift) & 0xff) as f32 / 255.0);
    Ok(Vec3::new(ch(16), ch(8), ch(0)))
}
