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
    // Rendering tests check the output independently of machine load.
    // The expired-deadline test covers cancellation without waiting.
    let timeout = (!cfg!(test)).then_some(Duration::from_secs(2));
    render_png_with_timeout(source, dark, timeout)
}

fn render_png_with_timeout(
    source: &str,
    dark: bool,
    timeout: Option<Duration>,
) -> RenderResult<Vec<u8>> {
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
    let control = OperationControl::new();
    if let Some(timeout) = timeout {
        control.set_deadline(timeout);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use merman::{CancelReason, RenderError};

    #[test]
    fn expired_deadline_cancels_rendering() {
        let source = "flowchart LR\n  A[Start] --> B[Finish]";
        let error = render_png_with_timeout(source, false, Some(Duration::ZERO)).unwrap_err();
        assert!(matches!(
            error.downcast_ref::<RenderError>(),
            Some(RenderError::Cancelled(cancelled)) if cancelled.reason == CancelReason::DeadlineExceeded
        ));
    }
}
