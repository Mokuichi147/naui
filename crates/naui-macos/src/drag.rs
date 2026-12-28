//! Dragging rows between widgets and out of the app.
//!
//! `List` and `Tree` are drag sources through the data source methods of `NSTableView`
//! and `NSOutlineView`. The data the app attaches stays in `naui_core` for as long as
//! the drag lasts. The pasteboard gets a marker ([`row_drag_type`]) by which naui's drop
//! targets recognize it, next to the text and the files other applications can take.
//!
//! Other widgets receive the data like files (see `file_drop`): the window registers for
//! the marker and asks which widget is under the pointer. A table that registered for
//! the marker itself is deeper, and AppKit does not go on to the window when it refuses,
//! so the table asks the widgets around it instead ([`accepted_above`]).

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use naui_core::{active_drag_data, finish_active_drag, with_active_drag, DragData, DropSlot};
use objc2::rc::{Retained, Weak};
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, Message};
use objc2_app_kit::{
    NSApplication, NSDragOperation, NSDraggingInfo, NSDraggingSession, NSPasteboard,
    NSPasteboardItem, NSPasteboardType, NSPasteboardTypeFileURL, NSPasteboardTypeString,
    NSPasteboardWriting, NSScrollView, NSTableView, NSTableViewDraggingDestinationFeedbackStyle,
    NSTextField, NSTextView, NSView, NSWindow,
};
use objc2_foundation::{NSArray, NSString, NSURL};

/// The pasteboard type that marks rows dragged from a widget of this app.
///
/// It names the process: rows from another app built with naui are to this one like a
/// drag from any other app, whose files go to `on_file_drop`.
pub(crate) fn row_drag_type() -> Retained<NSPasteboardType> {
    NSString::from_str(&format!("dev.naui.list-rows.{}", std::process::id()))
}

/// The data for the drag about to start.
///
/// AppKit asks for the pasteboard contents one row at a time, before it says that the
/// drag begins, while the app attaches one piece of data to all of them. So the answer
/// is kept while AppKit handles the same event.
pub(crate) struct Prepared<K>(RefCell<Option<(f64, K, Option<DragData>)>>);

impl<K> Default for Prepared<K> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<K: PartialEq + Clone> Prepared<K> {
    /// The data for `rows`, from `make` unless it was made for the same drag.
    pub(crate) fn data(
        &self,
        mtm: MainThreadMarker,
        rows: &K,
        make: impl FnOnce() -> Option<DragData>,
    ) -> Option<DragData> {
        let now = NSApplication::sharedApplication(mtm)
            .currentEvent()
            .map_or(0.0, |event| event.timestamp());
        if let Some((at, kept, data)) = &*self.0.borrow() {
            if *at == now && kept == rows {
                return data.clone();
            }
        }
        // アプリのコードを呼ぶ間は、何も借りない。
        let data = make();
        self.0.replace(Some((now, rows.clone(), data.clone())));
        data
    }

    pub(crate) fn clear(&self) {
        self.0.take();
    }
}

fn file_url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

/// What the `nth` of the dragged rows puts on the pasteboard: the marker, the text on
/// the first one, and one file each. [`match_files`] settles the difference.
pub(crate) fn writer(
    data: Option<&DragData>,
    nth: usize,
) -> Retained<ProtocolObject<dyn NSPasteboardWriting>> {
    let item = NSPasteboardItem::new();
    item.setString_forType(&NSString::from_str(&nth.to_string()), &row_drag_type());
    if let Some(data) = data {
        if let Some(text) = data.text.as_ref().filter(|_| nth == 0) {
            item.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
        }
        if let Some(url) = data
            .files
            .get(nth)
            .and_then(|path| file_url(path).absoluteString())
        {
            item.setString_forType(&url, unsafe { NSPasteboardTypeFileURL });
        }
    }
    ProtocolObject::from_retained(item)
}

/// Makes the pasteboard of a drag of `rows` rows carry one item for each file: adds the
/// files left over, or takes away the rows left over. The Finder refuses all of the
/// files when one item has none.
pub(crate) fn match_files(
    session: Option<&NSDraggingSession>,
    data: Option<&DragData>,
    rows: usize,
) {
    if let (Some(session), Some(data)) = (session, data) {
        match_files_on(&session.draggingPasteboard(), data, rows);
    }
}

fn match_files_on(pasteboard: &NSPasteboard, data: &DragData, rows: usize) {
    let files = data.files.len();
    if files > rows {
        write_files(pasteboard, data.files.get(rows..));
    } else if files > 0 && files < rows {
        let items: Vec<_> = (0..files).map(|nth| writer(Some(data), nth)).collect();
        pasteboard.clearContents();
        pasteboard.writeObjects(&NSArray::from_retained_slice(&items));
    }
}

