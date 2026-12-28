//! Tags and badges in a real window on every platform: their size, what a change of
//! text, count or tone does to it, and what assistive technology is told.
//!
//! ```sh
//! cargo test -p naui-extras --test ui                                  # macOS, Linux, Windows
//! cargo test -p naui-extras --test ui --target aarch64-apple-ios-sim   # iOS, in the simulator
//! cargo test -p naui-extras --test ui --target wasm32-unknown-unknown  # the Web, in a browser
//! ```

use naui::{
    testing, Align, AsWidget, GridCell, Length, Orientation, Result, Sizing, Stack, Theme, Ui,
    Window,
};
use naui_extras::{Badge, Tag, Tone};

naui::test_cases!(
    marks_fit_their_text,
    room_does_not_stretch_a_mark,
    a_narrow_parent_cuts_a_tag_off,
    a_change_is_measured_again,
    a_badge_turns_into_a_dot_and_back,
    every_tone_is_painted_differently,
    the_paint_follows_the_theme,
    a_label_replaces_the_text_for_assistive_technology,
    clones_share_the_widget,
    a_larger_text_size_keeps_a_badge_whole,
    text_on_a_badge_stands_out,
);

fn shown(ui: &Ui) -> Result<(Window, Stack)> {
    let window = ui.window("naui-extras", 480.0, 360.0)?;
    let column = ui.stack(Orientation::Vertical)?;
    column.set_spacing(8.0);
    column.set_sizing(Sizing::fill());
    window.set_child(&column);
    window.show();
    Ok((window, column))
}

/// Within a pixel, for rounding.
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1.0
}

/// Whether the host is laid out as large as the colored part.
fn fits(host: (f64, f64), mark: (f64, f64)) -> bool {
    mark.0 > 0.0 && near(host.0, mark.0) && near(host.1, mark.1)
}

/// The host is as large as the colored part, a longer text is wider, and a badge of
/// one digit is round.
async fn marks_fit_their_text(ui: Ui) -> Result<()> {
    let (window, column) = shown(&ui)?;
    let row = ui.stack(Orientation::Horizontal)?;
    row.set_align(Align::Center);
    let short = Tag::new(&ui, "a")?;
    let long = Tag::new(&ui, "a longer tag")?;
    let one = Badge::new(&ui, 1)?;
    let many = Badge::new(&ui, 1000)?;
    let dot = Badge::dot(&ui)?;
    row.append(&short);
    row.append(&long);
    row.append(&one);
    row.append(&many);
    row.append(&dot);
    column.append(&row);

    let marks = || {
        [
            (short.host().size(), short.__mark_size()),
            (long.host().size(), long.__mark_size()),
            (one.host().size(), one.__mark_size()),
            (many.host().size(), many.__mark_size()),
            (dot.host().size(), dot.__mark_size()),
        ]
    };
    let waited = testing::wait_until(&ui, || {
        marks().into_iter().all(|(host, mark)| fits(host, mark))
    })
    .await;
    assert!(waited.is_ok(), "(host, mark): {:?}", marks());

    // 大きさが合っていても、文字が切れていることがある。
    for (name, cut_off) in [
        ("short", short.__is_cut_off()),
        ("long", long.__is_cut_off()),
        ("one", one.__is_cut_off()),
        ("many", many.__is_cut_off()),
    ] {
        assert!(!cut_off, "{name} shows its whole text");
    }
    assert!(long.__mark_size().0 > short.__mark_size().0 + 10.0);
    let round = one.__mark_size();
    assert!(near(round.0, round.1), "one digit is round: {round:?}");
    assert!(many.__mark_size().0 > round.0 + 5.0);
    assert_eq!(many.__shown_text(), "99+");
    let dot = dot.__mark_size();
    assert!(near(dot.0, dot.1) && dot.1 < round.1, "a dot: {dot:?}");
    window.close();
    Ok(())
}

