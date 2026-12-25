//! Turns the shared LyfeOS design tokens into CSS variables for the settings
//! page. Solid surfaces only: no blur, no transparency, no animation.

use design_tokens::ui::{fonts, Metrics, UiTheme};
use design_tokens::TokenSet;

/// HTML page with the generated token CSS and script reference.
pub fn page() -> String {
    include_str!("../assets/index.html").replace("/*__TOKENS__*/", &styles())
}

/// The browser script.
pub fn script() -> &'static str {
    include_str!("../assets/app.js")
}

fn vars(theme: &UiTheme) -> String {
    format!(
        "--bg:{};--surface:{};--raised:{};--text:{};--muted:{};--accent:{};--accent-fill:{};--accent-text:{};--focus:{};--border:{};--danger:{};",
        theme.background.to_hex(),
        theme.surface.to_hex(),
        theme.surface_raised.to_hex(),
        theme.text.to_hex(),
        theme.text_muted.to_hex(),
        theme.accent.to_hex(),
        theme.accent_fill.to_hex(),
        theme.accent_text.to_hex(),
        theme.focus_ring.to_hex(),
        theme.border.to_hex(),
        theme.danger.to_hex(),
    )
}

fn palette(name: &str, fallback: &str) -> String {
    TokenSet::embedded()
        .palette_color(name)
        .map(|color| color.to_hex())
        .unwrap_or_else(|_| fallback.to_string())
}

/// CSS with `:root` (light/paper), dark and high-contrast token values.
pub fn styles() -> String {
    let metrics = Metrics::standard();
    let mut css = String::new();
    css.push_str(&format!(
        ":root{{{}{}{}{}{}{}{}--font-ui:\"{}\",\"Segoe UI\",system-ui,sans-serif;--font-serif:\"{}\",Georgia,serif;--font-mono:\"{}\",\"Cascadia Mono\",ui-monospace,monospace;--radius:{}px;--radius-lg:{}px;--control-h:{}px;--gap:{}px;--focus-w:{}px;--font-body:{}px;--font-small:{}px;--font-title:{}px;}}",
        vars(&UiTheme::light()),
        format!("--lilac:{};--sky:{};--cobalt:{};--paper:{};--ink:{};", palette("lilac", "#C4B5ED"), palette("sky", "#A6C9F5"), palette("cobalt", "#1845F5"), palette("paper", "#F5F5F2"), palette("ink", "#17171B")),
        "",
        "",
        "",
        "",
        "",
        fonts::UI,
        fonts::SERIF,
        fonts::MONO,
        metrics.radius,
        metrics.radius_large,
        metrics.control_height,
        metrics.gap,
        metrics.focus_width,
        metrics.font_body,
        metrics.font_small,
        metrics.font_title,
    ));
    css.push_str(&format!(
        "[data-theme=\"dark\"]{{{}}}",
        vars(&UiTheme::dark())
    ));
    css.push_str(&format!(
        "[data-theme=\"high-contrast\"]{{{}}}",
        vars(&UiTheme::high_contrast())
    ));
    css.push_str(include_str!("../assets/style.css"));
    css
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_include_every_theme_and_token_colour() {
        let css = styles();
        for theme in ["light", "dark", "high-contrast"] {
            let t = UiTheme::named(theme);
            assert!(css.contains(&t.background.to_hex()), "{theme} background missing");
            assert!(css.contains(&t.accent_fill.to_hex()), "{theme} accent fill missing");
            assert!(css.contains(&t.danger.to_hex()), "{theme} danger missing");
        }
        assert!(css.contains("[data-theme=\"dark\"]"));
        assert!(css.contains("[data-theme=\"high-contrast\"]"));
        // Solid surfaces: no blur or continuous animation.
        assert!(!css.contains("backdrop-filter"));
        assert!(!css.contains("@keyframes"));
    }

    #[test]
    fn page_has_tokens_injected_and_no_placeholder() {
        let html = page();
        assert!(html.contains("--accent-fill:"));
        assert!(!html.contains("/*__TOKENS__*/"));
        assert!(html.contains("/assets/app.js"));
    }
}
