use wasm_bindgen::prelude::*;

#[path = "../../../src/mermaid_render.rs"]
mod mermaid_render;

#[wasm_bindgen]
pub fn render_diagram(source: &str, dark: bool) -> Option<Vec<u8>> {
    mermaid_render::render_png(source, dark).ok()
}