/// A parent that gives more room than a mark needs does not stretch the colored part.
async fn room_does_not_stretch_a_mark(ui: Ui) -> Result<()> {
    let (window, column) = shown(&ui)?;
    let natural = Tag::new(&ui, "tag")?;
    let filling = Tag::new(&ui, "tag")?;
    filling.set_sizing(Sizing::fill_width().height(Length::Fixed(60.0)));
    let badge = Badge::new(&ui, 7)?;
    badge.set_sizing(Sizing::fixed(120.0, 60.0));
    column.append(&natural);
    column.append(&filling);
    column.append(&badge);

    // 交差軸いっぱいに伸ばす Stack と、広いセル。
    let stretched = ui.stack(Orientation::Vertical)?;
    stretched.set_align(Align::Fill);
    stretched.set_sizing(Sizing::fill_width());
    let in_stack = Tag::new(&ui, "tag")?;
    stretched.append(&in_stack);
    column.append(&stretched);
    let grid = ui.grid()?;
    let in_grid = Tag::new(&ui, "tag")?;
    grid.attach(
        &ui.label("a much wider cell above the tag")?,
        GridCell::new(0, 0),
    );
    grid.attach(&in_grid, GridCell::new(0, 1));
    column.append(&grid);

    let state = || {
        (
            (natural.host().size(), natural.__mark_size()),
            (filling.host().size(), filling.__mark_size()),
            (badge.host().size(), badge.__mark_size()),
            in_stack.__mark_size(),
            in_grid.__mark_size(),
        )
    };
    let waited = testing::wait_until(&ui, || {
        let (natural, filling, badge, in_stack, in_grid) = state();
        let same = |mark: (f64, f64)| near(mark.0, natural.1 .0) && near(mark.1, natural.1 .1);
        fits(natural.0, natural.1)
            && filling.0 .0 > 300.0
            && near(filling.0 .1, 60.0)
            && same(filling.1)
            && near(badge.0 .0, 120.0)
            && badge.1 .0 > 0.0
            && near(badge.1 .0, badge.1 .1)
            && badge.1 .1 < 40.0
            && same(in_stack)
            && same(in_grid)
    })
    .await;
    assert!(waited.is_ok(), "{:?}", state());
    window.close();
    Ok(())
}

/// A tag in less room than its text needs stays inside it.
async fn a_narrow_parent_cuts_a_tag_off(ui: Ui) -> Result<()> {
    let (window, column) = shown(&ui)?;
    let tag = Tag::new(&ui, "a tag much longer than the room it is given")?;
    tag.set_sizing(Sizing::new().width(Length::Fixed(80.0)));
    column.append(&tag);
    let waited = testing::wait_until(&ui, || {
        let (host, mark) = (tag.host().size(), tag.__mark_size());
        near(host.0, 80.0) && mark.0 > 40.0 && mark.0 <= 81.0 && tag.__is_cut_off()
    })
    .await;
    assert!(
        waited.is_ok(),
        "{:?} in {:?}",
        tag.__mark_size(),
        tag.host().size()
    );
    window.close();
    Ok(())
}

/// A new text or count is measured again, and what comes after it moves.
async fn a_change_is_measured_again(ui: Ui) -> Result<()> {
    let (window, column) = shown(&ui)?;
    let row = ui.stack(Orientation::Horizontal)?;
    let tag = Tag::new(&ui, "a")?;
    let badge = Badge::new(&ui, 1)?;
    row.append(&tag);
    row.append(&badge);
    let grid = ui.grid()?;
    let in_grid = Tag::new(&ui, "a")?;
    grid.attach(&in_grid, GridCell::new(0, 0));
    grid.attach(&ui.label("after")?, GridCell::new(1, 0));
    column.append(&row);
    column.append(&grid);
    let all_fit = || {
        fits(tag.host().size(), tag.__mark_size())
            && fits(badge.host().size(), badge.__mark_size())
            && fits(in_grid.host().size(), in_grid.__mark_size())
    };
    testing::wait_until(&ui, all_fit).await?;
    let before = (tag.__mark_size().0, badge.__mark_size().0);

    tag.set_text("changed to something longer");
    in_grid.set_text("changed to something longer");
    // 2 桁は、数字の細い字体だと 1 桁の円とほとんど同じ幅に収まる。
    badge.set_count(Some(120));
    assert_eq!(tag.text(), "changed to something longer");
    assert_eq!(tag.__shown_text(), tag.text());
    assert_eq!(badge.__shown_text(), "99+");
    let waited = testing::wait_until(&ui, || {
        all_fit()
            && tag.__mark_size().0 > before.0 + 40.0
            && in_grid.__mark_size().0 > before.0 + 40.0
            && badge.__mark_size().0 > before.1 + 2.0
            && !(tag.__is_cut_off() || in_grid.__is_cut_off() || badge.__is_cut_off())
    })
    .await;
    assert!(
        waited.is_ok(),
        "from {before:?} to {:?}, {:?} and {:?}",
        (tag.host().size(), tag.__mark_size()),
        (in_grid.host().size(), in_grid.__mark_size()),
        (badge.host().size(), badge.__mark_size()),
    );

    tag.set_text("a");
    let waited = testing::wait_until(&ui, || all_fit() && near(tag.__mark_size().0, before.0));
    assert!(waited.await.is_ok(), "back to {:?}", tag.__mark_size());
    window.close();
    Ok(())
}

