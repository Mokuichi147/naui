//! Widgets that no platform has, for [naui](https://crates.io/crates/naui): a
//! [`Tag`] and a [`Badge`].
//!
//! They are common in current UIs, but AppKit, UIKit, GTK and HTML have no control for
//! them, and WinUI only one for a badge with a number (`InfoBadge`), so naui itself
//! does not carry them. This crate builds each one from the platform's own pieces and
//! places it with [`NativeHost`]:
//!
//! | Platform | Built from | Colors |
//! | --- | --- | --- |
//! | macOS | An `NSTextField` label on a layer-backed `NSView` | `NSColor`'s system colors |
//! | iOS | A `UILabel` on a `UIView` | `UIColor`'s system colors |
//! | Linux | A `GtkLabel` in a `GtkBox` with a CSS class | libadwaita's named colors |
//! | Windows | A `TextBlock` in a `Border` | WinUI's theme resources |
//! | Web | A `<span>` styled with CSS | CSS system colors, and naui's own for success, warning and danger |
//!
//! The text is a real text element, so the platform's font, the light and dark
//! appearance and assistive technology come with it.
//!
//! ```no_run
//! use naui::{Orientation, Settings};
//! use naui_extras::{Badge, Tag, Tone};
//!
//! fn main() -> naui::Result<()> {
//!     naui::run(Settings::new("inbox"), |ui| {
//!         let window = ui.window("Inbox", 320.0, 120.0)?;
//!         let row = ui.stack(Orientation::Horizontal)?;
//!         row.set_spacing(8.0);
//!         row.append(&ui.label("Release notes")?);
//!
//!         let tag = Tag::new(ui, "Draft")?;
//!         tag.set_tone(Tone::Warning);
//!         row.append(&tag);
//!
//!         let unread = Badge::new(ui, 3)?;
//!         unread.set_label(Some("3 unread comments"));
//!         row.append(&unread);
//!
//!         window.set_child(&row);
//!         window.show();
//!         Ok(())
//!     })
//! }
//! ```
//!
//! # What they share
//!
//! Both implement [`AsWidget`], so they go into containers as naui's own widgets do,
//! and take the common methods (`set_visible`, `set_tooltip` and the others). They fit
//! their content. Where the parent gives more room than that (`Sizing::fill_width`, a
//! wide `Grid` cell), the colored part keeps its size: at the leading edge, centered
//! vertically.
//!
//! They only show something: neither takes focus nor reports clicks. Clones share
//! the same widget.
//!
//! # Versions
//!
//! `NativeHost` takes the platform's own types, and on Windows those are the ones of
//! naui's projection of WinUI 3 (`naui-winui3`). So this crate is released together
//! with naui, and is used with the naui of the same version.

use std::cell::RefCell;
use std::rc::Rc;

use naui::{AsWidget, NativeHost, Result, Sizing, Ui, Widget};

// 塗りの上に載せる文字の色を自分で選ぶのは macOS と iOS だけ。単体テストはどこでも走らせる。
#[cfg(any(target_os = "macos", target_os = "ios", test))]
mod contrast;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;

#[cfg(target_os = "ios")]
#[path = "ios.rs"]
mod platform;

#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android")),
    not(target_arch = "wasm32")
))]
#[path = "gtk.rs"]
mod platform;

#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod platform;

/// What a [`Tag`] or a [`Badge`] says by its color.
///
/// The colors are the platform's own for that meaning, in its light and dark
/// appearances. A color alone does not reach everyone: say the same in the text, or
/// in the description given with `set_label`.
///
/// | Tone | macOS, iOS | Linux | Windows | Web |
/// | --- | --- | --- | --- | --- |
/// | `Neutral` | `systemGray` (a tag: a tint of the text color) | the window's text color | `TextFillColorSecondary` (a tag: `SystemFillColorNeutralBackground`) | chosen by this crate |
/// | `Accent` | the accent color | `accent_bg_color` | the colors of `InfoBadge` (a tag: a tint of `SystemFillColorAttention`) | `AccentColor` |
/// | `Success` | `systemGreen` | `success_bg_color` | `SystemFillColorSuccess` | as naui's `TextColor` |
/// | `Warning` | `systemOrange` | `warning_bg_color` | `SystemFillColorCaution` | as naui's `TextColor` |
/// | `Danger` | `systemRed` | `error_bg_color` | `SystemFillColorCritical` | as naui's `TextColor` |
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Tone {
    /// No particular meaning.
    #[default]
    Neutral,
    /// The accent color of the OS: something new or selected.
    Accent,
    /// Success or completion.
    Success,
    /// Something that calls for attention.
    Warning,
    /// Failure or danger.
    Danger,
}

