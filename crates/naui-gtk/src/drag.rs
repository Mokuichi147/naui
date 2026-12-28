//! Dragging rows between widgets and out of the app (`GtkDragSource` /
//! `GtkDropTarget`).
//!
//! The rows of `List` and `Tree` are the drag sources. The data the app attaches stays
//! in `naui_core` for as long as the drag lasts, and the drag itself carries
//! [`RowDrag`], a type that exists only in this process, so that naui's drop targets
//! recognize it, next to the text and the files other applications can take.
//!
//! GTK offers a drag to every widget under the pointer from the inside out, and the
//! first that accepts it gets the drop, even if it refuses the place it lands on in the
//! end. `List` and `Tree` can only tell at the drop, so they pass what they refuse on to
//! the widgets around them ([`drop_above`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib, graphene};
use naui_core::{active_drag_data, drag_scroll_speed, finish_active_drag, DragData, DropSlot};

/// The mark of a drag of rows. It is a boxed type that exists only in this process, so
/// drags from other apps never carry it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, glib::Boxed)]
#[boxed_type(name = "NauiListRowDrag")]
pub(crate) struct RowDrag;

/// The name of the drop target of `on_drop`, so that it can be found again.
const CONTROLLER_NAME: &str = "naui-data-drop";

thread_local! {
    /// The source of the drag under way. Its row may leave the window of built rows
    /// while the list scrolls under the drag, and GTK still has to tell the source that
    /// the drag ended.
    static SOURCE: RefCell<Option<gtk::DragSource>> = const { RefCell::new(None) };
}

/// What a drag of rows offers, and how it may be dropped.
fn content_of(data: Option<&DragData>) -> (gdk::ContentProvider, gdk::DragAction) {
    let mut contents = vec![gdk::ContentProvider::for_value(&RowDrag.to_value())];
    let Some(data) = data.filter(|data| data.is_for_other_apps()) else {
        return (contents.remove(0), gdk::DragAction::MOVE);
    };
    if let Some(text) = &data.text {
        contents.push(gdk::ContentProvider::for_value(&text.to_value()));
    }
    if !data.files.is_empty() {
        let files: Vec<gio::File> = data.files.iter().map(gio::File::for_path).collect();
        let files = gdk::FileList::from_array(&files);
        contents.push(gdk::ContentProvider::for_value(&files.to_value()));
    }
    // 移動を許すと、ファイルマネージャーが元のファイルを動かしてしまう。
    (
        gdk::ContentProvider::new_union(&contents),
        gdk::DragAction::COPY,
    )
}

/// The drag source of a row. `begin` starts the drag of the row and returns its data
/// (`None` inside for one that only reorders), or refuses it.
pub(crate) fn row_source(
    begin: impl Fn(&gtk::ListBoxRow) -> Option<Option<DragData>> + 'static,
    ended: impl Fn() + 'static,
) -> gtk::DragSource {
    let source = gtk::DragSource::new();
    source.connect_prepare(move |source, _, _| {
        let row = source.widget().and_downcast::<gtk::ListBoxRow>()?;
        let (content, actions) = content_of(begin(&row)?.as_ref());
        source.set_actions(actions);
        Some(content)
    });
    // つかんだ行の見た目をそのままドラッグの絵にする。
    source.connect_drag_begin(|source, _| {
        if let Some(row) = source.widget() {
            let paintable = gtk::WidgetPaintable::new(Some(&row));
            source.set_icon(Some(&paintable), 0, 0);
        }
        SOURCE.replace(Some(source.clone()));
    });
    source.connect_drag_end(move |_, _, _| {
        ended();
        // シグナルの途中で最後の参照を手放さない。
        glib::idle_add_local_once(|| {
            let source = SOURCE.take();
            // その間に次のドラッグが始まっていたら、持ち続ける。
            if let Some(source) = source.filter(|source| source.drag().is_some()) {
                SOURCE.replace(Some(source));
            }
        });
    });
    source
}

/// A drop target for rows dragged from naui widgets of this app.
pub(crate) fn row_target() -> gtk::DropTarget {
    gtk::DropTarget::new(
        RowDrag::static_type(),
        gdk::DragAction::MOVE | gdk::DragAction::COPY,
    )
}

