//! Linux: a `GtkLabel` in a `GtkBox` with a CSS class of this crate's.
//!
//! The host gives what it holds its whole area, so the outer `GtkBox` takes the room
//! and the colored one keeps its size inside it.
//!
//! The colors are libadwaita's named ones (`@success_bg_color` and the others), which
//! follow the appearance, the accent color and high contrast. Those are named rather
//! than read as CSS variables because the variables came only with libadwaita 1.6.

use std::cell::{Cell, RefCell};

use gtk::prelude::*;
use gtk::{gdk, glib, pango};
use naui::{Error, NativeHost, Result, Sizing};

use crate::{Look, Shape, Tone};

const CSS: &str = "
.naui-extras-tag, .naui-extras-badge, .naui-extras-dot { border: none; }
.naui-extras-tag { border-radius: 6px; padding: 1px 7px; min-height: 1.4em; font-size: 0.85em; font-weight: 500; }
.naui-extras-badge {
  border-radius: 999px; padding: 2px 3px;
  font-size: 0.8em; font-weight: 700; font-feature-settings: \"tnum\";
}
.naui-extras-dot { border-radius: 999px; min-width: 8px; min-height: 8px; }

.naui-extras-tag.naui-extras-neutral { background-color: alpha(currentColor, 0.1); }
.naui-extras-tag.naui-extras-accent { background-color: alpha(@accent_bg_color, 0.2); }
.naui-extras-tag.naui-extras-success { background-color: alpha(@success_bg_color, 0.2); }
.naui-extras-tag.naui-extras-warning { background-color: alpha(@warning_bg_color, 0.25); }
.naui-extras-tag.naui-extras-danger { background-color: alpha(@error_bg_color, 0.2); }

.naui-extras-badge.naui-extras-neutral, .naui-extras-dot.naui-extras-neutral {
  background-color: mix(@window_fg_color, @window_bg_color, 0.3); color: @window_bg_color;
}
.naui-extras-badge.naui-extras-accent, .naui-extras-dot.naui-extras-accent {
  background-color: @accent_bg_color; color: @accent_fg_color;
}
.naui-extras-badge.naui-extras-success, .naui-extras-dot.naui-extras-success {
  background-color: @success_bg_color; color: @success_fg_color;
}
.naui-extras-badge.naui-extras-warning, .naui-extras-dot.naui-extras-warning {
  background-color: @warning_bg_color; color: @warning_fg_color;
}
.naui-extras-badge.naui-extras-danger, .naui-extras-dot.naui-extras-danger {
  background-color: @error_bg_color; color: @error_fg_color;
}
";

thread_local! {
    /// Whether [`CSS`] has been given to the display.
    static STYLED: Cell<bool> = const { Cell::new(false) };
    /// How many errors GTK found in [`CSS`]. A name an older libadwaita does not have
    /// would leave a mark without its color.
    static CSS_ERRORS: Cell<u32> = const { Cell::new(0) };
}

/// Gives [`CSS`] to the display once.
fn ensure_style() {
    if STYLED.get() {
        return;
    }
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.connect_parsing_error(|_, section, error| {
        CSS_ERRORS.set(CSS_ERRORS.get() + 1);
        eprintln!("naui-extras: {} in the CSS at {section:?}", error.message());
    });
    provider.load_from_data(CSS);
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    STYLED.set(true);
}

fn shape_class(shape: Shape) -> &'static str {
    match shape {
        Shape::Tag => "naui-extras-tag",
        Shape::Badge => "naui-extras-badge",
        Shape::Dot => "naui-extras-dot",
    }
}

/// The names are this crate's own: libadwaita has `accent`, `success` and `warning`
/// classes, which color the text.
fn tone_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Neutral => "naui-extras-neutral",
        Tone::Accent => "naui-extras-accent",
        Tone::Success => "naui-extras-success",
        Tone::Warning => "naui-extras-warning",
        Tone::Danger => "naui-extras-danger",
    }
}

/// The padding of a badge in [`CSS`]: (left and right, top and bottom).
const BADGE_PADDING: (i32, i32) = (3, 2);

mod imp {
    use gtk::glib;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct BadgeLayout;

    #[glib::object_subclass]
    impl ObjectSubclass for BadgeLayout {
        const NAME: &'static str = "NauiExtrasBadgeLayout";
        type Type = super::BadgeLayout;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for BadgeLayout {}

    // ここでの大きさは CSS の余白を含まない。
    impl LayoutManagerImpl for BadgeLayout {
        fn measure(
            &self,
            badge: &gtk::Widget,
            orientation: gtk::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let Some(text) = badge.first_child() else {
                return (0, 0, -1, -1);
            };
            let measured = text.measure(orientation, for_size);
            if orientation == gtk::Orientation::Vertical {
                return measured;
            }
            let (min, natural, _, _) = measured;
            let (_, height, _, _) = text.measure(gtk::Orientation::Vertical, -1);
            let (x, y) = super::BADGE_PADDING;
            let least = height + 2 * y - 2 * x;
            (min.max(least), natural.max(least), -1, -1)
        }