impl Tone {
    /// Every tone.
    pub const ALL: &'static [Tone] = &[
        Tone::Neutral,
        Tone::Accent,
        Tone::Success,
        Tone::Warning,
        Tone::Danger,
    ];
}

/// Which of the three shapes is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// Text on a tint, with slightly rounded corners.
    Tag,
    /// A short text on a solid color, fully rounded and never narrower than it is
    /// high.
    Badge,
    /// A small solid circle with no text.
    Dot,
}

/// Everything the platform's part shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Look {
    pub(crate) shape: Shape,
    pub(crate) tone: Tone,
    /// The text shown. Empty for a dot.
    pub(crate) text: String,
    /// What assistive technology reads in place of the text.
    pub(crate) label: Option<String>,
}

/// What [`Tag`] and [`Badge`] are made of: the platform's view and the host it is in.
#[derive(Clone)]
struct Mark(Rc<MarkInner>);

struct MarkInner {
    host: NativeHost,
    platform: platform::Platform,
    look: RefCell<Look>,
}

impl Mark {
    fn new(ui: &Ui, look: Look) -> Result<Mark> {
        let host = ui.native_host()?;
        let platform = platform::Platform::new(&host, &look)?;
        Ok(Mark(Rc::new(MarkInner {
            host,
            platform,
            look: RefCell::new(look),
        })))
    }

    /// Changes the look, and the platform's view when that made a difference.
    fn change(&self, f: impl FnOnce(&mut Look)) {
        let mut look = self.0.look.borrow().clone();
        f(&mut look);
        if *self.0.look.borrow() == look {
            return;
        }
        self.0.platform.show(&self.0.host, &look);
        *self.0.look.borrow_mut() = look;
    }

    fn set_sizing(&self, sizing: Sizing) {
        self.0.host.set_sizing(sizing);
        self.0.platform.sized(sizing);
    }
}

/// A short word or two on a tinted background: a category, a state, a keyword.
///
/// The text is in the platform's ordinary text color, which stays readable on the
/// tint in every tone. It is one line; where the parent gives less room than it
/// needs, its end is cut off with an ellipsis.
///
/// ```no_run
/// # use naui::{Orientation, Result, Ui};
/// use naui_extras::{Tag, Tone};
///
/// # fn build(ui: &Ui) -> Result<()> {
/// let tags = ui.flow()?;
/// for word in ["rust", "gui", "native"] {
///     tags.append(&Tag::new(ui, word)?);
/// }
/// let state = Tag::new(ui, "Passed")?;
/// state.set_tone(Tone::Success);
/// tags.append(&state);
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Tag {
    mark: Mark,
}

impl Tag {
    /// A tag showing `text`, in [`Tone::Neutral`].
    pub fn new(ui: &Ui, text: &str) -> Result<Tag> {
        let mark = Mark::new(
            ui,
            Look {
                shape: Shape::Tag,
                tone: Tone::Neutral,
                text: one_line(text),
                label: None,
            },
        )?;
        Ok(Tag { mark })
    }

    /// Replaces the text. Line breaks become spaces.
    pub fn set_text(&self, text: &str) {
        self.mark.change(|look| look.text = one_line(text));
    }

    /// The text shown.
    pub fn text(&self) -> String {
        self.mark.0.look.borrow().text.clone()
    }

    /// Changes the color.
    pub fn set_tone(&self, tone: Tone) {
        self.mark.change(|look| look.tone = tone);
    }

    /// The tone set with [`set_tone`](Self::set_tone).
    pub fn tone(&self) -> Tone {
        self.mark.0.look.borrow().tone
    }