/// The size follows the shape, and the largest count shown can be raised.
async fn a_badge_turns_into_a_dot_and_back(ui: Ui) -> Result<()> {
    let (window, column) = shown(&ui)?;
    let badge = Badge::new(&ui, 5)?;
    column.append(&badge);
    let fitted = || fits(badge.host().size(), badge.__mark_size());
    testing::wait_until(&ui, fitted).await?;
    let counted = badge.__mark_size();

    badge.set_count(None);
    assert_eq!(badge.count(), None);
    assert_eq!(badge.__shown_text(), "");
    testing::wait_until(&ui, || fitted() && badge.__mark_size().1 < counted.1).await?;

    badge.set_count(Some(120));
    assert_eq!(badge.__shown_text(), "99+");
    badge.set_max(999);
    assert_eq!(badge.count(), Some(120));
    assert_eq!(badge.__shown_text(), "120");
    testing::wait_until(&ui, || fitted() && near(badge.__mark_size().1, counted.1)).await?;
    window.close();
    Ok(())
}

/// Each tone has a color of its own in all three shapes.
async fn every_tone_is_painted_differently(ui: Ui) -> Result<()> {
    let (window, column) = shown(&ui)?;
    let tag = Tag::new(&ui, "tone")?;
    let badge = Badge::new(&ui, 1)?;
    let dot = Badge::dot(&ui)?;
    assert_eq!(tag.tone(), Tone::Neutral);
    assert_eq!(badge.tone(), Tone::Accent);
    column.append(&tag);
    column.append(&badge);
    column.append(&dot);
    testing::wait_until(&ui, || badge.__mark_size().0 > 0.0).await?;

    let mut seen: [Vec<String>; 3] = Default::default();
    for &tone in Tone::ALL {
        tag.set_tone(tone);
        badge.set_tone(tone);
        dot.set_tone(tone);
        assert_eq!((tag.tone(), badge.tone()), (tone, tone));
        testing::settle(&ui).await;
        for (seen, paint) in seen
            .iter_mut()
            .zip([tag.__paint(), badge.__paint(), dot.__paint()])
        {
            assert!(!paint.is_empty(), "{tone:?} is painted");
            assert!(
                !seen.contains(&paint),
                "{tone:?} looks like another: {paint}"
            );
            seen.push(paint);
        }
    }
    // GTK からは背景の色を読めないので、CSS がそのまま読めたことを見る。
    #[cfg(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    assert_eq!(naui_extras::__css_errors(), 0);
    // 色を替えても、文字はそのまま。
    assert_eq!(tag.__shown_text(), "tone");
    assert_eq!(badge.__shown_text(), "1");
    window.close();
    Ok(())
}

/// The colors change with the appearance while the widget is shown.
async fn the_paint_follows_the_theme(ui: Ui) -> Result<()> {
    let (window, column) = shown(&ui)?;
    // iOS の systemGray は明暗で同じ色、GTK から読める文字の色は Success で同じなので、
    // 両方を見る。
    let gray = Badge::new(&ui, 1)?;
    gray.set_tone(Tone::Neutral);
    let green = Badge::new(&ui, 1)?;
    green.set_tone(Tone::Success);
    column.append(&gray);
    column.append(&green);
    let paint = || format!("{} / {}", gray.__paint(), green.__paint());
    ui.set_theme(Theme::Light)?;
    testing::settle(&ui).await;
    let light = paint();
    ui.set_theme(Theme::Dark)?;
    let waited = testing::wait_until(&ui, || paint() != light).await;
    let dark = paint();
    ui.set_theme(Theme::System)?;
    assert!(waited.is_ok(), "still {dark} in the dark appearance");
    window.close();
    Ok(())
}

/// The description is told instead of the text until it is taken away.
async fn a_label_replaces_the_text_for_assistive_technology(ui: Ui) -> Result<()> {
    let badge = Badge::new(&ui, 3)?;
    assert_eq!(badge.__described_as(), None, "the number itself is read");
    badge.set_label(Some("3 unread messages"));
    assert_eq!(badge.__described_as().as_deref(), Some("3 unread messages"));
    // 件数や形を替えても、付けた説明は残る。
    badge.set_count(None);
    assert_eq!(badge.__described_as().as_deref(), Some("3 unread messages"));
    // どのウィジェットにもある方のメソッドも、同じところへ届く。
    AsWidget::set_accessible_label(&badge, Some("New"));
    assert_eq!(badge.__described_as().as_deref(), Some("New"));
    badge.set_label(None);
    assert_eq!(badge.__described_as(), None);
    // GTK では、説明が無いあいだも文字が名前として伝わることを見る。
    #[cfg(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    {
        let tag = Tag::new(&ui, "Draft")?;
        assert!(tag.__is_named("Draft"));
        tag.set_label(Some("Not sent yet"));
        assert!(tag.__is_named("Not sent yet"));
        tag.set_label(None);
        assert!(tag.__is_named("Draft"), "back to the text");
        badge.set_count(Some(3));
        assert!(badge.__is_named("3"));
        badge.set_count(Some(4));
        assert!(badge.__is_named("4"));
    }
    Ok(())
}

