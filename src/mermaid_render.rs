use merman::{
    LayoutBackend, OperationControl, PngRequest, Renderer,
    svg::export::{
        NativeFontContext, NativeFontLimits, RasterOptions, RasterSizeLimit, bundled_font_data,
    },
    theme::{Appearance, BuiltinPreset},
};
use std::{sync::LazyLock, time::Duration};

const RASTER_SCALE: f32 = 2.0;

pub(crate) fn render_png(source: &str, dark: bool) -> Option<Vec<u8>> {
    static LIGHT: LazyLock<Option<Renderer>> =
        LazyLock::new(|| diagram_renderer(Appearance::Light));
    static DARK: LazyLock<Option<Renderer>> = LazyLock::new(|| diagram_renderer(Appearance::Dark));
    let renderer = if dark {
        DARK.as_ref()?
    } else {
        LIGHT.as_ref()?
    };
    let request = PngRequest::default()
        .with_svg(renderer.default_svg_request())
        .with_options(
            RasterOptions::default()
                .with_scale(RASTER_SCALE)
                .with_size_limit(RasterSizeLimit::max_side_length(1536)),
        );
    let control = OperationControl::new().with_deadline(Duration::from_secs(2));
    Some(
        renderer
            .render_png_with(source, request, control)
            .ok()?
            .into_bytes(),
    )
}

fn diagram_renderer(appearance: Appearance) -> Option<Renderer> {
    static FONTS: LazyLock<Option<NativeFontContext>> = LazyLock::new(|| {
        NativeFontContext::from_font_bytes(
            bundled_font_data(),
            NativeFontLimits::default(),
            &OperationControl::new(),
        )
        .ok()
    });
    Renderer::builder()
        .with_default_layout(LayoutBackend::Dagre)
        .with_theme_preset(BuiltinPreset::Studio, Some(appearance))
        .with_native_font_context(FONTS.clone()?)
        .ok()?
        .build()
        .ok()
}
