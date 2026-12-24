//! naui-ios の統合テスト。シミュレータの中で本物の UIKit コントロールを操作する。
//!
//! ```sh
//! cargo test --target aarch64-apple-ios-sim -p naui-ios
//! ```
//!
//! どの環境でも同じ約束 (通知の有無など) は `crates/naui/tests` が見る。ここでは
//! 自前の並べ方と、UIKit の部品へどう写したかを測る。

#[cfg(not(target_os = "ios"))]
fn main() {}

#[cfg(target_os = "ios")]
fn main() {
    ios::main();
}

#[cfg(target_os = "ios")]
mod ios {
    use std::cell::{Cell, RefCell};
    use std::future::Future;
    use std::io::Write;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::pin::Pin;
    use std::rc::Rc;
    use std::task::Poll;
    use std::time::Duration;

    use naui_core::{
        Align, Breakpoint, DragData, EventResponse, GridCell, Key, KeyEvent, Length, ListItem,
        MenuItem, MenuSpec, Modifiers, Orientation, Padding, Result, RowMove, SelectionMode,
        Shortcut, SidebarItem, SidebarSection, Sizing, TextColor, ToolbarIcon, ToolbarItem, Track,
        TreeItem,
        TreeMove, TreePosition,
    };
    use naui_ios::{TreeRow, Ui, Widget, Window};
    use objc2::{
        define_class, msg_send,
        rc::Retained,
        runtime::{AnyObject, NSObjectProtocol},
        DefinedClass as _, MainThreadMarker, MainThreadOnly, Message as _,
    };
    use objc2_core_foundation::CGPoint;
    use objc2_foundation::{NSArray, NSIndexPath, NSString};
    use objc2_ui_kit::{
        NSIndexPathUIKitAdditions as _, UIButton, UIColor, UIControlEvents, UIDragItem,
        UIDropOperation, UILabel, UITableView, UITableViewDropProposal, UIView,
    };

    type Case = (
        &'static str,
        fn(Ui) -> Pin<Box<dyn Future<Output = Result<()>>>>,
    );

    macro_rules! cases {
        ($($name:ident),* $(,)?) => {
            &[$((stringify!($name), |ui| Box::pin($name(ui)))),*]
        };
    }

    const CASES: &[Case] = cases![
        fill_shares_the_stack_by_what_is_left,
        auto_children_keep_their_size,
        align_moves_children_inside_the_padding,
        a_maximum_stops_fill,
        wrapped_labels_grow_the_column,
        breakpoint_turns_the_stack,
        hidden_children_take_no_space,
        a_moved_child_stays_with_its_new_parent,
        grid_tracks_split_by_weight,
        grid_spans_cover_their_tracks,
        flow_starts_a_new_line,
        scroll_is_as_tall_as_its_content,
        size_and_resize_are_reported,
        windows_stack_and_close,
        only_the_front_window_is_active,
        toolbar_goes_to_a_bar,
        menu_bar_checks_and_shortcuts,
        sidebar_selects_and_collapses,
        sidebar_follows_the_width,
        sidebar_items_have_a_detail_and_a_menu,
        keys_go_from_the_focus_outward,
        the_on_screen_keyboard_sends_keys,
        an_svg_is_drawn_by_webkit,
        focus_is_reported,
        toasts_stay_on_screen,
        dialogs_fit_their_content,
        a_row_shows_the_menu_opened_for_it,
        a_tree_builds_the_rows_on_screen,
        a_tree_builder_can_touch_the_tree,
        a_page_goes_onto_the_navigation_controller,
        text_colors_reach_headings_and_labels,
        rows_are_dropped_on_other_widgets,
        selected_rows_are_dragged_once,
        tree_items_move_with_their_state,
        tree_items_are_dragged_with_the_table,
    ];

    pub fn main() {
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
                    let mut future = case(ui.clone());
                    let outcome = std::future::poll_fn(|cx| {
                        match catch_unwind(AssertUnwindSafe(|| future.as_mut().poll(cx))) {
                            Ok(Poll::Pending) => Poll::Pending,
                            Ok(Poll::Ready(result)) => Poll::Ready(result.is_ok()),
                            Err(_) => Poll::Ready(false),
                        }
                    })
                    .await;
                    println!("{}", if outcome { "ok" } else { "FAILED" });
                    failed += usize::from(!outcome);
                    let shown = SHOWN.with(|shown| shown.take());
                    if !outcome {
                        // 落ちたテストは窓を残す。次の窓はその上に重なって出るので、
                        // 閉じないと関係のないテストまで落ちる。
                        for window in shown.iter().rev() {
                            window.close();
                        }
                        settle(&ui).await;
                    }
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

    // ---------------------------------------------------------------- 補助

    async fn settle(ui: &Ui) {
        ui.tasks().sleep(Duration::from_millis(150)).await;
    }

    async fn wait(ui: &Ui, what: &str, ready: impl FnMut() -> bool) {
        wait_tries(ui, what, 300, ready).await;
    }

    /// Like [`wait`], trying `tries` times, 10 ms apart.
    async fn wait_tries(ui: &Ui, what: &str, tries: u32, mut ready: impl FnMut() -> bool) {
        for _ in 0..tries {
            if ready() {
                return;
            }
            ui.tasks().sleep(Duration::from_millis(10)).await;
        }
        panic!("待っても成り立たない: {what}");
    }

    /// The frame of a widget: x, y, width, height.
    fn frame(widget: &dyn Widget) -> (f64, f64, f64, f64) {
        let frame = widget.native_view().frame();
        (
            frame.origin.x,
            frame.origin.y,
            frame.size.width,
            frame.size.height,
        )
    }

    #[track_caller]
    fn near(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() <= 1.0,
            "{actual} は {expected} から離れている"
        );
    }

    thread_local! {
        /// The windows [`show`] opened in the case running now.
        static SHOWN: RefCell<Vec<Window>> = const { RefCell::new(Vec::new()) };
    }

    /// Shows `root` in a 300 x 400 window, and waits for its layout.
    async fn show(ui: &Ui, root: &dyn Widget) -> Window {
        let window = ui.window("test", 300.0, 400.0).expect("窓");
        window.set_child(root);
        window.show();
        SHOWN.with(|shown| shown.borrow_mut().push(window.clone()));
        settle(ui).await;
        window
    }

    fn counter() -> (Rc<Cell<usize>>, impl FnMut() + 'static) {
        let count = Rc::new(Cell::new(0));
        let inner = count.clone();
        (count, move || inner.set(inner.get() + 1))
    }

    /// The colors of the texts `view` shows, by its `UILabel`s.
    fn text_colors(view: &UIView) -> Vec<(String, Retained<UIColor>)> {
        let mut found = Vec::new();
        if let Some(label) = view.downcast_ref::<UILabel>() {
            let text = label.text().map(|text| text.to_string());
            let color = label.textColor().expect("文字の色");
            found.push((text.unwrap_or_default(), color));
        }
        for child in view.subviews() {
            found.extend(text_colors(&child));
        }
        found
    }

    /// `set_color` of the headings and labels colors the text alone, stays when the text
    /// is written again, and gives way to the disabled look.
    async fn text_colors_reach_headings_and_labels(ui: Ui) -> Result<()> {
        let expander = ui.expander("Details")?;
        expander.set_child(&ui.label("Body")?);
        expander.set_expanded(true);
        let group = ui.group("Group")?;
        group.set_child(&ui.label("Inside")?);
        let checkbox = ui.checkbox("Check")?;
        let toggle = ui.toggle("Switch")?;
        let radio = ui.radio_group()?;
        radio.set_items(&["One", "Two"]);
        let root = ui.stack(Orientation::Vertical)?;
        let widgets: [&dyn Widget; 5] = [&expander, &group, &checkbox, &toggle, &radio];
        for widget in widgets {
            root.append(widget);
        }
        let window = show(&ui, &root).await;
        let red = || {
            let all = text_colors(&root.native_view());
            all.into_iter()
                .filter(|(_, color)| **color == *UIColor::systemRedColor())
                .map(|(text, _)| text)
                .collect::<Vec<_>>()
        };
        let group_color = || {
            let all = text_colors(&group.native_view());
            let heading = all.into_iter().find(|(text, _)| text == "Group");
            heading.expect("見出し").1
        };
        let set_color = |color| {
            expander.set_color(color);
            group.set_color(color);
            checkbox.set_color(color);
            toggle.set_color(color);
            radio.set_color(color);
        };
        let set_enabled = |enabled| {
            expander.set_enabled(enabled);
            checkbox.set_enabled(enabled);
            toggle.set_enabled(enabled);
            radio.set_enabled(enabled);
        };

        assert!(red().is_empty(), "{:?}", red());
        let heading = group_color();
        set_color(TextColor::Danger);
        settle(&ui).await;
        assert_eq!(red(), ["Details", "Group", "Check", "Switch", "One", "Two"]);

        expander.set_text("Other");
        checkbox.set_checked(true);
        radio.set_items(&["Three"]);
        settle(&ui).await;
        assert_eq!(red(), ["Other", "Group", "Check", "Switch", "Three"]);

        // `Group` には有効・無効が無い。
        set_enabled(false);
        settle(&ui).await;
        assert_eq!(red(), ["Group"], "無効の間は役割の色を出さない");
        set_enabled(true);
        settle(&ui).await;
        assert_eq!(red(), ["Other", "Group", "Check", "Switch", "Three"]);

        set_color(TextColor::Default);
        settle(&ui).await;
        assert!(red().is_empty(), "{:?}", red());
        assert_eq!(group_color(), heading, "見出しは元の淡い色へ戻る");
        window.close();
        Ok(())
    }