fn write_files(pasteboard: &NSPasteboard, files: Option<&[std::path::PathBuf]>) {
    let urls: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = files
        .unwrap_or_default()
        .iter()
        .map(|path| ProtocolObject::from_retained(file_url(path)))
        .collect();
    if !urls.is_empty() {
        pasteboard.writeObjects(&NSArray::from_retained_slice(&urls));
    }
}

/// Lets the rows of `table` leave it: other applications get a copy, and the widgets of
/// this app may call it either.
pub(crate) fn allow_leaving(table: &NSTableView) {
    table.setDraggingSourceOperationMask_forLocal(NSDragOperation::Copy, false);
    table.setDraggingSourceOperationMask_forLocal(
        NSDragOperation::Move | NSDragOperation::Copy,
        true,
    );
}

/// Makes `table` a destination for dragged rows or not.
pub(crate) fn register(table: &NSTableView, takes_rows: bool) {
    if takes_rows {
        table.registerForDraggedTypes(&NSArray::from_retained_slice(&[row_drag_type()]));
    } else {
        table.unregisterDraggedTypes();
    }
}

/// Whether the drag started in this app.
pub(crate) fn is_local(info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
    info.draggingSource().is_some()
}

/// Shows where the rows land in `table`, or nothing when a widget around it takes them.
pub(crate) fn show_feedback(table: &NSTableView, lands_here: bool) {
    table.setDraggingDestinationFeedbackStyle(match lands_here {
        true => NSTableViewDraggingDestinationFeedbackStyle::Regular,
        false => NSTableViewDraggingDestinationFeedbackStyle::None,
    });
}

type Target = (Weak<NSView>, Rc<DropSlot<()>>);

thread_local! {
    /// The widgets that take data, with their closures.
    static TARGETS: RefCell<Vec<Target>> = const { RefCell::new(Vec::new()) };
}

/// Lets the widget whose view is `view` take data (`on_drop`). Setting it again replaces
/// the previous closures.
pub(crate) fn set_handler(
    view: &NSView,
    accepts: impl Fn(&DragData) -> bool + 'static,
    mut f: impl FnMut(&DragData) + 'static,
) {
    let slot = Rc::new(DropSlot::default());
    slot.set(
        move |data, _: &()| accepts(data),
        move |data, _: &()| f(data),
    );
    let removed: Vec<Target> = TARGETS.with(|targets| {
        let mut targets = targets.borrow_mut();
        let (kept, removed) = targets.drain(..).partition(|(weak, _): &Target| {
            weak.load()
                .is_some_and(|other| !std::ptr::eq(&*other, view))
        });
        *targets = kept;
        targets.push((Weak::from(view), slot));
        removed
    });
    // クロージャを手放すとアプリのコードが動きうるので、借用の外で行う。
    drop(removed);
}

fn slot_of(view: &NSView) -> Option<Rc<DropSlot<()>>> {
    TARGETS.with(|targets| {
        targets.borrow().iter().find_map(|(weak, slot)| {
            weak.load()
                .filter(|other| std::ptr::eq(&**other, view))
                .map(|_| slot.clone())
        })
    })
}

/// The closures of the nearest widget from `view` outward that accepts `data`.
fn target_from(mut view: Option<Retained<NSView>>, data: &DragData) -> Option<Rc<DropSlot<()>>> {
    while let Some(current) = view {
        if let Some(slot) = slot_of(&current).filter(|slot| slot.accepts(data, &())) {
            return Some(slot);
        }
        view = unsafe { current.superview() };
    }
    None
}

/// Drops the drag under way on the nearest widget from `view` outward that accepts it.
fn drop_from(view: Option<Retained<NSView>>) -> bool {
    let Some(data) = active_drag_data() else {
        return false;
    };
    let Some(slot) = target_from(view, &data) else {
        return false;
    };
    finish_active_drag();
    slot.deliver(&data, &())
}

/// Whether a widget around `view` accepts the drag under way, which `view` refused.
pub(crate) fn accepted_above(view: &NSView) -> bool {
    active_drag_data().is_some_and(|data| target_from(unsafe { view.superview() }, &data).is_some())
}

/// Passes a drop that `view` refused on to the widgets around it.
pub(crate) fn drop_above(view: &NSView) -> bool {
    drop_from(unsafe { view.superview() })
}

/// Drops `data` onto the widget whose view is `view`. For `drop_data`.
pub(crate) fn drop_data(view: &NSView, data: &DragData) -> bool {
    // 入力欄への本物のドロップは文字として入り、`on_drop` へは届かない。
    if is_text_field(view) {
        return false;
    }
    with_active_drag(data, || drop_from(Some(view.retain())))
}

