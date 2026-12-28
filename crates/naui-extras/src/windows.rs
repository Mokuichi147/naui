//! Windows: a `TextBlock` in a `Border`, colored with WinUI's theme resources.
//!
//! WinUI does have a badge, `InfoBadge`, but it shows only a number (no `99+`) or an
//! icon, and naui's projection does not include it. The sizes of a badge here are its
//! own. Its text color, `TextOnAccentFillColorPrimary`, is not used on the
//! `SystemFillColor` brushes: in high contrast both are the window's text color.
//! `SolidBackgroundFillColorBase` is light in the light theme, dark in the dark one,
//! and the window's own color in high contrast, so it can be read in all three.
//!
//! A `{ThemeResource}` follows the theme by itself but cannot be written on an
//! element from code, so a change of shape or tone loads the element again from XAML.
//! The host stretches what it holds; the `Border`'s own alignment keeps it at its
//! size, and mirrors in right-to-left windows.

use std::cell::RefCell;

use naui::{Error, NativeHost, Result, Sizing};
use naui_winui3::Microsoft::UI::Xaml::Automation::AutomationProperties;
use naui_winui3::Microsoft::UI::Xaml::Controls::{Border, TextBlock};
use naui_winui3::Microsoft::UI::Xaml::Markup::XamlReader;
use naui_winui3::Microsoft::UI::Xaml::Media::SolidColorBrush;
use naui_winui3::Microsoft::UI::Xaml::{DependencyObject, FrameworkElement, UIElement};
use windows_core::{Interface, HSTRING};

use crate::{Look, Shape, Tone};

/// The brush of a badge, and of the tint under a tag in the accent color.
fn solid(tone: Tone) -> &'static str {
    match tone {
        Tone::Neutral => "SystemFillColorSolidNeutralBrush",
        Tone::Accent => "SystemFillColorAttentionBrush",
        Tone::Success => "SystemFillColorSuccessBrush",
        Tone::Warning => "SystemFillColorCautionBrush",
        Tone::Danger => "SystemFillColorCriticalBrush",
    }
}

/// The background brush of a tag and its opacity: the ones `InfoBar` uses. The one
/// for the accent color is gray, so the accent itself is laid on thinly.
fn tint(tone: Tone) -> (&'static str, &'static str) {
    match tone {
        Tone::Neutral => ("SystemFillColorNeutralBackgroundBrush", "1"),
        Tone::Accent => (solid(Tone::Accent), "0.15"),
        Tone::Success => ("SystemFillColorSuccessBackgroundBrush", "1"),
        Tone::Warning => ("SystemFillColorCautionBackgroundBrush", "1"),
        Tone::Danger => ("SystemFillColorCriticalBackgroundBrush", "1"),
    }
}

const XMLNS: &str = "http://schemas.microsoft.com/winfx/2006/xaml/presentation";

fn xaml(shape: Shape, tone: Tone) -> String {
    match shape {
        Shape::Tag => {
            let (brush, opacity) = tint(tone);
            format!(
                r#"<Border xmlns="{XMLNS}" HorizontalAlignment="Left" VerticalAlignment="Center"
    BorderBrush="{{ThemeResource CardStrokeColorDefaultBrush}}" BorderThickness="1"
    CornerRadius="{{ThemeResource ControlCornerRadius}}">
    <Grid>
        <Border Background="{{ThemeResource {brush}}}" Opacity="{opacity}"
            CornerRadius="{{ThemeResource ControlCornerRadius}}"/>
        <TextBlock Margin="7,1,7,2" FontSize="12"
            Foreground="{{ThemeResource TextFillColorPrimaryBrush}}"
            TextWrapping="NoWrap" TextTrimming="CharacterEllipsis"/>
    </Grid>
</Border>"#
            )
        }
        Shape::Badge => format!(
            r#"<Border xmlns="{XMLNS}" HorizontalAlignment="Left" VerticalAlignment="Center"
    Background="{{ThemeResource {brush}}}" CornerRadius="8" Height="16" MinWidth="16">
    <TextBlock Margin="4,0,4,2" FontSize="11"
        HorizontalAlignment="Center" VerticalAlignment="Center"
        Foreground="{{ThemeResource SolidBackgroundFillColorBaseBrush}}"
        TextWrapping="NoWrap"/>
</Border>"#,
            brush = solid(tone)
        ),
        Shape::Dot => format!(
            r#"<Border xmlns="{XMLNS}" HorizontalAlignment="Left" VerticalAlignment="Center"
    Background="{{ThemeResource {brush}}}" CornerRadius="4" Width="8" Height="8"/>"#,
            brush = solid(tone)
        ),
    }
}