    // ------------------------------------------------------------- 並べ方

    async fn fill_shares_the_stack_by_what_is_left(ui: Ui) -> Result<()> {
        let root = ui.stack(Orientation::Vertical)?;
        root.set_spacing(10.0);
        root.set_padding(Padding::all(20.0));
        let top = ui.spacer()?;
        top.set_sizing(Sizing::fixed(50.0, 40.0));
        let middle = ui.spacer()?;
        middle.set_sizing(Sizing::fill());
        let bottom = ui.spacer()?;
        bottom.set_sizing(Sizing::fixed(50.0, 30.0));
        root.append(&top);
        root.append(&middle);
        root.append(&bottom);
        let window = show(&ui, &root).await;
        assert_eq!(frame(&root), (0.0, 0.0, 300.0, 400.0));
        let (x, y, w, h) = frame(&middle);
        near(x, 20.0);
        near(y, 70.0);
        near(w, 260.0);
        near(h, 400.0 - 40.0 - 20.0 - 40.0 - 30.0);
        near(frame(&bottom).1, 350.0);
        window.close();
        Ok(())
    }

    async fn auto_children_keep_their_size(ui: Ui) -> Result<()> {
        let root = ui.stack(Orientation::Horizontal)?;
        root.set_spacing(8.0);
        let (first, second) = (ui.button("one")?, ui.button("two")?);
        root.append(&first);
        root.append(&second);
        let window = show(&ui, &root).await;
        let (a, b) = (frame(&first), frame(&second));
        assert!(a.2 > 20.0 && a.2 < 120.0, "{a:?}");
        near(b.0, a.0 + a.2 + 8.0);
        assert!(a.3 >= 30.0 && a.3 < 60.0, "{a:?}");
        window.close();
        Ok(())
    }

    async fn align_moves_children_inside_the_padding(ui: Ui) -> Result<()> {
        let root = ui.stack(Orientation::Vertical)?;
        root.set_padding(Padding::all(30.0));
        let child = ui.spacer()?;
        child.set_sizing(Sizing::fixed(40.0, 40.0));
        root.append(&child);
        let window = show(&ui, &root).await;
        for (align, x, width) in [
            (Align::Start, 30.0, 40.0),
            (Align::Center, 130.0, 40.0),
            (Align::End, 230.0, 40.0),
        ] {
            root.set_align(align);
            settle(&ui).await;
            near(frame(&child).0, x);
            near(frame(&child).2, width);
        }
        child.set_sizing(Sizing::fixed(40.0, 40.0).width(Length::Auto));
        root.set_align(Align::Fill);
        settle(&ui).await;
        near(frame(&child).0, 30.0);
        near(frame(&child).2, 240.0);
        window.close();
        Ok(())
    }

    async fn a_maximum_stops_fill(ui: Ui) -> Result<()> {
        let root = ui.stack(Orientation::Horizontal)?;
        root.set_spacing(0.0);
        let capped = ui.spacer()?;
        capped.set_sizing(Sizing::fill().max_width(60.0));
        let rest = ui.spacer()?;
        rest.set_sizing(Sizing::fill());
        root.append(&capped);
        root.append(&rest);
        let window = show(&ui, &root).await;
        near(frame(&capped).2, 60.0);
        near(frame(&rest).2, 240.0);
        window.close();
        Ok(())
    }

    async fn wrapped_labels_grow_the_column(ui: Ui) -> Result<()> {
        let root = ui.stack(Orientation::Vertical)?;
        let label = ui.label("short")?;
        label.set_wrap(true);
        label.set_sizing(Sizing::fill_width());
        let below = ui.label("below")?;
        root.append(&label);
        root.append(&below);
        let window = show(&ui, &root).await;
        let (before, y) = (frame(&label).3, frame(&below).1);
        label.set_text(&"とても長い文章を折り返して表示します。".repeat(6));
        settle(&ui).await;
        let after = frame(&label).3;
        assert!(after > before * 3.0, "{before} -> {after}");
        near(frame(&below).1 - y, after - before);
        label.set_wrap(false);
        settle(&ui).await;
        near(frame(&label).3, before);
        window.close();
        Ok(())
    }

    async fn breakpoint_turns_the_stack(ui: Ui) -> Result<()> {
        let root = ui.stack(Orientation::Vertical)?;
        root.set_breakpoint(Some(Breakpoint::new(500.0, Orientation::Horizontal)));
        let (a, b) = (ui.button("a")?, ui.button("b")?);
        root.append(&a);
        root.append(&b);
        let window = show(&ui, &root).await;
        assert_eq!(root.current_orientation(), Orientation::Vertical);
        assert!(frame(&b).1 > frame(&a).1);
        window.set_size(700.0, 400.0);
        wait(&ui, "横並びになる", || {
            root.current_orientation() == Orientation::Horizontal
        })
        .await;
        settle(&ui).await;
        near(frame(&b).1, frame(&a).1);
        assert!(frame(&b).0 > frame(&a).0);
        window.close();
        Ok(())
    }

    async fn hidden_children_take_no_space(ui: Ui) -> Result<()> {
        let root = ui.stack(Orientation::Vertical)?;
        root.set_spacing(10.0);
        let first = ui.button("first")?;
        let second = ui.button("second")?;
        root.append(&first);
        root.append(&second);
        let window = show(&ui, &root).await;
        let y = frame(&second).1;
        first.set_visible(false);
        settle(&ui).await;
        near(frame(&second).1, 0.0);
        first.set_visible(true);
        settle(&ui).await;
        near(frame(&second).1, y);
        window.close();
        Ok(())
    }

    async fn a_moved_child_stays_with_its_new_parent(ui: Ui) -> Result<()> {
        let root = ui.stack(Orientation::Vertical)?;
        let (old, new) = (
            ui.stack(Orientation::Vertical)?,
            ui.stack(Orientation::Vertical)?,
        );
        let child = ui.button("child")?;
        root.append(&old);
        root.append(&new);
        old.append(&child);
        new.append(&child);
        let window = show(&ui, &root).await;
        old.clear();
        settle(&ui).await;
        let parent = child.native_view().superview().expect("親");
        assert!(std::ptr::eq(&*parent, &*new.native_view()));
        window.close();
        Ok(())
    }

    async fn grid_tracks_split_by_weight(ui: Ui) -> Result<()> {
        let grid = ui.grid()?;
        grid.set_spacing(0.0, 0.0);
        grid.set_column_track(0, Track::Fixed(60.0));
        grid.set_column_track(1, Track::Fill(1.0));
        grid.set_column_track(2, Track::Fill(3.0));
        let cells: Vec<_> = (0..3).map(|_| ui.spacer()).collect::<Result<_>>()?;
        for (column, cell) in cells.iter().enumerate() {
            cell.set_sizing(Sizing::fill_width().height(Length::Fixed(20.0)));
            grid.attach(cell, GridCell::new(column, 0));
        }
        let window = show(&ui, &grid).await;
        near(frame(&cells[0]).2, 60.0);
        near(frame(&cells[1]).2, 60.0);
        near(frame(&cells[2]).2, 180.0);
        near(frame(&cells[2]).0, 120.0);
        window.close();
        Ok(())
    }

