//! Dragging rows between widgets and out of the app.
//!
//! The rows of `List` and `Tree` are dragged with `UITableView`'s own drag and drop. The
//! data the app attaches stays in `naui_core` for as long as the drag lasts, and the
//! drag items carry only what other applications can take: the text and the files.
//!
//! Other widgets receive the data like files (see `file_drop`): the interaction on the
//! window asks which widget is under the finger. A table that takes drops is deeper, and
//! UIKit does not go on to the window when it refuses a place, so the table asks the
//! widgets around it instead ([`accepted_above`]).

use std::rc::Rc;

use naui_core::{active_drag_data, finish_active_drag, with_active_drag, DragData, DropSlot};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread as _, MainThreadMarker, MainThreadOnly as _};
use objc2_foundation::{
    NSArray, NSItemProvider, NSItemProviderRepresentationVisibility, NSString, NSURL,
};
use objc2_ui_kit::{UIDragItem, UIDropSession, UITextField, UITextView, UIView};

use crate::layout::RetainView as _;
use crate::view_data;

/// The closures of `on_drop`.
pub(crate) type DataDrop = DropSlot<()>;

/// The items of a drag of `rows` rows with `data`: one for each file, or a single one
/// without files. The first one carries the text. A drag with nothing for other
/// applications has an item for each row, which UIKit counts for the user; an item with
/// nothing in it would make other applications refuse the rest.
pub(crate) fn items(
    mtm: MainThreadMarker,
    data: Option<&DragData>,
    rows: usize,
) -> Retained<NSArray<UIDragItem>> {
    let files = data.map_or(&[][..], |data| &data.files[..]);
    let count = match data {
        Some(data) if data.is_for_other_apps() => files.len().max(1),
        _ => rows,
    };
    let items: Vec<_> = (0..count)
        .map(|nth| {
            let provider = files.get(nth).and_then(|path| {
                let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
                // SAFETY: URL を渡している。読めないファイルでは nil。
                let provider = unsafe {
                    NSItemProvider::initWithContentsOfURL(NSItemProvider::alloc(), Some(&url))
                }?;
                // 付けないと、受け取った側では「テキスト.txt」のような種類の名前になる。
                if let Some(name) = path.file_name() {
                    let name = NSString::from_str(&name.to_string_lossy());
                    provider.setSuggestedName(Some(&name));
                }
                Some(provider)
            });
            let provider = provider.unwrap_or_else(NSItemProvider::new);
            let text = data.and_then(|data| data.text.as_ref());
            if let Some(text) = text.filter(|_| nth == 0) {
                provider.registerObject_visibility(
                    ProtocolObject::from_ref(&*NSString::from_str(text)),
                    NSItemProviderRepresentationVisibility::All,
                );
            }
            UIDragItem::initWithItemProvider(UIDragItem::alloc(mtm), &provider)
        })
        .collect();
    NSArray::from_retained_slice(&items)
}

/// Whether `session` is a drag of rows with data, from this app. Such drags are not file
/// drops even when they carry files.
pub(crate) fn carries_rows(session: &ProtocolObject<dyn UIDropSession>) -> bool {
    session.localDragSession().is_some() && active_drag_data().is_some()
}

/// Lets the widget whose view is `view` take data (`on_drop`). Setting it again replaces
/// the previous closures.
pub(crate) fn set_handler(
    view: &UIView,
    accepts: impl Fn(&DragData) -> bool + 'static,
    mut f: impl FnMut(&DragData) + 'static,
) {
    let slot = Rc::new(DataDrop::default());
    slot.set(move |data, _| accepts(data), move |data, _| f(data));
    let previous = view_data::of(view).data_drop.replace(Some(slot));
    drop(previous);
}

/// The closures of the nearest widget from `view` outward that accepts `data`.
fn target_from(mut view: Option<Retained<UIView>>, data: &DragData) -> Option<Rc<DataDrop>> {
    while let Some(current) = view {
        let slot = view_data::existing(&current).and_then(|data| data.data_drop.borrow().clone());
        if let Some(slot) = slot.filter(|slot| slot.accepts(data, &())) {
            return Some(slot);
        }
        view = current.superview();
    }
    None
}

/// Whether a widget from `view` outward accepts the drag under way.
pub(crate) fn accepted_from(view: Option<Retained<UIView>>) -> bool {
    active_drag_data().is_some_and(|data| target_from(view, &data).is_some())
}

/// Drops the drag under way on the nearest widget from `view` outward that accepts it.
pub(crate) fn drop_from(view: Option<Retained<UIView>>) -> bool {
    let Some(data) = active_drag_data() else {
        return false;
    };
    let Some(slot) = target_from(view, &data) else {
        return false;
    };
    finish_active_drag();
    slot.deliver(&data, &())
}

/// Drops `data` onto the widget whose view is `view`. For `drop_data`.
pub(crate) fn drop_data(view: &UIView, data: &DragData) -> bool {
    // 入力欄への本物のドロップは文字として入り、`on_drop` へは届かない。
    if view.downcast_ref::<UITextField>().is_some() || view.downcast_ref::<UITextView>().is_some() {
        return false;
    }
    with_active_drag(data, || drop_from(Some(view.retain_view())))
}