/// The elements loaded for one shape and tone.
struct Mark {
    shape: Shape,
    tone: Tone,
    native: Border,
    /// The element whose background is the color.
    fill: Border,
    /// The text. None in a dot.
    text: Option<TextBlock>,
}

impl Mark {
    fn load(shape: Shape, tone: Tone) -> windows_core::Result<Mark> {
        let native: Border = XamlReader::Load(&HSTRING::from(xaml(shape, tone)))?.cast()?;
        let (fill, text) = match shape {
            Shape::Tag => {
                let children = native
                    .Child()?
                    .cast::<naui_winui3::Microsoft::UI::Xaml::Controls::Grid>()?
                    .Children()?;
                (children.GetAt(0)?.cast()?, Some(children.GetAt(1)?.cast()?))
            }
            Shape::Badge => (native.clone(), Some(native.Child()?.cast()?)),
            Shape::Dot => (native.clone(), None),
        };
        Ok(Mark {
            shape,
            tone,
            native,
            fill,
            text,
        })
    }

    fn show(&self, host: &NativeHost, look: &Look) {
        let Some(text) = &self.text else {
            // 点には文字の要素が無いので、名前は入れ物に付ける。
            host.set_accessible_label(look.label.as_deref());
            return;
        };
        let _ = text.SetText(&HSTRING::from(look.text.as_str()));
        let name = HSTRING::from(look.label.as_deref().unwrap_or(""));
        if let Ok(object) = text.cast::<DependencyObject>() {
            // 空の名前は「付いていない」と同じで、文字がそのまま読まれる。
            let _ = AutomationProperties::SetName(&object, &name);
        }
    }
}

pub(crate) struct Platform {
    mark: RefCell<Mark>,
    label: RefCell<Option<String>>,
}

impl Platform {
    pub(crate) fn new(host: &NativeHost, look: &Look) -> Result<Platform> {
        let mark = Mark::load(look.shape, look.tone)
            .map_err(|error| Error::new("make a tag or a badge", error.to_string()))?;
        mark.show(host, look);
        place(host, &mark);
        Ok(Platform {
            mark: RefCell::new(mark),
            label: RefCell::new(look.label.clone()),
        })
    }

    pub(crate) fn show(&self, host: &NativeHost, look: &Look) {
        let (shape, tone) = {
            let mark = self.mark.borrow();
            (mark.shape, mark.tone)
        };
        if (shape, tone) != (look.shape, look.tone) {
            match Mark::load(look.shape, look.tone) {
                Ok(mark) => {
                    if shape == Shape::Dot && look.shape != Shape::Dot {
                        host.set_accessible_label(None);
                    }
                    place(host, &mark);
                    *self.mark.borrow_mut() = mark;
                }
                Err(error) => eprintln!("naui-extras: failed to load the element: {error}"),
            }
        }
        self.mark.borrow().show(host, look);
        *self.label.borrow_mut() = look.label.clone();
    }

    pub(crate) fn sized(&self, _sizing: Sizing) {}

    pub(crate) fn mark_size(&self) -> (f64, f64) {
        self.mark
            .borrow()
            .native
            .cast::<FrameworkElement>()
            .map_or((0.0, 0.0), |element| {
                (
                    element.ActualWidth().unwrap_or(0.0),
                    element.ActualHeight().unwrap_or(0.0),
                )
            })
    }

    pub(crate) fn shown_text(&self) -> String {
        self.mark
            .borrow()
            .text
            .as_ref()
            .and_then(|text| text.Text().ok())
            .map(|text| text.to_string())
            .unwrap_or_default()
    }

    pub(crate) fn is_cut_off(&self) -> bool {
        self.mark
            .borrow()
            .text
            .as_ref()
            .and_then(|text| text.IsTextTrimmed().ok())
            .unwrap_or(false)
    }

    /// The background's color, as the theme has resolved it.
    pub(crate) fn paint(&self) -> String {
        let mark = self.mark.borrow();
        mark.fill
            .Background()
            .and_then(|brush| brush.cast::<SolidColorBrush>())
            .and_then(|brush| brush.Color())
            .map(|color| format!("{color:?}"))
            .unwrap_or_default()
    }

    pub(crate) fn described_as(&self) -> Option<String> {
        self.label.borrow().clone()
    }
}

fn place(host: &NativeHost, mark: &Mark) {
    if let Ok(element) = mark.native.cast::<UIElement>() {
        host.backend().set_hosted_element(Some(&element));
    }
}
