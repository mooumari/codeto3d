//! WebAssembly bindings: the same kernel in browsers, Node, Bun, Deno and edge runtimes.

use codeto3d_core::{self as core, RenderOptions, Source, View};
use wasm_bindgen::prelude::*;

fn err(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

/// Scene IR (JSON string) -> .glb bytes. `pose`: freeze skeletons in this named
/// pose, or empty for a normal (skinned) export.
#[wasm_bindgen(js_name = buildGlb)]
pub fn build_glb(ir: &str, pose: &str) -> Result<Vec<u8>, JsError> {
    let scene = core::parse_scene(ir).map_err(err)?;
    core::build_glb_posed(&scene, (!pose.is_empty()).then_some(pose)).map_err(err)
}

/// Scene IR -> Wavefront OBJ with quads, as JSON: `obj` and `mtl` (texts),
/// `quads`, `triangles`, `quadArea` (share of the surface in quads), `valence4`
/// (share of points with four edges), `cornerMedian` and `cornerWorst`
/// (degrees off square), `fallbacks`. `mtl_name`: the .mtl file name the .obj
/// points to. `quads`: remesh into rows that follow the shape (a direction
/// field) instead of joining triangles in pairs.
#[wasm_bindgen(js_name = buildObj)]
pub fn build_obj(ir: &str, mtl_name: &str, quads: bool) -> Result<String, JsError> {
    let scene = core::parse_scene(ir).map_err(err)?;
    let (obj, mtl, st) = core::obj::build_obj(&scene, mtl_name, core::obj::ObjOptions { quads }).map_err(err)?;
    Ok(serde_json::json!({
        "obj": obj, "mtl": mtl, "quads": st.quads, "triangles": st.triangles, "quadArea": st.quad_area,
        "valence4": st.valence4, "cornerMedian": st.corner_median, "cornerWorst": st.corner_worst, "fallbacks": st.fallbacks,
    })
    .to_string())
}

/// Scene IR -> PNG preview. `views` is comma-separated (front,right,top,iso,...).
/// `pose` is a skeleton pose name, or empty for none. `bones` draws the skeletons.
/// `object` shows only that object (name or path) and its children, or empty for all.
/// `part` zooms to every part with that name, or empty to fit everything.
/// `layer` shows only that material layer's mask, or empty for the full look.
/// `clip` (with `part`) leaves out what is in front of the zoomed spot.
#[wasm_bindgen(js_name = renderPng)]
#[allow(clippy::too_many_arguments)]
pub fn render_png(ir: &str, size: u32, views: &str, source: &str, pose: &str, bones: bool, object: &str, part: &str, layer: &str, clip: bool) -> Result<Vec<u8>, JsError> {
    let scene = core::parse_scene(ir).map_err(err)?;
    let views = View::parse_list(views).map_err(err)?;
    let source = Source::parse(source).map_err(err)?;
    core::render_png(&scene, &RenderOptions { size, views, source, pose: (!pose.is_empty()).then(|| pose.to_string()),
        bones,
        focus: (!object.is_empty()).then(|| object.to_string()),
        part: (!part.is_empty()).then(|| part.to_string()),
        labels: true,
        bloom: true,
        layer: (!layer.is_empty()).then(|| layer.to_string()),
        clip,
    }).map_err(err)
}

/// A .glb file -> PNG preview, drawn as it is (meshes, normals, pictures).
/// `object` shows only that node and what hangs under it; `part` zooms to a node,
/// "x,y,z,r" or "x0,y0,z0,x1,y1,z1". `source`: glb (default), mesh or wireframe.
#[wasm_bindgen(js_name = renderGlbFilePng)]
pub fn render_glb_file_png(glb: &[u8], size: u32, views: &str, source: &str, object: &str, part: &str) -> Result<Vec<u8>, JsError> {
    let views = View::parse_list(views).map_err(err)?;
    let source = Source::parse(source).map_err(err)?;
    core::render_glb_file_png(glb, &RenderOptions { size, views, source, pose: None,
        bones: false,
        focus: (!object.is_empty()).then(|| object.to_string()),
        part: (!part.is_empty()).then(|| part.to_string()),
        labels: true,
        bloom: true,
        layer: None,
        clip: false,
    }).map_err(err)
}

/// A comparison of the model with a picture: the PICTURE | MODEL | DIFFERENCE
/// image, and the report as JSON (`{"outlineMatch": 0.9, "notes": [...]}`).
#[wasm_bindgen]
pub struct Comparison {
    png: Vec<u8>,
    report: String,
}

#[wasm_bindgen]
impl Comparison {
    #[wasm_bindgen(getter)]
    pub fn png(&self) -> Vec<u8> {
        self.png.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn report(&self) -> String {
        self.report.clone()
    }
}

/// Scene IR + picture bytes (PNG or JPEG) -> comparison. `view`: the picture's
/// angle (front, iso, yaw:pitch[:fov], ...). `pose`, `object`: empty for none.
#[wasm_bindgen(js_name = comparePng)]
pub fn compare_png(ir: &str, picture: &[u8], view: &str, size: u32, source: &str, pose: &str, object: &str) -> Result<Comparison, JsError> {
    let scene = core::parse_scene(ir).map_err(err)?;
    let source = Source::parse(source).map_err(err)?;
    let opts = RenderOptions {
        source,
        pose: (!pose.is_empty()).then(|| pose.to_string()),
        focus: (!object.is_empty()).then(|| object.to_string()),
        ..RenderOptions::default()
    };
    let (png, r) = core::compare_views_png(&scene, picture, view, size, &opts).map_err(err)?;
    let tried: Vec<_> = r.tried.iter().map(|(v, s)| serde_json::json!({ "view": v, "outlineMatch": s })).collect();
    let regions: Vec<_> = r
        .regions
        .iter()
        .map(|g| {
            serde_json::json!({ "name": g.name, "place": g.place, "area": g.area, "picture": g.picture, "model": g.model,
                "colorDiff": g.color_diff, "detailPicture": g.detail_picture, "detailModel": g.detail_model, "says": g.says })
        })
        .collect();
    let report = serde_json::json!({ "outlineMatch": r.outline_match, "notes": r.notes, "view": r.view, "tried": tried,
        "lookMatch": r.look_match, "lookNotes": r.look_notes, "regions": regions }).to_string();
    Ok(Comparison { png, report })
}

/// Scene IR -> guide pictures for painting the model with an image tool, as
/// JSON: `[{ "name": "front.normal.png", "data": "<base64>" }, ...]` (see
/// `codeto3d_core::guides`). `views` is comma-separated.
#[wasm_bindgen]
pub fn guides(ir: &str, views: &str, size: u32) -> Result<String, JsError> {
    let scene = core::parse_scene(ir).map_err(err)?;
    let views = View::parse_list(views).map_err(err)?;
    let files = core::guides(&scene, &views, size).map_err(err)?;
    let list: Vec<_> = files.iter().map(|(n, b)| serde_json::json!({ "name": n, "data": core::picture::base64_encode(b) })).collect();
    Ok(serde_json::Value::Array(list).to_string())
}

/// Scene IR -> JSON report string.
#[wasm_bindgen]
pub fn inspect(ir: &str) -> Result<String, JsError> {
    let scene = core::parse_scene(ir).map_err(err)?;
    core::inspect_json(&scene).map_err(err)
}

/// Scene IR -> spatial check report (JSON): overlaps, near misses, floating objects.
/// A tolerance or near limit below zero means "pick for me".
#[wasm_bindgen(js_name = checkJson)]
pub fn check_json(ir: &str, tolerance: f32, near: f32) -> Result<String, JsError> {
    let scene = core::parse_scene(ir).map_err(err)?;
    core::check_json(&scene, (tolerance >= 0.0).then_some(tolerance), (near >= 0.0).then_some(near)).map_err(err)
}

/// Scene IR + spatial questions (JSON) -> answers (JSON list).
#[wasm_bindgen(js_name = queryJson)]
pub fn query_json(ir: &str, query: &str) -> Result<String, JsError> {
    let scene = core::parse_scene(ir).map_err(err)?;
    core::query_json(&scene, query).map_err(err)
}

#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