    async fn grid_spans_cover_their_tracks(ui: Ui) -> Result<()> {
        let grid = ui.grid()?;
        grid.set_spacing(10.0, 10.0);
        let (a, b, wide) = (ui.spacer()?, ui.spacer()?, ui.spacer()?);
        a.set_sizing(Sizing::fixed(50.0, 20.0));
        b.set_sizing(Sizing::fixed(70.0, 20.0));
        wide.set_sizing(Sizing::fill_width().height(Length::Fixed(20.0)));
        grid.attach(&a, GridCell::new(0, 0));
        grid.attach(&b, GridCell::new(1, 0));
        grid.attach(&wide, GridCell::new(0, 1).span(2, 1));
        let root = ui.stack(Orientation::Vertical)?;
        root.set_align(Align::Start);
        root.append(&grid);
        let window = show(&ui, &root).await;
        near(frame(&wide).2, 130.0);
        near(frame(&wide).1, 30.0);
        window.close();
        Ok(())
    }

    async fn flow_starts_a_new_line(ui: Ui) -> Result<()> {
        let flow = ui.flow()?;
        flow.set_spacing(10.0, 10.0);
        let chips: Vec<_> = (0..4).map(|_| ui.spacer()).collect::<Result<_>>()?;
        for chip in &chips {
            chip.set_sizing(Sizing::fixed(90.0, 20.0));
            flow.append(chip);
        }
        let window = show(&ui, &flow).await;
        near(frame(&chips[2]).0, 200.0);
        near(frame(&chips[2]).1, 0.0);
        near(frame(&chips[3]).0, 0.0);
        near(frame(&chips[3]).1, 30.0);
        window.close();
        Ok(())
    }

    async fn scroll_is_as_tall_as_its_content(ui: Ui) -> Result<()> {
        let scroll = ui.scroll()?;
        scroll.set_sizing(Sizing::fill());
        let column = ui.stack(Orientation::Vertical)?;
        column.set_spacing(0.0);
        for _ in 0..10 {
            let row = ui.spacer()?;
            row.set_sizing(Sizing::fill_width().height(Length::Fixed(100.0)));
            column.append(&row);
        }
        scroll.set_child(&column);
        let window = show(&ui, &scroll).await;
        let metrics = scroll.metrics();
        near(metrics.max_y(), 600.0);
        near(metrics.max_x(), 0.0);
        near(frame(&column).2, 300.0);
        let seen = Rc::new(Cell::new(0.0));
        scroll.on_scroll({
            let seen = seen.clone();
            move |metrics| seen.set(metrics.distance_to_end())
        });
        scroll.scroll_to(0.0, 100.0);
        wait(&ui, "位置が届く", || (seen.get() - 500.0).abs() < 1.0).await;
        scroll.scroll_to_end();
        wait(&ui, "末尾へ着く", || {
            scroll.metrics().distance_to_end() < 1.0
        })
        .await;
        window.close();
        Ok(())
    }

    // ------------------------------------------------------------- 窓と周り

    async fn size_and_resize_are_reported(ui: Ui) -> Result<()> {
        let root = ui.spacer()?;
        let window = ui.window("size", 320.0, 240.0)?;
        assert_eq!(window.size(), (320.0, 240.0));
        let sizes = Rc::new(RefCell::new(Vec::new()));
        window.on_resize({
            let sizes = sizes.clone();
            move |size| sizes.borrow_mut().push(size)
        });
        window.set_child(&root);
        window.show();
        settle(&ui).await;
        window.set_size(640.0, 480.0);
        wait(&ui, "大きさが届く", || {
            sizes.borrow().last() == Some(&(640.0, 480.0))
        })
        .await;
        assert_eq!(window.size(), (640.0, 480.0));
        window.close();
        Ok(())
    }

    async fn windows_stack_and_close(ui: Ui) -> Result<()> {
        let first = show(&ui, &ui.label("first")?).await;
        let field = ui.text_input("")?;
        let second = show(&ui, &field).await;
        let controller = second.native_view_controller();
        wait(&ui, "上に重なる", || {
            controller.presentingViewController().is_some() && !controller.isBeingPresented()
        })
        .await;
        assert!(first.is_visible() && second.is_visible());
        assert!(field.request_focus(), "上の窓の欄へフォーカスが移る");
        second.close();
        assert!(!second.is_visible());
        wait(&ui, "下りる", || {
            controller.presentingViewController().is_none()
        })
        .await;
        // 土台を閉じると、上の窓が土台になる。
        second.show();
        wait(&ui, "もう一度重なる", || {
            controller.presentingViewController().is_some() && !controller.isBeingPresented()
        })
        .await;
        first.close();
        wait(&ui, "土台になる", || {
            controller.presentingViewController().is_none()
                && controller
                    .viewIfLoaded()
                    .is_some_and(|view| view.window().is_some())
        })
        .await;
        second.close();
        Ok(())
    }

    async fn only_the_front_window_is_active(ui: Ui) -> Result<()> {
        let first = show(&ui, &ui.label("first")?).await;
        wait(&ui, "シーンがアクティブになる", || {
            first.is_active()
        })
        .await;
        let seen = Rc::new(RefCell::new(Vec::new()));
        first.on_active_change({
            let seen = seen.clone();
            move |active| seen.borrow_mut().push(active)
        });
        let second = show(&ui, &ui.label("second")?).await;
        assert!(second.is_active() && !first.is_active());
        wait(&ui, "覆われた", || *seen.borrow() == [false]).await;
        second.close();
        wait(&ui, "手前へ戻る", || *seen.borrow() == [false, true]).await;
        assert!(!second.is_active());
        first.close();
        wait(&ui, "閉じた", || *seen.borrow() == [false, true, false]).await;
        Ok(())
    }

    async fn toolbar_goes_to_a_bar(ui: Ui) -> Result<()> {
        let window = show(&ui, &ui.spacer()?).await;
        let toolbar = ui.toolbar()?;
        let chosen = Rc::new(RefCell::new(Vec::new()));
        toolbar.on_activate({
            let chosen = chosen.clone();
            move |index| chosen.borrow_mut().push(index)
        });
        toolbar.set_items(&[
            ToolbarItem::new(ToolbarIcon::Add, "Add"),
            ToolbarItem::separator(),
            ToolbarItem::new(ToolbarIcon::Delete, "Delete").enabled(false),
        ]);
        window.set_toolbar(&toolbar);
        settle(&ui).await;
        assert_eq!(toolbar.len(), 3);
        assert!(toolbar.native_item(1).is_none());
        toolbar.activate(0);
        toolbar.activate(1);
        toolbar.activate(2);
        toolbar.set_item_enabled(2, true);
        toolbar.activate(2);
        assert_eq!(*chosen.borrow(), [0, 2]);
        assert!(toolbar.native_item(2).expect("項目").isEnabled());
        toolbar.set_enabled(false);
        assert!(!toolbar.native_item(0).expect("項目").isEnabled());
        window.clear_toolbar();
        window.close();
        Ok(())
    }

    async fn menu_bar_checks_and_shortcuts(ui: Ui) -> Result<()> {
        let window = show(&ui, &ui.spacer()?).await;
        let menu_bar = ui.menu_bar()?;
        menu_bar.set_menus(&[MenuSpec::new(
            "View",
            [
                MenuItem::new("Wrap").checked(false),
                MenuItem::separator(),
                MenuItem::submenu(
                    "Zoom",
                    [
                        MenuItem::new("In").shortcut(Shortcut::new('i')),
                        MenuItem::new("Out"),
                    ],
                ),
            ],
        )]);
        let chosen = Rc::new(RefCell::new(Vec::new()));
        menu_bar.on_activate({
            let chosen = chosen.clone();
            move |path| chosen.borrow_mut().push(path.to_vec())
        });
        window.set_menu_bar(&menu_bar);
        settle(&ui).await;
        menu_bar.activate(&[0, 0]);
        assert!(menu_bar.is_item_checked(&[0, 0]));
        menu_bar.activate(&[0, 1]);
        menu_bar.activate(&[0, 2]);
        menu_bar.activate(&[0, 2, 1]);
        let press = KeyEvent::new(
            Key::Character('i'),
            Modifiers {
                meta: true,
                ..Modifiers::default()
            },
        );
        assert_eq!(window.send_key(&press), EventResponse::Handled);
        assert_eq!(*chosen.borrow(), [vec![0, 0], vec![0, 2, 1], vec![0, 2, 0]]);
        assert_eq!(menu_bar.native_menu().children().len(), 1);
        window.clear_menu_bar();
        assert_eq!(window.send_key(&press), EventResponse::Continue);
        window.close();
        Ok(())
    }

