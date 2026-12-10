use merman::{
    LayoutBackend, OperationControl, PngRequest, Renderer,
    svg::export::{
        NativeFontContext, NativeFontError, NativeFontLimits, RasterOptions, RasterSizeLimit,
        bundled_font_data,
    },
    theme::{Appearance, BuiltinPreset},
};
use std::{error::Error, sync::LazyLock, time::Duration};

const RASTER_SCALE: f32 = 2.0;

type RenderResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

pub(crate) fn render_png(source: &str, dark: bool) -> RenderResult<Vec<u8>> {
    static LIGHT: LazyLock<RenderResult<Renderer>> =
        LazyLock::new(|| diagram_renderer(Appearance::Light));
    static DARK: LazyLock<RenderResult<Renderer>> =
        LazyLock::new(|| diagram_renderer(Appearance::Dark));
    let renderer = (if dark { &*DARK } else { &*LIGHT })
        .as_ref()
        .map_err(ToString::to_string)?;
    let request = PngRequest::default()
        .with_svg(renderer.default_svg_request())
        .with_options(
            RasterOptions::default()
                .with_scale(RASTER_SCALE)
                .with_size_limit(RasterSizeLimit::max_side_length(1536)),
        );
    let control = OperationControl::new().with_deadline(Duration::from_secs(2));
    Ok(renderer
        .render_png_with(source, request, control)?
        .into_bytes())
}

fn diagram_renderer(appearance: Appearance) -> RenderResult<Renderer> {
    static FONTS: LazyLock<Result<NativeFontContext, NativeFontError>> = LazyLock::new(|| {
        NativeFontContext::from_font_bytes(
            bundled_font_data(),
            NativeFontLimits::default(),
            &OperationControl::new(),
        )
    });
    let fonts = FONTS.as_ref().map_err(ToString::to_string)?;
    Ok(Renderer::builder()
        .with_default_layout(LayoutBackend::Dagre)
        .with_theme_preset(BuiltinPreset::Studio, Some(appearance))
        .with_native_font_context(fonts.clone())?
        .build()?)
}