fn is_text_field(view: &NSView) -> bool {
    if let Some(field) = view.downcast_ref::<NSTextField>() {
        return field.isEditable();
    }
    view.downcast_ref::<NSScrollView>()
        .and_then(|scroll| scroll.documentView())
        .is_some_and(|document| document.downcast_ref::<NSTextView>().is_some())
}

/// Whether the drag over a window is one of rows. Such drags are not file drops even
/// when they carry files.
pub(crate) fn carries_rows(info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
    let types = NSArray::from_retained_slice(&[row_drag_type()]);
    info.draggingPasteboard()
        .availableTypeFromArray(&types)
        .is_some()
}

/// The window's answer to `draggingEntered:` / `draggingUpdated:` for a drag of rows.
pub(crate) fn operation(
    window: &NSWindow,
    info: &ProtocolObject<dyn NSDraggingInfo>,
) -> NSDragOperation {
    let accepted = is_local(info)
        && active_drag_data().is_some_and(|data| {
            target_from(crate::file_drop::view_under(window, info), &data).is_some()
        });
    match accepted {
        true => NSDragOperation::Move,
        false => NSDragOperation::None,
    }
}

/// The window's `performDragOperation:` for a drag of rows.
pub(crate) fn perform(window: &NSWindow, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
    is_local(info) && drop_from(crate::file_drop::view_under(window, info))
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::ClassType;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// テストは並列に動くが、ペーストボードは複数のスレッドから同時に使えず、ときどき
    /// AppKit の例外でプロセスごと落ちる。使う間はこれを持つ。
    fn pasteboard_lock() -> MutexGuard<'static, ()> {
        static LOCK: Mutex<()> = Mutex::new(());
        LOCK.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The text and the files of a drag as other applications read them.
    #[test]
    fn pasteboard_holds_the_text_once_and_every_file() {
        let _lock = pasteboard_lock();
        let data =
            DragData::new()
                .text("行")
                .files(["/tmp/一 つ.txt", "/tmp/二.txt", "/tmp/三.txt"]);
        let pasteboard = NSPasteboard::pasteboardWithUniqueName();
        pasteboard.clearContents();
        let rows = [writer(Some(&data), 0), writer(Some(&data), 1)];
        assert!(pasteboard.writeObjects(&NSArray::from_retained_slice(&rows)));
        match_files_on(&pasteboard, &data, 2);

        let items = pasteboard.pasteboardItems().expect("中身");
        let read = |kind: &NSPasteboardType| -> Vec<String> {
            items
                .iter()
                .filter_map(|item| item.stringForType(kind))
                .map(|text| text.to_string())
                .collect()
        };
        assert_eq!(read(unsafe { NSPasteboardTypeString }), ["行"]);
        assert_eq!(read(&row_drag_type()).len(), 2);
        let classes = NSArray::from_slice(&[NSURL::class()]);
        let urls =
            unsafe { pasteboard.readObjectsForClasses_options(&classes, None) }.expect("ファイル");
        let paths: Vec<String> = urls
            .iter()
            .filter_map(|url| url.downcast::<NSURL>().ok()?.path())
            .map(|path| path.to_string())
            .collect();
        assert_eq!(paths, ["/tmp/一 つ.txt", "/tmp/二.txt", "/tmp/三.txt"]);
    }
    /// The Finder refuses a drag in which any item has no file.
    #[test]
    fn rows_without_a_file_leave_no_item() {
        let _lock = pasteboard_lock();
        let items_of = |data: &DragData| -> Vec<(bool, bool)> {
            let pasteboard = NSPasteboard::pasteboardWithUniqueName();
            pasteboard.clearContents();
            let rows: Vec<_> = (0..3).map(|nth| writer(Some(data), nth)).collect();
            assert!(pasteboard.writeObjects(&NSArray::from_retained_slice(&rows)));
            match_files_on(&pasteboard, data, 3);
            let has = |item: &NSPasteboardItem, kind: &NSPasteboardType| {
                item.stringForType(kind).is_some()
            };
            let items = pasteboard.pasteboardItems().expect("中身");
            items
                .iter()
                .map(|item| {
                    assert!(has(&item, &row_drag_type()), "naui の目印は残る");
                    let text = has(&item, unsafe { NSPasteboardTypeString });
                    (text, has(&item, unsafe { NSPasteboardTypeFileURL }))
                })
                .collect()
        };
        let data = DragData::new().text("行");
        assert_eq!(
            items_of(&data),
            [(true, false), (false, false), (false, false)]
        );
        let data = data.files(["/tmp/a.txt", "/tmp/b.txt"]);
        assert_eq!(items_of(&data), [(true, true), (false, true)]);
    }
}