    async fn sidebar_selects_and_collapses(ui: Ui) -> Result<()> {
        let sidebar = ui.sidebar()?;
        sidebar.set_sections(&[
            SidebarSection::new("A", [SidebarItem::new("one"), SidebarItem::new("two")]),
            SidebarSection::new(
                "B",
                [SidebarItem::new("three").enabled(false), "four".into()],
            ),
        ]);
        let chosen = Rc::new(RefCell::new(Vec::new()));
        sidebar.on_select({
            let chosen = chosen.clone();
            move |index| chosen.borrow_mut().push(index)
        });
        let window = ui.window("sidebar", 300.0, 400.0)?;
        window.set_child(&ui.label("content")?);
        window.set_sidebar(&sidebar);
        window.show();
        settle(&ui).await;
        sidebar.set_selected(1);
        assert_eq!(sidebar.selected(), Some(1));
        assert!(chosen.borrow().is_empty());
        sidebar.select(2);
        sidebar.select(3);
        sidebar.select(3);
        assert_eq!(*chosen.borrow(), [3, 3]);
        let shown = sidebar
            .native_collection_view()
            .indexPathsForSelectedItems();
        assert_eq!(shown.map_or(0, |paths| paths.len()), 1);
        let (changes, mut changed) = counter();
        sidebar.on_collapse(move |_| changed());
        sidebar.set_collapsed(false);
        wait(&ui, "一覧が出る", || !sidebar.is_collapsed()).await;
        sidebar.set_collapsed(true);
        wait(&ui, "中身へ戻る", || sidebar.is_collapsed()).await;
        settle(&ui).await;
        assert_eq!(changes.get(), 0, "自分で変えたぶんは知らせない");
        window.clear_sidebar();
        settle(&ui).await;
        window.close();
        Ok(())
    }

