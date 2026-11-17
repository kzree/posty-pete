//! Presentational pieces shared by the views that show a response.

use domain::body_format::BodyFormat;
use gpui::{App, IntoElement, ParentElement, Styled, div};
use gpui_component::{ActiveTheme, h_flex, v_flex};

/// The editor highlighter for a body format.
pub fn editor_language(format: BodyFormat) -> &'static str {
    match format {
        BodyFormat::Json => "json",
        BodyFormat::Html => "html",
        BodyFormat::Xml => "html", // gpui-component 0.9 has no XML grammar
        BodyFormat::Css => "css",
        BodyFormat::JavaScript => "javascript",
        BodyFormat::Yaml => "yaml",
        BodyFormat::Text => "text",
    }
}

/// Response headers as name–value rows.
pub fn headers_list(headers: &[(String, String)], cx: &App) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    v_flex()
        .gap_1()
        .children(headers.iter().map(|(name, value)| {
            h_flex()
                .gap_4()
                .items_start()
                .text_sm()
                .child(
                    div()
                        .w_48()
                        .flex_none()
                        .text_color(muted)
                        .child(name.clone()),
                )
                .child(div().flex_1().min_w_0().child(value.clone()))
        }))
}