/// A clone changes the widget it was made from.
async fn clones_share_the_widget(ui: Ui) -> Result<()> {
    let badge = Badge::new(&ui, 1)?;
    let clone = badge.clone();
    clone.set_count(Some(8));
    clone.set_tone(Tone::Danger);
    assert_eq!(badge.count(), Some(8));
    assert_eq!(badge.tone(), Tone::Danger);
    assert_eq!(badge.__shown_text(), "8");
    let tag = Tag::new(&ui, "one\ntwo")?;
    assert_eq!(tag.text(), "one two");
    let clone = tag.clone();
    clone.set_text("three");
    assert_eq!(tag.text(), "three");
    clone.set_visible(false);
    assert!(!tag.is_visible());
    Ok(())
}

/// The text size set in Windows makes a badge higher: its text is not cut off, and it
/// stays as wide as it is high.
async fn a_larger_text_size_keeps_a_badge_whole(ui: Ui) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        let (window, column) = shown(&ui)?;
        let badge = Badge::new(&ui, 1)?;
        column.append(&badge);
        let fitted = || fits(badge.host().size(), badge.__mark_size());
        testing::wait_until(&ui, fitted).await?;
        let before = badge.__mark_size();

        // OS の設定は変えられないので、同じだけ大きい文字にする。
        let text = windows_badge::text(&badge);
        text.SetFontSize(text.FontSize().unwrap() * 2.0).unwrap();
        let waited = testing::wait_until(&ui, || {
            let mark = badge.__mark_size();
            fitted()
                && mark.1 > before.1 * 1.5
                && mark.1 + 0.5 >= text.ActualHeight().unwrap()
                && near(mark.0, mark.1)
        })
        .await;
        assert!(
            waited.is_ok(),
            "from {before:?} to {:?} around {:?}",
            badge.__mark_size(),
            text.ActualHeight(),
        );
        window.close();
    }
    let _ = ui;
    Ok(())
}

/// The small text of a badge has WCAG's contrast for text (4.5) in both appearances.
/// The accent color is the user's own, so it is left out.
async fn text_on_a_badge_stands_out(ui: Ui) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        let (window, column) = shown(&ui)?;
        let badge = Badge::new(&ui, 1)?;
        column.append(&badge);
        for (theme, behind) in [(Theme::Light, 0xF3), (Theme::Dark, 0x20)] {
            ui.set_theme(theme)?;
            for &tone in Tone::ALL.iter().filter(|&&tone| tone != Tone::Accent) {
                badge.set_tone(tone);
                testing::settle(&ui).await;
                let contrast = windows_badge::contrast(&badge, behind);
                assert!(contrast >= 4.5, "{contrast:.2} for {tone:?} in {theme:?}");
            }
        }
        ui.set_theme(Theme::System)?;
        window.close();
    }
    let _ = ui;
    Ok(())
}

/// What a badge is made of on Windows.
#[cfg(target_os = "windows")]
mod windows_badge {
    use naui_extras::Badge;
    use naui_winui3::Microsoft::UI::Xaml::Controls::{Border, TextBlock};
    use naui_winui3::Microsoft::UI::Xaml::Media::{Brush, SolidColorBrush};
    use windows_core::Interface;

    fn border(badge: &Badge) -> Border {
        let element = badge.host().backend().hosted_element();
        element.expect("a hosted element").cast().unwrap()
    }

    pub fn text(badge: &Badge) -> TextBlock {
        border(badge).Child().unwrap().cast().unwrap()
    }

    /// The contrast of the text on the badge, over a gray window background.
    pub fn contrast(badge: &Badge, behind: u8) -> f64 {
        let fill = over(border(badge).Background().unwrap(), [behind.into(); 3]);
        let text = over(text(badge).Foreground().unwrap(), fill);
        let (a, b) = (luminance(fill), luminance(text));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn over(brush: Brush, below: [f64; 3]) -> [f64; 3] {
        let color = brush.cast::<SolidColorBrush>().unwrap().Color().unwrap();
        let alpha = f64::from(color.A) / 255.0;
        let color = [color.R, color.G, color.B];
        std::array::from_fn(|i| f64::from(color[i]) * alpha + below[i] * (1.0 - alpha))
    }

    fn luminance(color: [f64; 3]) -> f64 {
        let [red, green, blue] = color.map(|channel| {
            let channel = channel / 255.0;
            if channel <= 0.040_45 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * red + 0.7152 * green + 0.0722 * blue
    }
}