/// Whether `drop` is a drag of rows from this app.
pub(crate) fn carries_rows(drop: &gdk::Drop) -> bool {
    drop.formats().contains_type(RowDrag::static_type())
}

/// The action with which `target` takes the drag over it. Both mean the same to naui;
/// the source allows only one of them ([`content_of`]).
pub(crate) fn action_for(target: &gtk::DropTarget) -> gdk::DragAction {
    match target.current_drop() {
        Some(drop) if !drop.actions().contains(gdk::DragAction::MOVE) => gdk::DragAction::COPY,
        _ => gdk::DragAction::MOVE,
    }
}

/// Lets `widget` take data dragged from the rows of this app (`on_drop`). Setting it
/// again replaces the previous closures.
pub(crate) fn set_handler(
    widget: &impl IsA<gtk::Widget>,
    accepts: impl Fn(&DragData) -> bool + 'static,
    mut f: impl FnMut(&DragData) + 'static,
) {
    let widget = widget.as_ref();
    if let Some(previous) = target_of(widget) {
        widget.remove_controller(&previous);
    }
    let slot = Rc::new(DropSlot::<()>::default());
    slot.set(move |data, _| accepts(data), move |data, _| f(data));
    let target = row_target();
    target.set_name(Some(CONTROLLER_NAME));
    // 受けないデータはここで断る。受けてから断ると、外側の受け取り手へ回らない。
    target.connect_accept({
        let slot = slot.clone();
        move |_, drop| {
            carries_rows(drop) && active_drag_data().is_some_and(|data| slot.accepts(&data, &()))
        }
    });
    target.connect_motion(|target, _, _| action_for(target));
    target.connect_drop(move |_, _, _, _| {
        let Some(data) = active_drag_data().filter(|data| slot.accepts(data, &())) else {
            return false;
        };
        finish_active_drag();
        slot.deliver(&data, &())
    });
    widget.add_controller(target);
}

/// The `on_drop` target on `widget`.
fn target_of(widget: &gtk::Widget) -> Option<gtk::DropTarget> {
    let controllers = widget.observe_controllers();
    (0..controllers.n_items())
        .filter_map(|i| controllers.item(i))
        .filter_map(|object| object.downcast::<gtk::DropTarget>().ok())
        .find(|controller| controller.name().as_deref() == Some(CONTROLLER_NAME))
}

/// Drops the drag under way on `widget`, or else on the nearest ancestor whose `on_drop`
/// accepts it, by emitting `drop` on the target a real drop reaches. Whether one took it.
fn drop_from(widget: Option<gtk::Widget>) -> bool {
    std::iter::successors(widget, |widget| widget.parent()).any(|widget| {
        target_of(&widget).is_some_and(|target| {
            // シグナルの引数は、値そのものを包んだ GValue。
            let value = glib::BoxedValue(RowDrag.to_value());
            let (x, y) = (
                f64::from(widget.width()) / 2.0,
                f64::from(widget.height()) / 2.0,
            );
            target.emit_by_name::<bool>("drop", &[&value, &x, &y])
        })
    })
}

/// Passes a drop that `widget` refused on to the widgets around it.
pub(crate) fn drop_above(widget: &impl IsA<gtk::Widget>) -> bool {
    drop_from(widget.as_ref().parent())
}

/// Drops `data` onto `bin` for `drop_data`. Whether something took it.
pub(crate) fn drop_data(bin: &gtk::Widget, data: &DragData) -> bool {
    // 入力欄への本物のドロップは文字として入り、`on_drop` へは届かない。
    let is_text =
        |widget: &gtk::Widget| widget.is::<gtk::Editable>() || widget.is::<gtk::TextView>();
    if bin.first_child().is_some_and(|child| is_text(&child)) {
        return false;
    }
    naui_core::with_active_drag(data, || drop_from(Some(bin.clone())))
}

/// Adds the style showing where a drop lands, once per display.
///
/// `GtkListBox` has nothing that marks a gap between rows (`drag_highlight_row` frames a
/// whole row, which reads as dropping onto it), so naui draws only the line, and the
/// frame of a row that receives items, in libadwaita's accent color.
pub(crate) fn install_drop_style(widget: &impl IsA<gtk::Widget>) {
    thread_local! {
        static INSTALLED: RefCell<Vec<gdk::Display>> = const { RefCell::new(Vec::new()) };
    }
    let display = widget.as_ref().display();
    INSTALLED.with(|installed| {
        let mut installed = installed.borrow_mut();
        if installed.contains(&display) {
            return;
        }
        let provider = gtk::CssProvider::new();
        provider.load_from_data(&drop_style());
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        installed.push(display);
    });
}

