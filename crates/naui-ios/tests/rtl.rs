//! Checks of a right-to-left layout against real UIKit controls.
//!
//! UIKit decides the app's layout direction once, when the app starts, so these run
//! in a process of their own that fixes the direction before that, the way `run`
//! does for `Settings::layout_direction(LayoutDirection::Rtl)`.
//!
//! ```sh
//! cargo test --target aarch64-apple-ios-sim -p naui-ios --test rtl
//! ```

#[cfg(not(target_os = "ios"))]
fn main() {}

#[cfg(target_os = "ios")]
fn main() {
    ios::main();
}

#[cfg(target_os = "ios")]
mod ios {
    use std::io::Write;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    use naui_core::{LayoutDirection, Result, ToolbarIcon};
    use naui_ios::{Ui, Widget};
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGImageAlphaInfo};
    use objc2_foundation::NSString;
    use objc2_ui_kit::{
        UIApplication, UIButton, UIImage, UIImageView, UIUserInterfaceLayoutDirection,
    };

    /// One test case.
    type Case = (&'static str, fn(&Ui) -> Result<()>);

    const CASES: &[Case] = &[
        ("app_runs_right_to_left", app_runs_right_to_left),
        (
            "directional_icons_are_mirrored",
            directional_icons_are_mirrored,
        ),
    ];

    pub fn main() {
        // UIApplicationMain の前に、run と同じ手順で方向を置く。
        naui_ios::apply_layout_direction(Some(LayoutDirection::Rtl));
        naui_core::set_app_layout_direction(Some(LayoutDirection::Rtl));

        let filters: Vec<String> = std::env::args()
            .skip(1)
            .filter(|argument| !argument.starts_with('-'))
            .collect();
        let selected: Vec<Case> = CASES
            .iter()
            .filter(|(name, _)| filters.is_empty() || filters.iter().any(|f| name.contains(f)))
            .copied()
            .collect();
        println!("\nrunning {} tests", selected.len());
        let total = CASES.len();
        naui_ios::run_until_done_for_test(move |ui| {
            let ui = ui.clone();
            async move {
                let mut failed = 0;
                let count = selected.len();
                for (name, case) in selected {
                    print!("test {name} ... ");
                    let _ = std::io::stdout().flush();
                    let outcome = catch_unwind(AssertUnwindSafe(|| case(&ui)))
                        .is_ok_and(|result| result.is_ok());
                    println!("{}", if outcome { "ok" } else { "FAILED" });
                    failed += usize::from(!outcome);
                }
                println!(
                    "\ntest result: {}. {} passed; {failed} failed; 0 ignored; 0 measured; {} filtered out\n",
                    if failed == 0 { "ok" } else { "FAILED" },
                    count - failed,
                    total - count,
                );
                std::process::exit(i32::from(failed > 0));
            }
        })
        .expect("テスト用の起動");
    }

    fn app_runs_right_to_left(ui: &Ui) -> Result<()> {
        assert_eq!(ui.layout_direction(), LayoutDirection::Rtl);
        let mtm = MainThreadMarker::new().unwrap();
        assert_eq!(
            UIApplication::sharedApplication(mtm).userInterfaceLayoutDirection(),
            UIUserInterfaceLayoutDirection::RightToLeft
        );
        Ok(())
    }

    /// Icons that point along the reading direction are drawn mirrored. `Reply` and
    /// `Sidebar` used symbols named after a physical side (`arrowshape.turn.up.left`,
    /// `sidebar.left`), which SF Symbols keeps as they are in a right-to-left app, so
    /// they still pointed left and showed the sidebar on the left.
    ///
    /// UIKit picks the right-to-left shape of a symbol when it makes the image
    /// (`flipsForRightToLeftLayoutDirection` stays false for every symbol), so the
    /// button's image is drawn and compared with the fixed `left` and `right`
    /// symbols of the same shape: it has to be nearer to the `right` one.
    fn directional_icons_are_mirrored(ui: &Ui) -> Result<()> {
        let mtm = MainThreadMarker::new().unwrap();
        for (icon, left, right) in [
            (ToolbarIcon::Back, "chevron.left", "chevron.right"),
            (ToolbarIcon::Undo, "arrow.uturn.left", "arrow.uturn.right"),
            (
                ToolbarIcon::Reply,
                "arrowshape.turn.up.left",
                "arrowshape.turn.up.right",
            ),
            (ToolbarIcon::Sidebar, "sidebar.left", "sidebar.right"),
        ] {
            let button = ui.button("")?;
            button.set_icon(Some(icon));
            let view = button.native_view();
            let image = view
                .downcast_ref::<UIButton>()
                .expect("ボタンは UIButton")
                .configuration()
                .and_then(|configuration| configuration.image())
                .unwrap_or_else(|| panic!("{icon:?} の画像"));
            let drawn = ink_by_column(mtm, &image);
            let symbol = |name: &str| {
                let image = UIImage::systemImageNamed(&NSString::from_str(name))
                    .unwrap_or_else(|| panic!("{name} がある"));
                ink_by_column(mtm, &image)
            };
            let (to_left, to_right) = (
                distance(&drawn, &symbol(left)),
                distance(&drawn, &symbol(right)),
            );
            assert!(
                to_right < to_left,
                "{icon:?} は {right} の向きに描かれること: {right} との差 {to_right:.1} / {left} との差 {to_left:.1}"
            );
        }
        Ok(())
    }

    /// The side of the square `image` is drawn in, in pixels.
    const SIDE: usize = 40;

    /// How much ink each column of `image` gets, drawn at 40 × 40 in a
    /// `UIImageView` of the right-to-left app.
    fn ink_by_column(mtm: MainThreadMarker, image: &UIImage) -> Vec<f64> {
        let frame = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(SIDE as f64, SIDE as f64),
        );
        let view = UIImageView::initWithFrame(UIImageView::alloc(mtm), frame);
        view.setContentMode(objc2_ui_kit::UIViewContentMode::ScaleAspectFit);
        view.setImage(Some(image));

        let mut pixels = vec![0u8; SIDE * SIDE * 4];
        let space = CGColorSpace::new_device_rgb();
        // SAFETY: pixels は幅 × 高さ × 4 バイトあり、文脈より長く生きる。
        let context = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                SIDE,
                SIDE,
                8,
                SIDE * 4,
                space.as_deref(),
                CGImageAlphaInfo::PremultipliedLast.0,
            )
        }
        .expect("画素の入れ物");
        view.layer().renderInContext(&context);
        drop(context);

        (0..SIDE)
            .map(|x| {
                (0..SIDE)
                    .map(|y| f64::from(pixels[(y * SIDE + x) * 4 + 3]) / 255.0)
                    .sum()
            })
            .collect()
    }

    fn distance(a: &[f64], b: &[f64]) -> f64 {
        a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum()
    }
}