    async fn sidebar_items_have_a_detail_and_a_menu(ui: Ui) -> Result<()> {
        let sidebar = ui.sidebar()?;
        sidebar.set_items(&[
            SidebarItem::new("旅行")
                .detail("昨日")
                .menu(vec![naui_core::PopupItem::new("削除")]),
            SidebarItem::new("メニューなし"),
            SidebarItem::new("無効")
                .menu(vec![naui_core::PopupItem::new("削除")])
                .enabled(false),
        ]);
        let chosen = Rc::new(RefCell::new(Vec::new()));
        sidebar.on_menu_select({
            let chosen = chosen.clone();
            move |index, path: &[usize]| chosen.borrow_mut().push((index, path.to_vec()))
        });
        let window = ui.window("sidebar", 600.0, 400.0)?;
        window.set_child(&ui.label("content")?);
        window.set_sidebar(&sidebar);
        window.show();
        settle(&ui).await;
        sidebar.set_collapsed(false);
        wait(&ui, "一覧が出る", || !sidebar.is_collapsed()).await;
        let list = sidebar.native_collection_view();
        // 2 行目は、セルの内容の設定の secondaryText に入る。セルはデータソースに作らせる。
        let detail_of = |row: isize| -> Option<String> {
            let path = NSIndexPath::indexPathForRow_inSection(row, 0);
            let source = list.dataSource().expect("データソースがある");
            let cell: Option<Retained<AnyObject>> = unsafe {
                msg_send![&*source, collectionView: &*list, cellForItemAtIndexPath: &*path]
            };
            let content: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*cell?, contentConfiguration] };
            let text: Option<Retained<objc2_foundation::NSString>> =
                unsafe { msg_send![&*content?, secondaryText] };
            text.map(|text| text.to_string())
        };
        assert_eq!(detail_of(0).as_deref(), Some("昨日"));
        assert_eq!(detail_of(1), None);
        // UIKit が長押しで訊くのと同じことを訊く。
        let menu_of = |row: isize| -> Option<Retained<AnyObject>> {
            let path = NSIndexPath::indexPathForRow_inSection(row, 0);
            let delegate = list.delegate().expect("デリゲートがある");
            unsafe {
                msg_send![
                    &*delegate,
                    collectionView: &*list,
                    contextMenuConfigurationForItemAtIndexPath: &*path,
                    point: CGPoint::new(5.0, 5.0)
                ]
            }
        };
        assert!(menu_of(0).is_some(), "メニューのある行");
        assert!(menu_of(1).is_none(), "メニューの無い行");
        assert!(menu_of(2).is_none(), "無効な行");
        sidebar.select_menu_item(0, &[0]);
        sidebar.select_menu_item(0, &[3]);
        sidebar.select_menu_item(2, &[0]);
        assert_eq!(*chosen.borrow(), [(0, vec![0])]);
        assert_eq!(sidebar.selected(), None, "メニューでは選択を変えない");
        window.clear_sidebar();
        settle(&ui).await;
        window.close();
        Ok(())
    }

    async fn sidebar_follows_the_width(ui: Ui) -> Result<()> {
        let sidebar = ui.sidebar()?;
        sidebar.set_items(&SidebarItem::list(["one", "two"]));
        let content = ui.spacer()?;
        content.set_sizing(Sizing::fill());
        let window = ui.window("wide", 900.0, 400.0)?;
        window.set_child(&content);
        window.set_sidebar(&sidebar);
        let changes = Rc::new(RefCell::new(Vec::new()));
        sidebar.on_collapse({
            let changes = changes.clone();
            move |collapsed| changes.borrow_mut().push(collapsed)
        });
        window.show();
        wait(&ui, "並んで出る", || !sidebar.is_collapsed()).await;
        settle(&ui).await;
        let beside = frame(&content).2;
        // iPadOS 26 の一覧は浮いていて、周りに 10 ほど空く。
        let expected = 900.0 - naui_core::DEFAULT_SIDEBAR_WIDTH;
        assert!((expected - 12.0..=expected).contains(&beside), "{beside}");
        // 何も指定しなければ UIKit が一覧を隠す幅でも、640 くらいまでは並べておく。
        window.set_size(660.0, 400.0);
        settle(&ui).await;
        assert!(!sidebar.is_collapsed());
        assert!((428.0..=440.0).contains(&frame(&content).2));
        window.set_size(900.0, 400.0);
        settle(&ui).await;
        near(window.size().0, 900.0);
        near(sidebar.width(), naui_core::DEFAULT_SIDEBAR_WIDTH);
        // 並べられる幅のまま、中身が足りなくなる。
        window.set_size(540.0, 400.0);
        wait(&ui, "畳まれる", || sidebar.is_collapsed()).await;
        wait(&ui, "中身が広がる", || {
            (frame(&content).2 - 540.0).abs() < 1.0
        })
        .await;
        // 並べられない幅 (iPhone の縦)。
        window.set_size(380.0, 400.0);
        settle(&ui).await;
        assert!(sidebar.is_collapsed());
        window.set_size(900.0, 400.0);
        wait(&ui, "戻る", || !sidebar.is_collapsed()).await;
        settle(&ui).await;
        assert_eq!(*changes.borrow(), [true, false]);
        sidebar.set_collapsed(true);
        settle(&ui).await;
        assert!(sidebar.is_collapsed());
        assert_eq!(changes.borrow().len(), 2);
        window.close();
        Ok(())
    }

    async fn keys_go_from_the_focus_outward(ui: Ui) -> Result<()> {
        let root = ui.stack(Orientation::Vertical)?;
        let field = ui.text_input("")?;
        root.append(&field);
        let window = show(&ui, &root).await;
        let log = Rc::new(RefCell::new(Vec::new()));
        field.on_key_down({
            let log = log.clone();
            move |event| {
                log.borrow_mut().push("field");
                if event.key == Key::Escape {
                    EventResponse::Handled
                } else {
                    EventResponse::Continue
                }
            }
        });
        window.on_key_down({
            let log = log.clone();
            move |_| {
                log.borrow_mut().push("window");
                EventResponse::Continue
            }
        });
        assert!(field.request_focus());
        settle(&ui).await;
        let escape = KeyEvent::new(Key::Escape, Modifiers::default());
        let enter = KeyEvent::new(Key::Enter, Modifiers::default());
        assert_eq!(window.send_key(&escape), EventResponse::Handled);
        assert_eq!(window.send_key(&enter), EventResponse::Continue);
        assert_eq!(*log.borrow(), ["field", "field", "window"]);
        window.close();
        Ok(())
    }

    /// 画面のキーボードは、文を変える前に delegate へ尋ねる。その編集がキーとして
    /// 届く。
    async fn the_on_screen_keyboard_sends_keys(ui: Ui) -> Result<()> {
        use objc2_foundation::{NSRange, NSString};
        use objc2_ui_kit::{UITextField, UITextFieldDelegate as _, UITextViewDelegate as _};

        let root = ui.stack(Orientation::Vertical)?;
        let area = ui.text_area("ab")?;
        let field = ui.text_input("")?;
        root.append(&area);
        root.append(&field);
        let window = show(&ui, &root).await;
        let log = Rc::new(RefCell::new(Vec::new()));
        area.on_key_down({
            let (log, area) = (log.clone(), area.clone());
            move |event| {
                log.borrow_mut().push((event.key, event.modifiers.shift));
                match event.key {
                    Key::Enter => {
                        area.set_text("");
                        EventResponse::Handled
                    }
                    // 知らせの中で短くしても、UIKit の持つ古い範囲で落ちない。
                    Key::Character('x') => {
                        area.set_text("");
                        EventResponse::Continue
                    }
                    _ => EventResponse::Continue,
                }
            }
        });
        field.on_key_down({
            let log = log.clone();
            move |event| {
                log.borrow_mut().push((event.key, false));
                EventResponse::Handled
            }
        });
        assert!(area.request_focus());
        settle(&ui).await;
        let view = area.native_text_view();
        let delegate = view.delegate().expect("delegate");
        // 置き換わる方は iOS 26 から。それより前の版のために古い方へ答えている。
        #[allow(deprecated)]
        let ask = |at: usize, length: usize, text: &str| {
            delegate.textView_shouldChangeTextInRange_replacementText(
                &view,
                NSRange::new(at, length),
                &NSString::from_str(text),
            )
        };
        assert!(ask(2, 0, "c"));
        assert!(ask(2, 0, "C"));
        assert!(ask(1, 1, ""));
        assert!(ask(2, 0, "pasted"));
        assert!(!ask(2, 0, "x"));
        assert_eq!(area.text(), "x");
        assert!(!ask(1, 0, "\n"));
        assert_eq!(area.text(), "");
        assert_eq!(
            log.take(),
            [
                (Key::Character('c'), false),
                (Key::Character('c'), true),
                (Key::Backspace, false),
                (Key::Character('x'), false),
                (Key::Enter, false),
            ]
        );

        // 変換中は、打った文字と削除だけが届き、確定は届かない。
        use objc2_ui_kit::UITextInput as _;
        let mark = NSString::from_str("き");
        view.setMarkedText_selectedRange(Some(&mark), NSRange::new(1, 0));
        assert!(view.markedTextRange().is_some());
        assert!(ask(1, 0, "さ"));
        assert!(ask(0, 1, ""));
        assert!(ask(0, 1, "木"));
        assert!(ask(0, 1, "\n"));
        assert!(ask(1, 0, "\n"));
        assert_eq!(
            log.take(),
            [(Key::Character('さ'), false), (Key::Backspace, false),]
        );
        view.unmarkText();

        assert!(field.request_focus());
        settle(&ui).await;
        let native = field
            .native_view()
            .downcast::<UITextField>()
            .expect("UITextField");
        let delegate = native.delegate().expect("delegate");
        assert!(!delegate.textFieldShouldReturn(&native));
        assert_eq!(log.take(), [(Key::Enter, false)]);
        window.close();
        Ok(())
    }

    async fn an_svg_is_drawn_by_webkit(ui: Ui) -> Result<()> {
        const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30">
            <rect width="40" height="30" fill="teal"/></svg>"#;
        let root = ui.stack(Orientation::Vertical)?;
        root.set_align(naui_core::Align::Start);
        let image = ui.image("")?;
        root.append(&image);
        let window = show(&ui, &root).await;
        assert!(!image.is_loaded());
        image.set_bytes(SVG);
        settle(&ui).await;
        assert!(image.is_loaded());
        assert_eq!((frame(&image).2, frame(&image).3), (40.0, 30.0));
        let inside = image.native_view().subviews();
        assert_eq!(inside.len(), 1);
        assert_eq!(inside.objectAtIndex(0).frame().size.width, 40.0);
        let web = inside.objectAtIndex(0);
        // WebKit は初めてのページで自分のプロセスを立ち上げる。起動した直後のシミュレータ
        // では、手元の Mac でも 2 秒ほどかかり、CI では普段の 3 秒の待ちを超えることがある。
        // CI では普段 3〜10 秒だが、混んだランナーで 37 秒待っても終わらなかったことが
        // ある。終わればすぐ進むので、2 分まで待つ。
        // SAFETY: `WKWebView` の `isLoading` は引数の無い BOOL。
        wait_tries(&ui, "SVG のページ", 12_000, || !unsafe {
            objc2::msg_send![&web, isLoading]
        })
        .await;

        image.set_pixels(2, 1, &[255; 8])?;
        settle(&ui).await;
        assert!(image.is_loaded());
        assert!(image.native_view().subviews().is_empty());
        assert_eq!((frame(&image).2, frame(&image).3), (2.0, 1.0));
        image.set_bytes(b"<svg");
        assert!(!image.is_loaded());
        window.close();
        Ok(())
    }

    async fn focus_is_reported(ui: Ui) -> Result<()> {
        let root = ui.stack(Orientation::Vertical)?;
        let (a, b) = (ui.text_input("")?, ui.text_input("")?);
        root.append(&a);
        root.append(&b);
        let window = show(&ui, &root).await;
        let log = Rc::new(RefCell::new(Vec::new()));
        for (name, field) in [("a", &a), ("b", &b)] {
            let log = log.clone();
            field.on_focus_change(move |focused| log.borrow_mut().push((name, focused)));
        }
        assert!(a.request_focus());
        settle(&ui).await;
        assert!(b.request_focus());
        settle(&ui).await;
        b.set_visible(false);
        settle(&ui).await;
        assert_eq!(
            *log.borrow(),
            [("a", true), ("a", false), ("b", true), ("b", false)]
        );
        window.close();
        Ok(())
    }

    async fn toasts_stay_on_screen(ui: Ui) -> Result<()> {
        use naui_core::ToastPosition::{BottomCenter, BottomEnd, TopStart};
        let window = show(&ui, &ui.spacer()?).await;
        for position in [BottomCenter, BottomEnd, TopStart] {
            let toast = ui.toast("Saved")?;
            toast.set_position(position);
            toast.show();
            settle(&ui).await;
            let view = toast.native_view().expect("出ている");
            let screen = view.superview().expect("窓").bounds().size;
            let (origin, size) = (view.frame().origin, view.frame().size);
            assert!(size.width > 40.0 && size.height > 20.0, "{size:?}");
            assert!(
                origin.x >= 0.0 && origin.x + size.width <= screen.width,
                "{origin:?} {size:?} {screen:?}"
            );
            assert!(
                origin.y >= 0.0 && origin.y + size.height <= screen.height,
                "{origin:?} {size:?} {screen:?}"
            );
            let top = origin.y < screen.height / 2.0;
            assert_eq!(top, position.is_top(), "{origin:?} {screen:?}");
            toast.dismiss();
            settle(&ui).await;
        }
        // 長い文とボタンがあっても、折り返して画面に収まる。
        let toast = ui.toast("The connection to the server was lost while saving the document")?;
        toast.set_actions(&["Try again", "Discard"]);
        toast.show();
        settle(&ui).await;
        let view = toast.native_view().expect("出ている");
        let screen = view.superview().expect("窓").bounds().size;
        let (origin, size) = (view.frame().origin, view.frame().size);
        assert!(
            origin.x >= 0.0 && origin.x + size.width <= screen.width,
            "{origin:?} {size:?} {screen:?}"
        );
        assert!(origin.y >= 0.0 && origin.y + size.height <= screen.height);
        toast.dismiss();
        window.close();
        Ok(())
    }

    async fn dialogs_fit_their_content(ui: Ui) -> Result<()> {
        use naui_core::DialogButtons;
        let window = show(&ui, &ui.spacer()?).await;
        let dialog = ui.dialog("Save changes?")?;
        dialog.set_message("Your changes will be lost if you don't save them.");
        dialog.set_buttons(
            DialogButtons::new()
                .primary("Save")
                .secondary("Don't Save")
                .cancel("Cancel"),
        );
        let check = ui.checkbox("Don't ask again")?;
        dialog.set_child(&check);
        dialog.open();
        settle(&ui).await;
        ui.tasks().sleep(Duration::from_millis(900)).await;
        let mut view = check.native_view();
        let window_view = view.window().expect("出ている");
        let screen = window_view.bounds().size.height;
        // 中身を入れているシートの高さ。
        while let Some(parent) = view.superview() {
            if parent.bounds().size.height >= screen - 1.0 {
                break;
            }
            view = parent;
        }
        let height = view.bounds().size.height;
        assert!(height < 400.0, "{height}");
        dialog.close();
        settle(&ui).await;
        window.close();
        Ok(())
    }

    async fn a_row_shows_the_menu_opened_for_it(ui: Ui) -> Result<()> {
        let list = ui.list()?;
        list.set_items(&[
            naui_core::ListItem::new("a"),
            naui_core::ListItem::new("b").enabled(false),
        ]);
        let popup = ui.popup_menu()?;
        popup.set_items(&[naui_core::PopupItem::new("Open")]);
        let asked = Rc::new(RefCell::new(Vec::new()));
        list.on_context_menu({
            let (asked, list) = (asked.clone(), list.downgrade());
            move |index, at| {
                asked.borrow_mut().push(index);
                popup.open_at(&list.upgrade().expect("ある"), at.x, at.y);
            }
        });
        let window = show(&ui, &list).await;
        // UIKit が長押しと右クリックで訊くのと同じことを訊く。
        let table = list.native_table();
        let menu_of = |row: isize| -> Option<Retained<AnyObject>> {
            let path = NSIndexPath::indexPathForRow_inSection(row, 0);
            let delegate = table.delegate().expect("デリゲートがある");
            unsafe {
                msg_send![
                    &*delegate,
                    tableView: &*table,
                    contextMenuConfigurationForRowAtIndexPath: &*path,
                    point: CGPoint::new(5.0, 5.0)
                ]
            }
        };
        assert!(menu_of(0).is_some());
        assert!(menu_of(1).is_none());
        assert_eq!(*asked.borrow(), [0]);
        window.close();
        Ok(())
    }

    // ------------------------------------------------------------- ページ

    /// A tree builds only what is on screen, and never inside a collapsed branch. The
    /// items without a row can still be selected and scrolled to.
    async fn a_tree_builds_the_rows_on_screen(ui: Ui) -> Result<()> {
        let items: Vec<TreeItem> = (0..1_000)
            .map(|_| TreeItem::new("").children((0..100).map(|_| TreeItem::new(""))))
            .collect();
        let built: Rc<RefCell<Vec<Vec<usize>>>> = Rc::default();
        let tree = ui.tree()?;
        tree.set_sizing(Sizing::fill());
        tree.set_row_builder(&items, {
            let (ui, built) = (ui.clone(), built.clone());
            move |path| {
                built.borrow_mut().push(path.to_vec());
                Ok(TreeRow::new(&ui.label(&format!("{path:?}"))?))
            }
        });
        let window = show(&ui, &tree).await;
        assert_eq!(tree.len(), 101_000);
        let table = tree.native_table();
        assert_eq!(table.numberOfRowsInSection(0), 1_000);
        assert!(
            (1..200).contains(&built.borrow().len()),
            "見えている分だけを組み立てる: {}",
            built.borrow().len()
        );
        assert!(built.borrow().iter().all(|path| path.len() == 1));

        // 利用者が開閉のボタンで、中をまだ組み立てていない枝を開いて閉じる。
        let opened = Rc::new(RefCell::new(Vec::<(Vec<usize>, bool)>::new()));
        tree.on_expand({
            let opened = opened.clone();
            move |path, expanded| opened.borrow_mut().push((path.to_vec(), expanded))
        });
        for (expanded, rows) in [(true, 1_100), (false, 1_000)] {
            let path = NSIndexPath::indexPathForRow_inSection(0, 0);
            let cell = table.cellForRowAtIndexPath(&path).expect("先頭の行");
            let button = cell
                .contentView()
                .subviews()
                .iter()
                .find_map(|view| view.downcast::<UIButton>().ok())
                .expect("開閉のボタン");
            button.sendActionsForControlEvents(UIControlEvents::TouchUpInside);
            settle(&ui).await;
            assert_eq!(tree.is_expanded(&[0]), expanded);
            assert_eq!(table.numberOfRowsInSection(0), rows);
            assert_eq!(opened.borrow().last(), Some(&(vec![0], expanded)));
        }
        assert!(built.borrow().contains(&vec![0, 0]));
        assert_eq!(opened.borrow().len(), 2);

        built.borrow_mut().clear();
        tree.set_selected(&[700, 50]);
        assert_eq!(tree.selected(), Some(vec![700, 50]));
        assert!(tree.is_expanded(&[700]));
        tree.scroll_to_item(&[700, 50]);
        settle(&ui).await;
        assert!(
            built.borrow().contains(&vec![700, 50]),
            "送った先を組み立てる"
        );
        assert!(built.borrow().len() < 400);
        let path = NSIndexPath::indexPathForRow_inSection(751, 0);
        assert!(table.cellForRowAtIndexPath(&path).is_some());

        // 組み立て直しても、開閉と選択は残る。
        built.borrow_mut().clear();
        tree.refresh();
        settle(&ui).await;
        assert!(built.borrow().contains(&vec![700, 50]));
        assert!(tree.is_expanded(&[700]));
        assert_eq!(tree.selected(), Some(vec![700, 50]));
        assert_eq!(table.numberOfRowsInSection(0), 1_100);
        window.close();
        Ok(())
    }

    /// The function that builds a row runs while the table asks for that row. Expanding
    /// and replacing the items there take effect right after.
    async fn a_tree_builder_can_touch_the_tree(ui: Ui) -> Result<()> {
        let items = [
            TreeItem::new("").children([TreeItem::new(""), TreeItem::new("")]),
            TreeItem::new(""),
        ];
        let step = Rc::new(Cell::new(0));
        let tree = ui.tree()?;
        tree.set_sizing(Sizing::fill());
        tree.set_row_builder(&items, {
            let (ui, tree, step) = (ui.clone(), tree.clone(), step.clone());
            move |path| {
                match step.get() {
                    0 => {
                        step.set(1);
                        tree.set_expanded(&[0], true);
                        tree.set_selected(&[1]);
                    }
                    2 => {
                        step.set(3);
                        tree.set_items(&TreeItem::list(["新しい項目"]));
                    }
                    _ => {}
                }
                Ok(TreeRow::new(&ui.label(&format!("{path:?}"))?))
            }
        });
        let window = show(&ui, &tree).await;
        settle(&ui).await;
        let table = tree.native_table();
        assert_eq!(table.numberOfRowsInSection(0), 4);
        assert_eq!(tree.selected(), Some(vec![1]));

        step.set(2);
        tree.refresh();
        settle(&ui).await;
        assert_eq!(tree.len(), 1);
        assert_eq!(table.numberOfRowsInSection(0), 1);
        assert_eq!(tree.selected(), None);
        window.close();
        Ok(())
    }

    /// The navigation controller `widget` is shown in.
    fn navigation_of(
        widget: &dyn Widget,
    ) -> Option<Retained<objc2_ui_kit::UINavigationController>> {
        let mut responder = widget.native_view().nextResponder();
        while let Some(current) = responder {
            if let Some(controller) = current.downcast_ref::<objc2_ui_kit::UIViewController>() {
                if let Some(navigation) = controller.navigationController() {
                    return Some(navigation);
                }
            }
            responder = current.nextResponder();
        }
        None
    }

    /// `push_page` puts a page on the navigation controller its anchor is shown in,
    /// titled in the navigation bar. Going back as UIKit does (the back button and
    /// the edge swipe pop the controller) calls the handler once; `pop` takes the page
    /// and those over it off without calling it. Before the anchor is in a window
    /// there is nothing to push onto.
    async fn a_page_goes_onto_the_navigation_controller(ui: Ui) -> Result<()> {
        let root = ui.label("root")?;
        let early = ui.label("early")?;
        assert!(
            naui_ios::push_page(&root, "early", &early, Box::new(|| {})).is_none(),
            "窓に入る前は積めない"
        );
        let window = show(&ui, &root).await;
        let navigation = navigation_of(&root).expect("中身はナビゲーションコントローラにある");
        let depth = || navigation.viewControllers().len();
        let base = depth();

        let (backs, back) = counter();
        let settings = ui.label("settings")?;
        let first =
            naui_ios::push_page(&root, "Settings", &settings, Box::new(back)).expect("積める");
        wait(&ui, "ページが積まれる", || depth() == base + 1).await;
        settle(&ui).await;
        let top = navigation.topViewController().expect("一番上");
        assert_eq!(
            top.navigationItem().title().map(|title| title.to_string()),
            Some("Settings".to_string())
        );
        let top_view = top.view().expect("ページのビュー");
        assert!(
            settings.native_view().isDescendantOfView(&top_view),
            "中身はページのビューの中"
        );

        // 戻るボタンと端からのスワイプは、UIKit がコントローラを外す。
        navigation.popViewControllerAnimated(true);
        wait(&ui, "利用者の戻る", || backs.get() == 1).await;
        assert!(!first.is_shown());
        assert_eq!(depth(), base);

        let (code_backs, code_back) = counter();
        let a = ui.label("a")?;
        let b = ui.label("b")?;
        let lower = naui_ios::push_page(&root, "A", &a, Box::new(code_back)).expect("積める");
        wait(&ui, "1 枚目", || depth() == base + 1).await;
        settle(&ui).await;
        let upper = naui_ios::push_page(&root, "B", &b, Box::new(|| {})).expect("積める");
        wait(&ui, "2 枚目", || depth() == base + 2).await;
        settle(&ui).await;
        lower.pop();
        wait(&ui, "下のページから外れる", || depth() == base).await;
        settle(&ui).await;
        assert!(
            !lower.is_shown() && !upper.is_shown(),
            "上のページも一緒に外れる"
        );
        assert_eq!(code_backs.get(), 0, "pop では呼ばない");
        assert_eq!(backs.get(), 1);
        window.close();
        Ok(())
    }

    // ------------------------------------------------------------ ドラッグ

    define_class!(
        /// Stands in for the drag session, the drop session and the drop coordinator
        /// UIKit passes. A real drag cannot be synthesized.
        #[unsafe(super(objc2_foundation::NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "NauiTestDropSession"]
        #[ivars = (Cell<CGPoint>, Cell<Option<usize>>)]
        struct FakeSession;

        unsafe impl NSObjectProtocol for FakeSession {}

        impl FakeSession {
            #[unsafe(method_id(localDragSession))]
            fn local_drag_session(&self) -> Option<Retained<AnyObject>> {
                Some(Retained::into_super(Retained::into_super(self.retain())))
            }

            #[unsafe(method_id(session))]
            fn session(&self) -> Retained<AnyObject> {
                Retained::into_super(Retained::into_super(self.retain()))
            }

            #[unsafe(method(locationInView:))]
            fn location_in_view(&self, _view: &UIView) -> CGPoint {
                self.ivars().0.get()
            }

            #[unsafe(method_id(destinationIndexPath))]
            fn destination(&self) -> Option<Retained<NSIndexPath>> {
                self.ivars().1.get().map(index_path)
            }
        }
    );

    fn index_path(row: usize) -> Retained<NSIndexPath> {
        NSIndexPath::indexPathForRow_inSection(row as isize, 0)
    }

    impl FakeSession {
        fn new() -> Retained<Self> {
            let mtm = MainThreadMarker::new().expect("main thread");
            let session = Self::alloc(mtm).set_ivars((Cell::default(), Cell::new(None)));
            unsafe { msg_send![super(session), init] }
        }

        /// What the table's delegate hands UIKit when a drag starts on `row`.
        fn begin(&self, table: &UITableView, row: usize) -> Retained<NSArray<UIDragItem>> {
            let delegate = table.delegate().expect("デリゲート");
            unsafe {
                msg_send![&*delegate, tableView: table, itemsForBeginningDragSession: self,
                    atIndexPath: &*index_path(row)]
            }
        }

        fn end(&self, table: &UITableView) {
            let delegate = table.delegate().expect("デリゲート");
            let _: () = unsafe { msg_send![&*delegate, tableView: table, dragSessionDidEnd: self] };
        }

        fn can_drop(&self, table: &UITableView) -> bool {
            let delegate = table.delegate().expect("デリゲート");
            unsafe { msg_send![&*delegate, tableView: table, canHandleDropSession: self] }
        }

        /// The operation proposed with the finger where the session says.
        fn update(&self, table: &UITableView) -> UIDropOperation {
            let delegate = table.delegate().expect("デリゲート");
            let path = self.ivars().1.get().map(index_path);
            let proposal: Retained<UITableViewDropProposal> = unsafe {
                msg_send![&*delegate, tableView: table, dropSessionDidUpdate: self,
                    withDestinationIndexPath: path.as_deref()]
            };
            proposal.operation()
        }

        fn perform_drop(&self, table: &UITableView) {
            let delegate = table.delegate().expect("デリゲート");
            let _: () = unsafe {
                msg_send![&*delegate, tableView: table, performDropWithCoordinator: self]
            };
        }
    }

    /// Rows with data are dropped on another list and, where it refuses them, on the
    /// widget around it. What other applications can take is in the drag items.
    async fn rows_are_dropped_on_other_widgets(ui: Ui) -> Result<()> {
        let window = ui.window("行を運ぶ", 400.0, 500.0)?;
        let root = ui.stack(Orientation::Vertical)?;
        let (from, to) = (ui.list()?, ui.list()?);
        let label = ui.label("ごみ箱")?;
        for list in [&from, &to] {
            list.set_sizing(Sizing::fixed(300.0, 160.0));
            root.append(list);
        }
        root.append(&label);
        window.set_child(&root);
        from.set_items(&[
            ListItem::new("東京"),
            ListItem::new("大阪"),
            ListItem::new("那覇").enabled(false),
        ]);
        to.set_items(&ListItem::list(["札幌", "仙台"]));
        window.show();
        settle(&ui).await;

        from.set_selection_mode(SelectionMode::Multiple);
        from.set_selection(&[0, 1]);
        let session = FakeSession::new();
        let table = from.native_table();
        assert_eq!(session.begin(&table, 0).len(), 0, "既定ではつかめない");
        from.set_row_drag(|rows| {
            let data = DragData::new().text("行");
            (rows != [1]).then(|| data.value(rows.to_vec()))
        });
        assert_eq!(session.begin(&table, 2).len(), 0, "選べない行はつかめない");

        type Drops = Rc<RefCell<Vec<(Vec<usize>, usize)>>>;
        let rows_of = |data: &DragData| data.get::<Vec<usize>>().cloned().unwrap_or_default();
        let (drops, outside) = (Drops::default(), Drops::default());
        to.on_row_drop(|_, gap| gap > 0, {
            let drops = drops.clone();
            move |data, gap| drops.borrow_mut().push((rows_of(data), gap))
        });
        root.on_drop(|data| data.get::<Vec<usize>>().is_some(), {
            let outside = outside.clone();
            move |data| outside.borrow_mut().push((rows_of(data), 0))
        });
        let target = to.native_table();
        assert!(!session.can_drop(&target), "始まるまでは受けない");
        let held = table.rectForRowAtIndexPath(&index_path(1));
        session
            .ivars()
            .0
            .set(CGPoint::new(10.0, held.origin.y + 5.0));
        let items = session.begin(&table, 1);
        assert_eq!(items.len(), 1);
        let text = NSString::from_str("public.utf8-plain-text");
        assert!(items
            .objectAtIndex(0)
            .itemProvider()
            .hasItemConformingToTypeIdentifier(&text));
        assert!(session.can_drop(&target));
        session.ivars().1.set(Some(1));
        assert_eq!(session.update(&target), UIDropOperation::Copy);
        session.perform_drop(&target);
        assert_eq!(*drops.borrow(), [(vec![0, 1], 1)]);
        session.perform_drop(&target);
        assert_eq!(drops.borrow().len(), 1, "一度だけ");
        session.end(&table);

        session.begin(&table, 1);
        session.ivars().1.set(Some(0));
        assert_eq!(
            session.update(&target),
            UIDropOperation::Copy,
            "外側が受ける"
        );
        session.perform_drop(&target);
        assert_eq!(outside.borrow().len(), 1);
        session.end(&table);

        // コードからの入口。
        let data = from.row_drag_data(&[2, 0]).expect("データ");
        assert_eq!(data.get::<Vec<usize>>(), Some(&vec![0]));
        assert!(!to.drop_data_at(&data, 0) && to.drop_data_at(&data, 9));
        assert_eq!(drops.borrow()[1], (vec![0], 2));
        assert!(label.drop_data(&data));
        assert_eq!(outside.borrow().len(), 2);
        assert!(!label.drop_data(&DragData::new()), "断られたら false");
        window.close();
        Ok(())
    }

    /// UIKit asks for the items of every selected row in turn. The data goes along once,
    /// and the destination is counted without the rows that were lifted.
    async fn selected_rows_are_dragged_once(ui: Ui) -> Result<()> {
        let window = ui.window("選んだ行を運ぶ", 400.0, 400.0)?;
        let list = ui.list()?;
        list.set_sizing(Sizing::fill());
        list.set_items(&ListItem::list(["a", "b", "c", "d", "e"]));
        list.set_selection_mode(SelectionMode::Multiple);
        window.set_child(&list);
        window.show();
        settle(&ui).await;
        let table = list.native_table();
        let moves: Rc<RefCell<Vec<RowMove>>> = Rc::default();
        list.on_reorder({
            let moves = moves.clone();
            move |moved| moves.borrow_mut().push(moved.clone())
        });
        list.set_reorderable(true);

        // UITableView は 2 行以上を持ち上げた並べ替えを受けない。つかんだ行だけを
        // 持ち上げ、行の数は項目の数で伝える。
        list.set_selection(&[0, 2]);
        let session = FakeSession::new();
        assert_eq!(session.begin(&table, 0).len(), 2);
        assert_eq!(session.begin(&table, 2).len(), 0);
        // 残りは b, c, d, e。d の前へ。
        session.ivars().1.set(Some(2));
        assert_eq!(session.update(&table), UIDropOperation::Move);
        session.perform_drop(&table);
        session.end(&table);
        assert_eq!(moves.borrow()[0], RowMove::new([0, 2], 3));

        // ファイルは、選んだ行の数だけ重ねて渡さない。
        let folder = std::env::temp_dir().join(format!("naui-drag-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("フォルダー");
        let files = ["一.txt", "二.txt"].map(|name| folder.join(name));
        for file in &files {
            std::fs::write(file, "中身").expect("書ける");
        }
        let asked = Rc::new(Cell::new(0));
        list.set_row_drag({
            let (asked, files) = (asked.clone(), files.clone());
            move |_| {
                asked.set(asked.get() + 1);
                Some(DragData::new().text("行").files(files.clone()))
            }
        });
        list.set_selection(&[0, 1, 3]);
        let session = FakeSession::new();
        // 指があるのは 1 番の行。先に聞かれた行ではなく、つかんだ行が運ぶ。
        let held = table.rectForRowAtIndexPath(&index_path(1));
        session
            .ivars()
            .0
            .set(CGPoint::new(10.0, held.origin.y + 5.0));
        assert_eq!(session.begin(&table, 0).len(), 0);
        let items = session.begin(&table, 1);
        let names: Vec<_> = items
            .iter()
            .map(|item| {
                item.itemProvider()
                    .suggestedName()
                    .map(|name| name.to_string())
            })
            .collect();
        assert_eq!(names, [Some("一.txt".into()), Some("二.txt".into())]);
        assert_eq!(session.begin(&table, 3).len(), 0, "二度は渡さない");
        assert_eq!(asked.get(), 1, "アプリに聞くのは一度だけ");
        // 持ち上がったのは 1 番の行だけなので、残りは 0, 2, 3, 4 番。
        session.ivars().1.set(Some(3));
        assert_eq!(session.update(&table), UIDropOperation::Move);
        session.perform_drop(&table);
        session.end(&table);
        assert_eq!(moves.borrow()[1], RowMove::new([0, 1, 3], 4));

        // 次のドラッグでは、また聞く。
        assert_eq!(FakeSession::new().begin(&table, 4).len(), 2);
        assert_eq!(asked.get(), 2);
        std::fs::remove_dir_all(&folder).expect("片付け");
        window.close();
        Ok(())
    }

    /// A shown tree: src(main.rs, lib.rs) expanded, docs(README), empty.
    fn shown_drag_tree(ui: &Ui) -> Result<(Window, naui_ios::Tree)> {
        let window = ui.window("ツリーのドラッグ", 360.0, 400.0)?;
        let tree = ui.tree()?;
        tree.set_sizing(Sizing::fill());
        tree.set_items(&[
            TreeItem::new("src")
                .expanded(true)
                .children(TreeItem::list(["main.rs", "lib.rs"])),
            TreeItem::new("docs").child("README"),
            TreeItem::new("empty"),
        ]);
        window.set_child(&tree);
        window.show();
        Ok((window, tree))
    }

    fn shown_rows(tree: &naui_ios::Tree) -> usize {
        tree.native_table().numberOfRowsInSection(0) as usize
    }

    /// `drag_items` moves the items like the user's drop: the selection and the
    /// expansion go along, and `on_reorder` is told.
    async fn tree_items_move_with_their_state(ui: Ui) -> Result<()> {
        let (window, tree) = shown_drag_tree(&ui)?;
        settle(&ui).await;
        let moves: Rc<RefCell<Vec<TreeMove>>> = Rc::default();
        tree.on_reorder({
            let moves = moves.clone();
            move |moved| moves.borrow_mut().push(moved.clone())
        });
        tree.on_select(|_| panic!("選ばれている項目は同じなので来ない"));
        tree.set_selected(&[0, 1]);
        let to_docs = TreePosition::new([1], 1);
        tree.drag_items(&[vec![0]], &to_docs);
        assert!(moves.borrow().is_empty(), "許すまでは何もしない");
        tree.set_reorderable(true);
        tree.drag_items(&[vec![0]], &TreePosition::new([0, 1], 0));
        assert!(moves.borrow().is_empty(), "自分の子孫へは移せない");
        tree.drag_items(&[vec![0]], &to_docs);
        assert_eq!(*moves.borrow(), [TreeMove::new([[0]], to_docs)]);
        assert_eq!(shown_rows(&tree), 2, "閉じた枝の中へ入る");
        assert_eq!(tree.selection(), [vec![0, 1, 1]]);
        tree.set_expanded(&[0], true);
        settle(&ui).await;
        assert_eq!(shown_rows(&tree), 6, "開いたまま移る");
        let selected = tree.native_table().indexPathForSelectedRow();
        assert_eq!(selected.map(|path| path.row()), Some(4));
        window.close();
        Ok(())
    }

    /// The finger's place in a row decides between beside it and into it, and a branch
    /// expands while a drag rests on it.
    async fn tree_items_are_dragged_with_the_table(ui: Ui) -> Result<()> {
        let (window, tree) = shown_drag_tree(&ui)?;
        settle(&ui).await;
        let moves: Rc<RefCell<Vec<TreeMove>>> = Rc::default();
        tree.on_reorder({
            let moves = moves.clone();
            move |moved| moves.borrow_mut().push(moved.clone())
        });
        let table = tree.native_table();
        let session = FakeSession::new();
        assert_eq!(session.begin(&table, 0).len(), 0);
        tree.set_reorderable(true);
        let finger = |row: usize, fraction: f64| {
            let rect = table.rectForRowAtIndexPath(&index_path(row));
            let y = rect.origin.y + rect.size.height * fraction;
            session.ivars().0.set(CGPoint::new(10.0, y));
            session.ivars().1.set(Some(row));
        };

        // 行は src, main.rs, lib.rs, docs, empty。
        assert_eq!(session.begin(&table, 0).len(), 1);
        finger(1, 0.5);
        assert_eq!(
            session.update(&table),
            UIDropOperation::Cancel,
            "自分の子孫へは落とせない"
        );
        let before = table.subviews().len();
        finger(3, 0.95);
        assert_eq!(session.update(&table), UIDropOperation::Move);
        assert_eq!(table.subviews().len(), before + 1, "入る先に線を引く");
        session.perform_drop(&table);
        assert_eq!(
            moves.borrow()[0],
            TreeMove::new([[0]], TreePosition::new([], 2))
        );
        session.end(&table);
        settle(&ui).await;

        // 行は docs, src, main.rs, lib.rs, empty。empty を docs の上に止める。
        session.begin(&table, 4);
        finger(0, 0.5);
        assert_eq!(session.update(&table), UIDropOperation::Move);
        wait(&ui, "docs が開く", || tree.is_expanded(&[0])).await;
        session.perform_drop(&table);
        assert_eq!(
            moves.borrow()[1],
            TreeMove::new([[2]], TreePosition::new([0], 1))
        );
        session.end(&table);
        window.close();
        Ok(())
    }
}
