//! `inspect --summary`: a short text version of the inspect report.

use std::collections::HashSet;

use serde_json::Value;

/// A number as JavaScript prints `+x.toFixed(3)`: 1.5, 0.002, 2.
fn n3(x: f64) -> String {
    // Rounded from the exact value of x, as toFixed does (not from x * 1000).
    let r: f64 = format!("{x:.3}").parse().unwrap_or(x);
    if r == 0.0 {
        "0".into()
    } else {
        format!("{r}")
    }
}

fn size(v: &Value) -> String {
    v.as_array().into_iter().flatten().map(|x| n3(x.as_f64().unwrap_or(0.0))).collect::<Vec<_>>().join(" x ")
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).collect()
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn pct(c: f64) -> String {
    if c < 0.01 {
        "<1%".into()
    } else {
        format!("{}%", (c * 100.0).round())
    }
}

pub fn inspect(r: &Value) -> String {
    let mut lines = vec![format!(
        "{} objects, {} triangles, scene size {}",
        r["objectCount"],
        r["triangles"],
        if r["sceneBounds"].is_object() { size(&r["sceneBounds"]["size"]) } else { "empty".into() }
    )];
    let placed = strs(&r["placed"]);
    if !placed.is_empty() {
        lines.push("placed:".into());
        lines.extend(placed.iter().map(|p| format!("- {p}")));
    }
    let mut groups = 0;
    // Layers not on any sampled spot of a material, said once at the end by layer.
    let mut missing: Vec<(String, Vec<String>)> = Vec::new();
    // Warnings said once for several objects, below: not again on each.
    let mut shared: HashSet<(u64, u64)> = HashSet::new();
    for g in r["repeated"].as_array().into_iter().flatten() {
        for it in g["items"].as_array().into_iter().flatten() {
            shared.insert((it[0].as_u64().unwrap_or(u64::MAX), it[1].as_u64().unwrap_or(u64::MAX)));
        }
    }
    for (oi, o) in r["objects"].as_array().into_iter().flatten().enumerate() {
        let warnings = strs(&o["warnings"]);
        let tris = o["triangles"].as_u64().unwrap_or(0);
        // Pure groups (no surface of their own, nothing to say) only add noise.
        if tris == 0 && warnings.is_empty() && !o["skeleton"].is_object() {
            groups += 1;
            continue;
        }
        let mut mats: Vec<String> = o["materials"].as_object().into_iter().flatten().map(|(k, v)| format!("{k} {v}")).collect();
        mats.extend(strs(&o["paints"]).into_iter().map(|p| format!("{p} (paint)")));
        let mut extra: Vec<String> = Vec::new();
        let pieces = num(&o["pieces"]);
        if pieces > 1.0 {
            extra.push(format!("{} pieces", o["pieces"]));
        }
        if num(&o["hollowSpaces"]) > 0.0 {
            extra.push(format!("{} hollow", o["hollowSpaces"]));
        }
        if num(&o["openEdges"]) > 0.0 {
            extra.push(format!("{} open edges", o["openEdges"]));
        }
        let lods = strs(&o["lods"]);
        if !lods.is_empty() {
            extra.push(format!("lods {} tris", lods.join("/")));
        }
        let dropped = num(&o["lodsDropped"]);
        if dropped > 0.0 {
            extra.push(format!("{} lod level{} left out (already simple)", o["lodsDropped"], if dropped > 1.0 { "s" } else { "" }));
        }
        if o["collision"].is_object() {
            let c = &o["collision"];
            extra.push(format!("collision {} (fills {}%)", c["shape"].as_str().unwrap_or(""), (num(&c["fill"]) * 100.0).round()));
        }
        if let Some(s) = o["sameMeshAs"].as_str() {
            extra.push(format!("same mesh as {s} in the file"));
        }
        if !o["ownPicturesInFile"].is_null() && o["ownPicturesInFile"] != Value::Bool(false) {
            let v = &o["ownPicturesInFile"];
            extra.push(format!("own pictures in the file: {}", v.as_str().map(String::from).unwrap_or_else(|| v.to_string())));
        }
        let wb = &o["worldBounds"];
        let mut line = format!(
            "- {}: {} tris, size {} at {}, voxel {}",
            o["path"].as_str().unwrap_or(""),
            tris,
            if wb.is_object() { size(&wb["size"]) } else { "empty".into() },
            if wb.is_object() { size(&wb["center"]) } else { "-".into() },
            o["voxelSize"]
        );
        if !mats.is_empty() {
            line.push_str(&format!("; materials: {}", mats.join(", ")));
        }
        if !extra.is_empty() {
            line.push_str(&format!("; {}", extra.join(", ")));
        }
        lines.push(line);
        let layers = o["layers"].as_array().cloned().unwrap_or_default();
        if !layers.is_empty() {
            // One line per material: what covers how much, then what is not on it.
            let mut by_mat: Vec<(String, Vec<&Value>)> = Vec::new();
            for l in &layers {
                let m = l["material"].as_str().unwrap_or("").to_string();
                match by_mat.iter_mut().find(|(k, _)| *k == m) {
                    Some((_, v)) => v.push(l),
                    None => by_mat.push((m, vec![l])),
                }
            }
            let path = o["path"].as_str().unwrap_or("");
            for (mat, ls) in by_mat {
                let on: Vec<String> = ls
                    .iter()
                    .filter(|l| num(&l["covers"]) > 0.0)
                    .map(|l| format!("{} {}", l["layer"].as_str().unwrap_or(""), pct(num(&l["covers"]))))
                    .collect();
                for l in ls.iter().filter(|l| num(&l["covers"]) <= 0.0) {
                    let name = l["layer"].as_str().unwrap_or("").to_string();
                    let at = format!("{path} ({mat})");
                    match missing.iter_mut().find(|(k, _)| *k == name) {
                        Some((_, v)) => v.push(at),
                        None => missing.push((name, vec![at])),
                    }
                }
                let spots = ls[0]["spots"].as_u64().unwrap_or(0);
                lines.push(format!(
                    "    layers on {mat} ({spots} spot{}): {}",
                    if spots == 1 { "" } else { "s" },
                    if on.is_empty() { "none show".into() } else { on.join(", ") }
                ));
            }
        }
        if o["skeleton"].is_object() {
            let s = &o["skeleton"];
            let poses = strs(&s["poses"]);
            lines.push(format!(
                "    skeleton: {} bones, poses: {}",
                s["bones"].as_array().map_or(0, Vec::len),
                if poses.is_empty() { "none".into() } else { poses.join(", ") }
            ));
        }
        for (wi, w) in warnings.iter().enumerate() {
            if !shared.contains(&(oi as u64, wi as u64)) {
                lines.push(format!("    warning: {w}"));
            }
        }
    }
    let repeated = r["repeated"].as_array().cloned().unwrap_or_default();
    if !repeated.is_empty() {
        lines.push("the same warning on several objects:".into());
        for g in &repeated {
            lines.push(format!("- warning {}", g["says"].as_str().unwrap_or("")));
        }
    }
    let others = strs(&r["piecesOnOthers"]);
    if !others.is_empty() {
        let n = others.len();
        let shown = others[..n.min(8)].join(", ") + &if n > 8 { format!(" and {} more", n - 8) } else { String::new() };
        lines.push(format!(
            "note: {n} object{} made of separate pieces that each touch another object ({shown}): fine for fittings like rivets, rails and lamps",
            if n > 1 { "s are" } else { " is" }
        ));
    }
    if !missing.is_empty() {
        lines.push("layers not on any sampled spot (nowhere there, or only on tiny areas):".into());
        for (layer, at) in &missing {
            let shown = at[..at.len().min(6)].join(", ") + &if at.len() > 6 { format!(" and {} more", at.len() - 6) } else { String::new() };
            lines.push(format!("- {layer}: {shown}"));
        }
        lines.push("(layer numbers come from a few sampled spots: rough when there are few. See one layer with render --layer <name>)".into());
    }
    if groups > 0 {
        lines.push(format!("({groups} group{} with no surface of their own not shown)", if groups > 1 { "s" } else { "" }));
    }
    lines.join("\n")
}