    /// What a screen reader reads in place of the text (`"Status: passed"` for a tag
    /// showing `"Passed"`). `None`, the default, reads the text. The same as
    /// [`set_accessible_label`](AsWidget::set_accessible_label).
    pub fn set_label(&self, label: Option<&str>) {
        self.mark.change(|look| look.label = label.map(Into::into));
    }

    /// The [`NativeHost`] the tag is placed in.
    pub fn host(&self) -> &NativeHost {
        &self.mark.0.host
    }
}

/// A count or a dot on a solid color: unread messages, pending updates.
///
/// It goes beside what it counts, as any widget does; naui has no container that lays
/// one widget over another, so it does not sit on the corner of an icon.
///
/// [`set_label`](Self::set_label) says what is counted. A dot has no text at all, so
/// without a description a screen reader passes over it.
///
/// ```no_run
/// # use naui::{AsWidget, Result, Ui};
/// use naui_extras::Badge;
///
/// # fn build(ui: &Ui, unread: u32) -> Result<()> {
/// let badge = Badge::new(ui, unread)?;
/// badge.set_label(Some(&format!("{unread} unread messages")));
/// badge.set_visible(unread > 0);
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Badge {
    mark: Mark,
    count: Rc<RefCell<Count>>,
}

/// What a badge counts.
#[derive(Debug, Clone, Copy)]
struct Count {
    /// `None` for a dot.
    value: Option<u32>,
    max: u32,
}

impl Count {
    fn shape(self) -> Shape {
        self.value.map_or(Shape::Dot, |_| Shape::Badge)
    }

    /// The digits, or the largest count shown and a `+` above it.
    fn text(self) -> String {
        match self.value {
            None => String::new(),
            Some(value) if value > self.max => format!("{}+", self.max),
            Some(value) => value.to_string(),
        }
    }
}

impl Badge {
    /// A badge showing `count`, in [`Tone::Accent`]. 0 is shown as any other count;
    /// hide the badge with `set_visible` where there is nothing to count.
    pub fn new(ui: &Ui, count: u32) -> Result<Badge> {
        Self::with(ui, Some(count))
    }

    /// A small dot with no number, in [`Tone::Accent`].
    pub fn dot(ui: &Ui) -> Result<Badge> {
        Self::with(ui, None)
    }

    fn with(ui: &Ui, value: Option<u32>) -> Result<Badge> {
        let count = Count { value, max: 99 };
        let mark = Mark::new(
            ui,
            Look {
                shape: count.shape(),
                tone: Tone::Accent,
                text: count.text(),
                label: None,
            },
        )?;
        Ok(Badge {
            mark,
            count: Rc::new(RefCell::new(count)),
        })
    }

    /// Changes the count. `None` makes it a dot.
    ///
    /// A description given with [`set_label`](Self::set_label) stays as it is, so
    /// give the new one along with the count.
    pub fn set_count(&self, count: Option<u32>) {
        self.update(|current| current.value = count);
    }

    /// The count, or `None` for a dot. The count given, even above
    /// [`set_max`](Self::set_max).
    pub fn count(&self) -> Option<u32> {
        self.count.borrow().value
    }

    /// The largest count shown as it is. Above it the badge shows this number and a
    /// `+` (`99+`). 99 at first.
    pub fn set_max(&self, max: u32) {
        self.update(|current| current.max = max);
    }

    fn update(&self, f: impl FnOnce(&mut Count)) {
        f(&mut self.count.borrow_mut());
        let count = *self.count.borrow();
        self.mark.change(|look| {
            look.shape = count.shape();
            look.text = count.text();
        });
    }

    /// Changes the color.
    pub fn set_tone(&self, tone: Tone) {
        self.mark.change(|look| look.tone = tone);
    }

    /// The tone set with [`set_tone`](Self::set_tone).
    pub fn tone(&self) -> Tone {
        self.mark.0.look.borrow().tone
    }

    /// What a screen reader reads in place of the number (`"3 unread messages"`).
    /// `None`, the default, reads the number, and nothing for a dot. The same as
    /// [`set_accessible_label`](AsWidget::set_accessible_label).
    pub fn set_label(&self, label: Option<&str>) {
        self.mark.change(|look| look.label = label.map(Into::into));
    }