        fn allocate(&self, badge: &gtk::Widget, width: i32, height: i32, baseline: i32) {
            if let Some(text) = badge.first_child() {
                text.allocate(width, height, baseline, None);
            }
        }
    }
}

glib::wrapper! {
    /// Lays out the label of a badge so that the badge is never narrower than it is
    /// high, whatever the font: one digit is round. CSS can only give a width in `em`,
    /// which is not the height of a line.
    pub struct BadgeLayout(ObjectSubclass<imp::BadgeLayout>)
        @extends gtk::LayoutManager;
}

/// The colored box.
struct Mark {
    shape: Shape,
    native: gtk::Box,
    /// The text. None in a dot.
    text: Option<gtk::Label>,
}

impl Mark {
    fn new(shape: Shape) -> Mark {
        // 役割は作るときにしか決められない。点は名前を読ませるために絵とする。
        let role = match shape {
            Shape::Dot => gtk::AccessibleRole::Img,
            _ => gtk::AccessibleRole::Generic,
        };
        let native = gtk::Box::builder()
            .accessible_role(role)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Center)
            .build();
        let text = (shape != Shape::Dot).then(|| {
            let text = gtk::Label::new(None);
            text.set_single_line_mode(true);
            text.set_hexpand(true);
            if shape == Shape::Tag {
                text.set_ellipsize(pango::EllipsizeMode::End);
            }
            native.append(&text);
            text
        });
        if shape == Shape::Badge {
            native.set_layout_manager(Some(glib::Object::new::<BadgeLayout>()));
        }
        Mark {
            shape,
            native,
            text,
        }
    }

    /// The widget assistive technology reads.
    fn accessible(&self) -> &gtk::Widget {
        match &self.text {
            Some(text) => text.upcast_ref(),
            None => self.native.upcast_ref(),
        }
    }

    fn show(&self, look: &Look) {
        self.native
            .set_css_classes(&[shape_class(look.shape), tone_class(look.tone)]);
        if let Some(text) = &self.text {
            text.set_text(&look.text);
        }
        // GtkLabel は、文字が変わったときに自分の名前として書き込む。消すと名前の無い
        // ものとして読まれるので、説明が無ければその文字へ戻す。
        let name = match &self.text {
            Some(_) => Some(look.label.as_ref().unwrap_or(&look.text)),
            None => look.label.as_ref(),
        };
        match name {
            Some(name) => self
                .accessible()
                .update_property(&[gtk::accessible::Property::Label(name)]),
            None => self
                .accessible()
                .reset_property(gtk::AccessibleProperty::Label),
        }
    }
}

pub(crate) struct Platform {
    outer: gtk::Box,
    mark: RefCell<Mark>,
    label: RefCell<Option<String>>,
}

impl Platform {
    pub(crate) fn new(host: &NativeHost, look: &Look) -> Result<Platform> {
        ensure_style();
        let outer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let mark = Mark::new(look.shape);
        outer.append(&mark.native);
        let platform = Platform {
            outer,
            mark: RefCell::new(mark),
            label: RefCell::new(None),
        };
        platform.show(host, look);
        if !host.backend().set_hosted_widget(Some(&platform.outer)) {
            return Err(Error::new(
                "make a tag or a badge",
                "the host did not take it",
            ));
        }
        Ok(platform)
    }

    pub(crate) fn show(&self, _host: &NativeHost, look: &Look) {
        if self.mark.borrow().shape != look.shape {
            let mark = Mark::new(look.shape);
            self.outer.append(&mark.native);
            let previous = self.mark.replace(mark);
            self.outer.remove(&previous.native);
        }
        self.mark.borrow().show(look);
        *self.label.borrow_mut() = look.label.clone();
    }

    pub(crate) fn sized(&self, _sizing: Sizing) {}

    pub(crate) fn mark_size(&self) -> (f64, f64) {
        // `width()` は CSS の余白を含まない。
        let mark = self.mark.borrow();
        mark.native
            .compute_bounds(&self.outer)
            .map_or((0.0, 0.0), |bounds| {
                (f64::from(bounds.width()), f64::from(bounds.height()))
            })
    }

    pub(crate) fn shown_text(&self) -> String {
        let mark = self.mark.borrow();
        mark.text
            .as_ref()
            .map(|text| text.text().to_string())
            .unwrap_or_default()
    }

    pub(crate) fn is_cut_off(&self) -> bool {
        let mark = self.mark.borrow();
        mark.text
            .as_ref()
            .is_some_and(|text| text.layout().is_ellipsized())
    }

    /// The CSS classes and the text color they give. GTK has no way to read the
    /// background color back.
    pub(crate) fn paint(&self) -> String {
        let mark = self.mark.borrow();
        format!(
            "{} with text in {}",
            mark.native.css_classes().join(" "),
            mark.native.color()
        )
    }

    /// How many errors GTK found in this crate's CSS.
    pub(crate) fn css_errors() -> u32 {
        CSS_ERRORS.get()
    }

    pub(crate) fn described_as(&self) -> Option<String> {
        self.label.borrow().clone()
    }

    /// Whether GTK gives assistive technology `name` as the name of the mark.
    pub(crate) fn is_named(&self, name: &str) -> bool {
        use glib::translate::{IntoGlib, ToGlibPtr};

        let mark = self.mark.borrow();
        let accessible = mark.accessible().upcast_ref::<gtk::Accessible>();
        let name = glib::GString::from(name);
        // 値まで読む束縛が無いので、GTK のテスト用の関数を直に呼ぶ。一致すれば NULL が返る。
        unsafe {
            let mismatch = gtk::ffi::gtk_test_accessible_check_property(
                accessible.to_glib_none().0,
                gtk::AccessibleProperty::Label.into_glib(),
                name.as_ptr(),
            );
            let matches = mismatch.is_null();
            glib::ffi::g_free(mismatch.cast());
            matches
        }
    }
}
