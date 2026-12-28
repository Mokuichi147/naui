//! Operations every widget has (show/hide / focus / tooltip).
//!
//! Showing and hiding switches the whole [`SizeBin`] placed in the parent. Hiding
//! only the content would leave the container's padding and size settings taking
//! up space. Focus and tooltips are attached to the content control.

use gtk::prelude::*;

use crate::bin::SizeBin;

pub(crate) fn set_visible(bin: &SizeBin, visible: bool) {
    bin.set_visible(visible);
}

pub(crate) fn is_visible(bin: &SizeBin) -> bool {
    bin.is_visible()
}

/// End focus before unparenting. GTK defers its own focus cleanup until painting;
/// reattaching the subtree in the same turn can otherwise keep the old focus.
pub(crate) fn clear_focus(widget: &impl IsA<gtk::Widget>) {
    let widget = widget.as_ref();
    if let Some(root) = widget.root() {
        if root
            .focus()
            .is_some_and(|focus| focus == *widget || focus.is_ancestor(widget))
        {
            root.set_focus(None::<&gtk::Widget>);
        }
    }
}

/// Moves keyboard focus here. `true` if it moved.
///
/// If the widget itself cannot take focus, focus moves to the first descendant
/// that can. It cannot move while not shown (before the window appears, or while
/// hidden).
pub(crate) fn request_focus(widget: &gtk::Widget) -> bool {
    if !widget.is_mapped() {
        return false;
    }
    grab_first(widget)
}

fn grab_first(widget: &gtk::Widget) -> bool {
    if !widget.is_visible() || !widget.is_sensitive() {
        return false;
    }
    if widget.grab_focus() {
        return true;
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if grab_first(&current) {
            return true;
        }
        child = current.next_sibling();
    }
    false
}

/// Moves the focus to the next or previous control of the window (`TabForward` or
/// `TabBackward`). `true` if it moved to another control.
///
/// This is what `GtkWindow`'s `move-focus` (Tab) calls. It wraps around at the ends by
/// itself, and an open dialog or popover keeps the focus inside.
pub(crate) fn move_focus(window: &gtk::Window, direction: gtk::DirectionType) -> bool {
    if !window.is_mapped() {
        return false;
    }
    let before = gtk::prelude::RootExt::focus(window);
    if let Some(content) = window.child() {
        finish_layout(&content, window.default_size());
    }
    // ポップオーバーは別のサーフェスなので、ウィンドウの配置には含まれない。
    let popover = before
        .as_ref()
        .and_then(|focus| focus.native())
        .and_downcast::<gtk::Popover>();
    if let Some(content) = popover.and_then(|popover| popover.child()) {
        finish_layout(&content, (0, 0));
    }
    window.child_focus(direction);
    let after = gtk::prelude::RootExt::focus(window);
    // 移れるものが 1 つだけなら同じところへ回り込む。戻り値は当てにせず見比べる。
    after.is_some() && after != before
}

/// Lays out `content` now if GTK has left that for the next frame, at the size it has,
/// or at `initial` before its first layout.
///
/// GTK orders the children of a `GtkBox` by where they are and passes over those not
/// past the focus, so a field added in this turn, still without a place, would be
/// skipped.
fn finish_layout(content: &gtk::Widget, initial: (i32, i32)) {
    let (width, height) = match (content.width(), content.height()) {
        (0, _) | (_, 0) => initial,
        size => size,
    };
    let width = width.max(content.measure(gtk::Orientation::Horizontal, -1).0);
    let height = height.max(content.measure(gtk::Orientation::Vertical, width).0);
    content.allocate(width, height, -1, None);
}

/// The description shown when the pointer hovers over it. `None` removes it.
pub(crate) fn set_tooltip(widget: &gtk::Widget, text: Option<&str>) {
    widget.set_tooltip_text(text);
}

/// The name reported to screen readers (`GTK_ACCESSIBLE_PROPERTY_LABEL`). `None`
/// removes it.
///
/// A `GtkButton` with text (toggles and links too) has `LABELLED_BY` set so that
/// it takes its name from the label inside. For names, `LABELLED_BY` takes
/// precedence over `LABEL` (the same as ARIA's aria-labelledby and aria-label), so
/// while a name is set that relation is removed, and when it is removed the
/// relation to the inner label is restored.
///
/// A `GtkLabel` itself keeps its text in `LABEL`, but writes it only when the text
/// changes, so removing the name writes the text back instead of leaving none. The same
/// write replaces a given name, which `Label` puts back after changing its text.
pub(crate) fn set_accessible_label(widget: &gtk::Widget, text: Option<&str>) {
    let label_child = widget
        .downcast_ref::<gtk::Button>()
        .and_then(|button| button.child())
        .filter(|child| child.is::<gtk::Label>());
    match text {
        Some(text) => {
            widget.update_property(&[gtk::accessible::Property::Label(text)]);
            if label_child.is_some() {
                widget.reset_relation(gtk::AccessibleRelation::LabelledBy);
            }
        }
        None => {
            match widget.downcast_ref::<gtk::Label>() {
                Some(label) => {
                    widget.update_property(&[gtk::accessible::Property::Label(&label.text())]);
                }
                None => widget.reset_property(gtk::AccessibleProperty::Label),
            }
            if let Some(child) = label_child {
                widget.update_relation(&[gtk::accessible::Relation::LabelledBy(&[
                    child.upcast_ref()
                ])]);
            }
        }
    }
}