    /// The [`NativeHost`] the badge is placed in.
    pub fn host(&self) -> &NativeHost {
        &self.mark.0.host
    }
}

/// How many errors GTK found in this crate's CSS. For this crate's tests.
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android")),
    not(target_arch = "wasm32")
))]
#[doc(hidden)]
pub fn __css_errors() -> u32 {
    platform::Platform::css_errors()
}

/// `text` on one line: line breaks become spaces.
fn one_line(text: &str) -> String {
    // `str::lines` は LF と CRLF でしか分けないが、WinUI の TextBlock は CR だけの改行
    // (WinUI の TextBox が返す) や U+2028 でも行を分ける。
    let text = text.replace("\r\n", "\n");
    let breaks = [
        '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    let text = text.strip_suffix(breaks).unwrap_or(&text);
    text.replace(breaks, " ")
}

macro_rules! impl_mark {
    ($t:ident) => {
        impl AsWidget for $t {
            fn as_widget(&self) -> &dyn Widget {
                &self.mark.0.host
            }

            fn set_sizing(&self, sizing: Sizing) {
                self.mark.set_sizing(sizing);
            }

            // 名前は入れ物ではなく、読み上げられる中の要素へ付ける。
            fn set_accessible_label(&self, text: Option<&str>) {
                self.set_label(text);
            }
        }

        impl $t {
            /// The size of the colored part. For this crate's tests.
            #[doc(hidden)]
            pub fn __mark_size(&self) -> (f64, f64) {
                self.mark.0.platform.mark_size()
            }

            /// The text the platform's element holds. For this crate's tests.
            #[doc(hidden)]
            pub fn __shown_text(&self) -> String {
                self.mark.0.platform.shown_text()
            }

            /// Whether the end of the text is cut off. For this crate's tests.
            #[doc(hidden)]
            pub fn __is_cut_off(&self) -> bool {
                self.mark.0.platform.is_cut_off()
            }

            /// Something that differs when the colored part is painted differently.
            /// For this crate's tests.
            #[doc(hidden)]
            pub fn __paint(&self) -> String {
                self.mark.0.platform.paint()
            }

            /// What assistive technology is told, if not the text. For this crate's
            /// tests.
            #[doc(hidden)]
            pub fn __described_as(&self) -> Option<String> {
                self.mark.0.platform.described_as()
            }

            /// Whether GTK gives assistive technology `name` as the name. For this
            /// crate's tests.
            #[cfg(all(
                unix,
                not(any(target_os = "macos", target_os = "ios", target_os = "android")),
                not(target_arch = "wasm32")
            ))]
            #[doc(hidden)]
            pub fn __is_named(&self, name: &str) -> bool {
                self.mark.0.platform.is_named(name)
            }
        }
    };
}

impl_mark!(Tag);
impl_mark!(Badge);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_above_the_maximum_get_a_plus() {
        let text = |value, max| Count { value, max }.text();
        assert_eq!(text(Some(0), 99), "0");
        assert_eq!(text(Some(99), 99), "99");
        assert_eq!(text(Some(100), 99), "99+");
        assert_eq!(text(Some(u32::MAX), 999), "999+");
        assert_eq!(text(None, 99), "");
    }

    #[test]
    fn a_missing_count_is_a_dot() {
        let shape = |value| Count { value, max: 99 }.shape();
        assert_eq!(shape(None), Shape::Dot);
        assert_eq!(shape(Some(0)), Shape::Badge);
    }

    #[test]
    fn text_is_kept_on_one_line() {
        assert_eq!(one_line("in\nprogress"), "in progress");
        assert_eq!(one_line("a\r\nb"), "a b");
        assert_eq!(one_line("a\rb"), "a b");
        assert_eq!(
            one_line("a\u{2028}b\u{2029}c\u{85}d\u{b}e\u{c}f"),
            "a b c d e f"
        );
        assert_eq!(one_line("a\n"), "a");
        assert_eq!(one_line("a\n\nb"), "a  b");
        assert_eq!(one_line("plain"), "plain");
        assert_eq!(one_line(""), "");
    }
}
