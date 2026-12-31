//! Styles, scripts and pictures. All of them are part of the program.

use std::sync::LazyLock;

use axum::extract::Path;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

/// The only place with colours; the other style file uses its names.
pub const THEME: &str = include_str!("../../design/theme.css");
pub const STYLE: &str = include_str!("assets/app.css");
const ICON: &str = include_str!("../../assets/logo/odwarden-icon.svg");
const WORDMARK: &str = include_str!("../../assets/logo/odwarden-wordmark.svg");

pub const HTMX_LICENCE: &str = include_str!("assets/vendor/htmx.LICENSE");
pub const UPLOT_LICENCE: &str = include_str!("assets/vendor/uplot.LICENSE");

/// The name of the program for the top of every page, in the colours of the theme.
pub static LOGO: LazyLock<String> =
    LazyLock::new(|| WORDMARK.replace("fill=\"#0E1726\"", "fill=\"var(--ink)\""));

/// The addresses have the version, so a new program never gets old files.
pub async fn file(Path((_, name)): Path<(String, String)>) -> Response {
    const CSS: &str = "text/css; charset=utf-8";
    const SCRIPT: &str = "text/javascript; charset=utf-8";
    let (kind, content) = match name.as_str() {
        "theme.css" => (CSS, THEME),
        "app.css" => (CSS, STYLE),
        "uplot.css" => (CSS, include_str!("assets/vendor/uplot.min.css")),
        "app.js" => (SCRIPT, include_str!("assets/app.js")),
        "htmx.js" => (SCRIPT, include_str!("assets/vendor/htmx.min.js")),
        "uplot.js" => (SCRIPT, include_str!("assets/vendor/uplot.min.js")),
        "icon.svg" => ("image/svg+xml", ICON),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let headers = [
        (header::CONTENT_TYPE, kind),
        (header::CACHE_CONTROL, "private, max-age=3600"),
    ];
    (headers, content).into_response()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use regex::Regex;

    use super::*;

    #[test]
    fn colours_are_only_in_the_theme() {
        let colour = Regex::new(r"#[0-9a-fA-F]{3,8}\b|\b(?:rgb|hsl|oklch)a?\(").unwrap();
        for text in [STYLE, include_str!("assets/app.js")] {
            assert_eq!(colour.find(text).map(|found| found.as_str()), None);
        }
        assert!(LOGO.contains("var(--ink)") && !LOGO.contains("#0E1726"));
    }

    fn brightness(hex: &str) -> f64 {
        let part = |index: usize| {
            let value = u8::from_str_radix(&hex[index..index + 2], 16).unwrap();
            let value = f64::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(0) + 0.7152 * part(2) + 0.0722 * part(4)
    }

    /// Every text colour on every background it is used on, in both themes.
    #[test]
    fn text_has_enough_contrast() {
        let entry =
            Regex::new(r"--([a-z0-9-]+): light-dark\(#([0-9a-f]{6}), #([0-9a-f]{6})\)").unwrap();
        let colours: HashMap<&str, [&str; 2]> = entry
            .captures_iter(THEME)
            .map(|found| found.extract::<3>().1)
            .map(|[name, light, dark]| (name, [light, dark]))
            .collect();
        let code = ["surface", "added-bg", "removed-bg"];
        let everywhere = ["bg", "surface", "surface-2"];
        let mut pairs = vec![
            ("on-brand", "brand"),
            ("blocked", "blocked-bg"),
            ("warning", "warning-bg"),
            ("passed", "passed-bg"),
        ];
        for text in ["ink", "muted", "brand"] {
            pairs.extend(everywhere.map(|background| (text, background)));
        }
        for text in [
            "ink",
            "muted",
            "code-comment",
            "code-string",
            "code-number",
            "code-keyword",
            "code-name",
        ] {
            pairs.extend(code.map(|background| (text, background)));
        }
        for (text, background) in pairs {
            for (theme, name) in ["light", "dark"].iter().enumerate() {
                let (a, b) = (
                    brightness(colours[text][theme]),
                    brightness(colours[background][theme]),
                );
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(
                    contrast >= 4.5,
                    "{text} on {background}, {name}: {contrast:.2}"
                );
            }
        }
    }
}