/// The class of a row that receives the dropped items.
pub(crate) const DROP_INTO: &str = "naui-drop-into";

/// The deepest level a line is indented to. Deeper ones are drawn at this one.
const DEEPEST_LINE: usize = 32;

/// The class that draws a line at the top (or bottom) of a row, indented for an item
/// `level` deep.
pub(crate) fn line_class(level: usize, at_bottom: bool) -> String {
    let edge = if at_bottom { "after" } else { "before" };
    format!("naui-tree-drop-{edge}-{}", level.min(DEEPEST_LINE))
}

fn drop_style() -> String {
    let mut css = String::from(
        "row.naui-drop-before { box-shadow: inset 0 2px @accent_bg_color; }\
         row.naui-drop-after { box-shadow: inset 0 -2px @accent_bg_color; }\
         row.naui-drop-into { box-shadow: inset 0 0 0 2px @accent_bg_color; }",
    );
    // 影は行の幅いっぱいにしか引けないので、字下げした線は背景の画像をずらして引く。
    for level in 1..=DEEPEST_LINE {
        let start = crate::tree::text_start(level);
        for (at_bottom, y) in [(false, "0"), (true, "100%")] {
            for (direction, x) in [("ltr", start), ("rtl", -start)] {
                css += &format!(
                    "row.{}:dir({direction}) {{ \
                     background-image: linear-gradient(@accent_bg_color, @accent_bg_color); \
                     background-repeat: no-repeat; background-size: 100% 2px; \
                     background-position: {x}px {y}; }}",
                    line_class(level, at_bottom)
                );
            }
        }
    }
    css
}

/// Scrolls a list while a drag is held near its top or bottom edge, which GTK does not
/// do.
#[derive(Default)]
pub(crate) struct EdgeScroll {
    /// Logical pixels per second. 0 stops it.
    speed: Cell<f64>,
    running: Cell<bool>,
    /// Where the pointer is, in the scroller's coordinates.
    pointer: Cell<(f64, f64)>,
}

impl EdgeScroll {
    /// The drag is at `x`, `y` of `content`, which is inside `scroller`. `moved` is
    /// called with the pointer's new place in `content` each time it scrolled.
    pub(crate) fn update(
        self: &Rc<Self>,
        scroller: &gtk::ScrolledWindow,
        content: &gtk::ListBox,
        (x, y): (f64, f64),
        moved: impl Fn(f64, f64) + 'static,
    ) {
        let point = graphene::Point::new(x as f32, y as f32);
        let Some(point) = content.compute_point(scroller, &point) else {
            return;
        };
        let pointer = (f64::from(point.x()), f64::from(point.y()));
        self.pointer.set(pointer);
        self.speed
            .set(drag_scroll_speed(pointer.1, f64::from(scroller.height())));
        if self.speed.get() == 0.0 || self.running.replace(true) {
            return;
        }
        let state = self.clone();
        let content = content.downgrade();
        let previous = Cell::new(None);
        scroller.add_tick_callback(move |scroller, clock| {
            let speed = state.speed.get();
            let Some(content) = content.upgrade().filter(|_| speed != 0.0) else {
                state.running.set(false);
                return glib::ControlFlow::Break;
            };
            let now = clock.frame_time();
            let elapsed = previous.replace(Some(now)).map_or(0, |then| now - then);
            let adjustment = scroller.vadjustment();
            let before = adjustment.value();
            // 止まっていたフレームの分まで一度に送らない。
            adjustment.set_value(before + speed * (elapsed as f64 / 1e6).min(0.1));
            if adjustment.value() != before {
                let (x, y) = state.pointer.get();
                let point = graphene::Point::new(x as f32, y as f32);
                if let Some(point) = scroller.compute_point(&content, &point) {
                    moved(f64::from(point.x()), f64::from(point.y()));
                }
            }
            glib::ControlFlow::Continue
        });
    }

    pub(crate) fn stop(&self) {
        self.speed.set(0.0);
    }
}
