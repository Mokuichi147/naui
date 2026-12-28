//! Windows: a `TextBlock` in a `Border`, colored with WinUI's theme resources.
//!
//! WinUI does have a badge, `InfoBadge`, but it shows only a number (no `99+`) or an
//! icon, and naui's projection does not include it. The sizes of a badge here are its
//! own, and so is its pair of colors for the accent color. `InfoBadge`'s text color
//! does not go on the other brushes: in high contrast both are the window's text color.
//! There `SolidBackgroundFillColorBase` is used, which is light in the light theme, dark
//! in the dark one, and the window's own color in high contrast, so it can be read in all
//! three.
//!
//! In high contrast XAML puts text on a backplate of the window's color and drops
//! opacities, which leaves a black box in a white badge. The pairs of colors here are
//! chosen for high contrast already, so `HighContrastAdjustment` turns that off.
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
use naui_winui3::Microsoft::UI::Xaml::{
    CornerRadius, DependencyObject, FrameworkElement, SizeChangedEventHandler, UIElement,
};
use windows_core::{Interface, HSTRING};

use crate::{Look, Shape, Tone};

/// The brushes of a badge: its background and its text.
///
/// `SystemFillColorSolidNeutral` and `SystemFillColorAttention` (the accent color as it
/// is) are too light for small text in the light theme.
fn solid(tone: Tone) -> (&'static str, &'static str) {
    const TEXT: &str = "SolidBackgroundFillColorBaseBrush";
    match tone {
        Tone::Neutral => ("TextFillColorSecondaryBrush", TEXT),
        Tone::Accent => ("InfoBadgeBackground", "InfoBadgeForeground"),
        Tone::Success => ("SystemFillColorSuccessBrush", TEXT),
        Tone::Warning => ("SystemFillColorCautionBrush", TEXT),
        Tone::Danger => ("SystemFillColorCriticalBrush", TEXT),
    }
}

/// The background brush of a tag and its opacity: the ones `InfoBar` uses. The one
/// for the accent color is gray, so the accent itself is laid on it thinly.
fn tint(tone: Tone) -> (&'static str, &'static str) {
    match tone {
        Tone::Neutral => ("SystemFillColorNeutralBackgroundBrush", "1"),
        Tone::Accent => ("SystemFillColorAttentionBrush", "0.15"),
        Tone::Success => ("SystemFillColorSuccessBackgroundBrush", "1"),
        Tone::Warning => ("SystemFillColorCautionBackgroundBrush", "1"),
        Tone::Danger => ("SystemFillColorCriticalBackgroundBrush", "1"),
    }
}

const XMLNS: &str = "http://schemas.microsoft.com/winfx/2006/xaml/presentation";

/// The height of a badge at the ordinary text size, and its least width.
const BADGE: f64 = 16.0;

fn xaml(shape: Shape, tone: Tone) -> String {
    let (solid, on_solid) = solid(tone);
    match shape {
        Shape::Tag => {
            let (brush, opacity) = tint(tone);
            // 薄く重ねる色の下。ハイコントラストでは窓の色で塗りつぶされ、置いた場所の色に
            // よらず文字を読める。ほかの色は 1 枚で足りる。
            let under = match tone {
                Tone::Accent => {
                    r#"Background="{ThemeResource SystemFillColorAttentionBackgroundBrush}""#
                }
                _ => "",
            };
            format!(
                r#"<Border xmlns="{XMLNS}" HorizontalAlignment="Left" VerticalAlignment="Center"
    HighContrastAdjustment="None" {under}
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
        // 数字は行の中で少し下に寄っているので、1 だけ上げる。
        Shape::Badge => format!(
            r#"<Border xmlns="{XMLNS}" HorizontalAlignment="Left" VerticalAlignment="Center"
    HighContrastAdjustment="None" Background="{{ThemeResource {solid}}}"
    CornerRadius="{radius}" MinHeight="{BADGE}" MinWidth="{BADGE}">
    <TextBlock Margin="4,-1,4,1" FontSize="11"
        HorizontalAlignment="Center" VerticalAlignment="Center"
        Foreground="{{ThemeResource {on_solid}}}"
        TextWrapping="NoWrap"/>
</Border>"#,
            radius = BADGE / 2.0
        ),
        Shape::Dot => format!(
            r#"<Border xmlns="{XMLNS}" HorizontalAlignment="Left" VerticalAlignment="Center"
    HighContrastAdjustment="None" Background="{{ThemeResource {solid}}}"
    CornerRadius="4" Width="8" Height="8"/>"#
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
            Shape::Badge => {
                keep_round(&native)?;
                (native.clone(), Some(native.Child()?.cast()?))
            }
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

    fn show(&self, look: &Look) {
        let named = match &self.text {
            Some(text) => {
                let _ = text.SetText(&HSTRING::from(look.text.as_str()));
                text.cast::<DependencyObject>()
            }
            // 点には文字の要素が無いので、名前は色を塗った要素に付ける。
            None => self.native.cast(),
        };
        let name = HSTRING::from(look.label.as_deref().unwrap_or(""));
        if let Ok(object) = named {
            // 空の名前は「付いていない」と同じで、文字がそのまま読まれる。
            let _ = AutomationProperties::SetName(&object, &name);
        }
    }
}

/// Keeps a badge fully rounded and at least as wide as it is high when the text size
/// set in Windows makes its text, and so the badge, higher.
fn keep_round(badge: &Border) -> windows_core::Result<()> {
    let element: FrameworkElement = badge.cast()?;
    element.SizeChanged(&SizeChangedEventHandler::new(|sender, args| {
        let (Some(sender), Some(args)) = (sender.as_ref(), args.as_ref()) else {
            return Ok(());
        };
        let height = f64::from(args.NewSize()?.Height);
        let element: FrameworkElement = sender.cast()?;
        let least = height.max(BADGE);
        if element.MinWidth()? != least {
            element.SetMinWidth(least)?;
            let radius = least / 2.0;
            sender.cast::<Border>()?.SetCornerRadius(CornerRadius {
                TopLeft: radius,
                TopRight: radius,
                BottomRight: radius,
                BottomLeft: radius,
            })?;
        }
        Ok(())
    }))?;
    Ok(())
}

pub(crate) struct Platform {
    mark: RefCell<Mark>,
    label: RefCell<Option<String>>,
}

impl Platform {
    pub(crate) fn new(host: &NativeHost, look: &Look) -> Result<Platform> {
        let mark = Mark::load(look.shape, look.tone)
            .map_err(|error| Error::new("make a tag or a badge", error.to_string()))?;
        mark.show(look);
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
        // 一度名前を付けた点は、名前を空に戻しても支援技術に名前の無いグループとして
        // 残る。名前を外すときも作り直す。
        let unnamed = shape == Shape::Dot && look.label.is_none() && self.label.borrow().is_some();
        if (shape, tone) != (look.shape, look.tone) || unnamed {
            match Mark::load(look.shape, look.tone) {
                Ok(mark) => {
                    place(host, &mark);
                    *self.mark.borrow_mut() = mark;
                }
                Err(error) => eprintln!("naui-extras: failed to load the element: {error}"),
            }
        }
        self.mark.borrow().show(look);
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
