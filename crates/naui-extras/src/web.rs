//! The Web: a `<span>` styled with CSS, inside another that takes the room.
//!
//! The host stretches what it holds over its whole area, so the outer `<span>` is a
//! transparent flex container and the colored one keeps its size inside it.
//!
//! CSS has no system colors for success, warning and danger; those are the ones naui
//! uses for `TextColor`. `AccentColor` is missing from some browsers, which ignore a
//! declaration with a value they do not know, so a color of this crate's is written
//! first and stays there. In forced colors (Windows' high contrast) the browser drops
//! the background, and the border, transparent otherwise, draws the shape.

use naui::{Error, NativeHost, Result, Sizing, TextColor};
use wasm_bindgen::JsCast;
use web_sys::{CssStyleDeclaration, HtmlElement};

use crate::{Look, Shape, Tone};

pub(crate) struct Platform {
    mark: HtmlElement,
}

fn error(what: &str) -> Error {
    Error::new("make a tag or a badge", what)
}

fn span() -> Result<HtmlElement> {
    web_sys::window()
        .and_then(|window| window.document())
        .ok_or_else(|| error("no document"))?
        .create_element("span")
        .ok()
        .and_then(|element| element.dyn_into().ok())
        .ok_or_else(|| error("could not make a <span>"))
}

fn write(style: &CssStyleDeclaration, properties: &[(&str, &str)]) {
    for (property, value) in properties {
        let _ = style.set_property(property, value);
    }
}

/// The accent color where the browser has no `AccentColor`.
const ACCENT_FALLBACK: &str = "light-dark(#0969da, #4493f8)";

/// The tone's color, and one to use where the browser does not know the first.
fn color(tone: Tone) -> (&'static str, &'static str) {
    let known = |color: TextColor| {
        let color = color.css_color().unwrap_or("CanvasText");
        (color, color)
    };
    match tone {
        Tone::Neutral => {
            let gray = "light-dark(#59636e, #9198a1)";
            (gray, gray)
        }
        Tone::Accent => ("AccentColor", ACCENT_FALLBACK),
        Tone::Success => known(TextColor::Success),
        Tone::Warning => known(TextColor::Warning),
        Tone::Danger => known(TextColor::Danger),
    }
}

/// The text color on the tone's solid color.
const ON_SOLID: &str = "light-dark(#ffffff, #0d1117)";

impl Platform {
    pub(crate) fn new(host: &NativeHost, look: &Look) -> Result<Platform> {
        let outer = span()?;
        write(
            &outer.style(),
            &[
                ("display", "flex"),
                ("align-items", "center"),
                ("justify-content", "flex-start"),
            ],
        );
        let mark = span()?;
        write(
            &mark.style(),
            &[
                ("flex", "0 1 auto"),
                ("min-width", "0"),
                ("box-sizing", "border-box"),
                ("border", "1px solid transparent"),
                ("overflow", "hidden"),
                ("text-overflow", "ellipsis"),
                ("white-space", "nowrap"),
                ("text-align", "center"),
                ("line-height", "1.3"),
            ],
        );
        outer
            .append_child(&mark)
            .map_err(|_| error("could not place the <span>"))?;
        let platform = Platform { mark };
        platform.show(host, look);
        host.backend().set_hosted_element(Some(&outer));
        Ok(platform)
    }

    pub(crate) fn show(&self, _host: &NativeHost, look: &Look) {
        let style = self.mark.style();
        let shape: &[(&str, &str)] = match look.shape {
            Shape::Tag => &[
                ("font-size", "0.8em"),
                ("font-weight", "500"),
                ("border-radius", "6px"),
                ("padding", "0.1em 0.5em"),
                ("min-width", "0"),
                ("height", "auto"),
                ("flex-shrink", "1"),
            ],
            Shape::Badge => &[
                ("font-size", "0.75em"),
                ("font-weight", "600"),
                ("border-radius", "999px"),
                ("padding", "0.1em 0.35em"),
                // 1 桁でも丸く見えるよう、幅は高さ (行 1.3em + 余白 0.2em + 枠 2px) を下回らない。
                ("min-width", "calc(1.5em + 2px)"),
                ("height", "auto"),
                ("flex-shrink", "0"),
            ],
            Shape::Dot => &[
                ("border-radius", "999px"),
                ("padding", "0"),
                ("min-width", "8px"),
                ("height", "8px"),
                ("flex-shrink", "0"),
            ],
        };
        write(&style, shape);

        let (named, fallback) = color(look.tone);
        for color in [fallback, named] {
            // 知らない色を含む宣言は無視され、先に書いた方が残る。
            let background = match (look.shape, look.tone) {
                (Shape::Tag, Tone::Neutral) => {
                    "color-mix(in srgb, CanvasText 10%, transparent)".to_owned()
                }
                (Shape::Tag, _) => format!("color-mix(in srgb, {color} 18%, transparent)"),
                _ => color.to_owned(),
            };
            let _ = style.set_property("background-color", &background);
        }
        match (look.shape, look.tone) {
            (Shape::Tag, _) => write(&style, &[("color", "CanvasText")]),
            // AccentColor の上の文字の色はブラウザが決めている。
            (_, Tone::Accent) => {
                write(&style, &[("color", ON_SOLID), ("color", "AccentColorText")]);
            }
            _ => write(&style, &[("color", ON_SOLID)]),
        }

        if self.mark.text_content().as_deref() != Some(look.text.as_str()) {
            self.mark.set_text_content(Some(&look.text));
        }
        match &look.label {
            // 役割の無い <span> は aria-label を持てないので、まとめて 1 つの絵として読ませる。
            Some(label) => {
                let _ = self.mark.set_attribute("role", "img");
                let _ = self.mark.set_attribute("aria-label", label);
            }
            None => {
                let _ = self.mark.remove_attribute("role");
                let _ = self.mark.remove_attribute("aria-label");
            }
        }
    }

    pub(crate) fn sized(&self, _sizing: Sizing) {}

    pub(crate) fn mark_size(&self) -> (f64, f64) {
        let rect = self.mark.get_bounding_client_rect();
        (rect.width(), rect.height())
    }

    pub(crate) fn shown_text(&self) -> String {
        self.mark.text_content().unwrap_or_default()
    }

    pub(crate) fn is_cut_off(&self) -> bool {
        self.mark.scroll_width() > self.mark.client_width()
    }

    /// The colors as computed by the browser.
    pub(crate) fn paint(&self) -> String {
        let style = web_sys::window()
            .and_then(|window| window.get_computed_style(&self.mark).ok())
            .flatten();
        let read = |property: &str| {
            style
                .as_ref()
                .and_then(|style| style.get_property_value(property).ok())
                .unwrap_or_default()
        };
        format!("{} on {}", read("color"), read("background-color"))
    }

    pub(crate) fn described_as(&self) -> Option<String> {
        self.mark.get_attribute("aria-label")
    }
}
