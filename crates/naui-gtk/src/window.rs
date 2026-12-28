//! A top-level window (`AdwApplicationWindow`).
//!
//! Unlike `GtkApplicationWindow`, `AdwApplicationWindow` **has no default title
//! bar**. The minimize, maximize and close buttons are provided by `AdwHeaderBar`,
//! so instead of inserting the content directly, the header bar goes in the top row
//! of an `AdwToolbarView` and the app's content in the bottom row.
//!
//! The bottom row is further wrapped in an `AdwToastOverlay`. A
//! [`Toast`](crate::Toast) is added here and overlaps below the header bar, on top
//! of the app's content (the GNOME convention).
//!
//! When a [`Sidebar`] is attached, the window's content becomes a `GtkPaned`, and
//! the `AdwToolbarView` above moves to its right pane. The left pane holds the
//! sidebar's own header bar and list.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;
use naui_core::{
    ActiveHandler, CloseHandler, CloseResponse, PrintJob, Result, StateHandler, Theme,
    WindowPlacement, WindowState,
};

use crate::callback::Notifier;

use crate::menu_bar::MenuBar;
use crate::sidebar::Sidebar;
use crate::toolbar::Toolbar;
use crate::widgets::Widget;

pub(crate) struct WindowInner {
    native: adw::ApplicationWindow,
    /// The container for the app's content and the toasts that overlap it.
    overlay: adw::ToastOverlay,
    /// The container for the top row (header bar and menu bar) and the bottom row (the
    /// app's content).
    view: adw::ToolbarView,
    /// The title and the minimize, maximize and close buttons.
    header: adw::HeaderBar,
    child: RefCell<Option<Box<dyn Widget>>>,
    /// The toolbar inserted into the header bar. Kept alive along with its handlers.
    toolbar: RefCell<Option<Toolbar>>,
    /// The menu bar inserted below the header bar. Kept alive along with its handlers.
    menu_bar: RefCell<Option<MenuBar>>,
    /// The attached sidebar. Kept alive along with its handlers.
    sidebar: RefCell<Option<Sidebar>>,
    on_close_request: CloseHandler,
    on_resize: Notifier<(f64, f64)>,
    /// The [`Window::size`] last reported (or the initial one). Not called for the same
    /// size.
    last_size: Cell<(f64, f64)>,
    /// The frame clock's `after-paint`, which compares the content size after each
    /// paint.
    after_paint: RefCell<Option<(gtk::gdk::FrameClock, glib::SignalHandlerId)>>,
    /// In the middle of naui's [`Window::close`]. GTK4 emits `close-request` even when
    /// closed from code, so no confirmation is asked then.
    closing: Cell<bool>,
    /// The content size to apply on the first [`Window::show`]. It starts as the width
    /// and height given to `ui.window` and is replaced by `set_size` before showing.
    /// Emptied once shown.
    initial_size: Cell<Option<(f64, f64)>>,
    /// The window's CSS frame ([`Window::frame_size`]) last measured in the normal
    /// state, or last added to the default size. The frame may differ while maximized
    /// (window style classes change), so converting the default size (the normal size)
    /// back to content uses this one.
    normal_frame: Cell<Option<(f64, f64)>>,
    /// The content size given to [`Window::set_size`] while out of the normal frame
    /// (or waiting for the compositor to respond to maximizing or fullscreen),
    /// requested again when coming back from out of it. X11 window managers return to
    /// the size they remembered from before maximizing and ignore the default size
    /// changed meanwhile. Kept while in the normal frame (a response may still come
    /// late), and dropped once the size there changes from it (the user resized).
    restore_size: Cell<Option<(f64, f64)>>,
    /// It came back to the normal frame while waiting for another maximize or
    /// fullscreen request, so `restore_size` is applied once that wait ends.
    restore_due: Cell<bool>,
    /// Whether [`Window::report_state`] last saw it out of the normal frame.
    was_out_of_frame: Cell<bool>,
    /// The content size being refitted ([`Window::fit_after_layout`]).
    fit: Cell<Option<Fit>>,
    /// A per-frame callback for refitting is attached.
    fitting: Cell<bool>,
    on_active_change: ActiveHandler,
    on_state_change: StateHandler,
    /// Whether [`Window::show`] has ever been called. `set_state` before showing is
    /// remembered and applied when shown.
    shown: Cell<bool>,
    /// The state requested before showing.
    initial_state: Cell<WindowState>,
    /// The state requested before showing, for which the compositor's first state has
    /// not arrived yet. [`Window::state`] returns this meanwhile (on Wayland the surface
    /// state right after showing is empty, so reading it would look like it went back
    /// to `Normal`). Minimizing is the exception: no compositor honors it when
    /// requested before showing, so it is applied after the first state arrives.
    pending_state: Cell<Option<WindowState>>,
    /// Minimization was requested with [`Window::set_state`] and restoring has not
    /// been requested yet. On Wayland, minimization does not show up in `state`, so
    /// this is the clue used when restoring.
    minimize_requested: Cell<bool>,
    /// Maximization was requested, has not shown up in the compositor's state yet, and
    /// restoring has not been requested either. `is_maximized` does not change until
    /// the compositor responds, so this is the clue for withdrawing it when another
    /// request comes before the response.
    maximize_requested: Cell<bool>,
    /// Fullscreen was requested, has not shown up in the compositor's state yet, and
    /// leaving it has not been requested either.
    fullscreen_requested: Cell<bool>,
    /// Counts maximize and fullscreen requests, so that the wait for a response
    /// ([`Window::await_state_response`]) only gives up on the latest one.
    state_requests: Cell<u32>,
    /// The state to apply after leaving fullscreen has finished. Some compositors
    /// ignore a maximize request while fullscreen, so fullscreen is left first.
    after_fullscreen: Cell<Option<WindowState>>,
    /// The `notify::state` of the `GdkToplevel` watched for state changes. The surface
    /// is recreated on every realize, so it is reattached each time.
    state_handler: RefCell<Option<(gtk::gdk::Surface, glib::SignalHandlerId)>>,
}

/// The state of an in-progress refit of the content size.
#[derive(Clone, Copy)]
struct Fit {
    /// The content size requested.
    target: (f64, f64),
    /// The number of frames since the default size was last requested.
    ticks: u32,
    /// The time (microseconds) of the frame the refit started at. Set on the first
    /// frame.
    started: Option<i64>,
}

/// The number of frames from requesting the default size until measuring the
/// rearranged content. It is laid out in the frame after the request, so it is
/// measured in the frame after that.
const FIT_SETTLE_TICKS: u32 = 2;
/// The number of frames after which the same value is requested again if the
/// requested size has not been reached.
const FIT_RETRY_TICKS: u32 = 6;
/// How long (microseconds) before giving up on refitting. Limited to right after
/// showing so that it does not keep fighting the user's resizing.
const FIT_LIMIT_US: i64 = 1_000_000;
/// How long (milliseconds) to wait for the compositor to respond to a maximize or
/// fullscreen request. Window managers that refuse it (or none at all, as in CI's
/// Xvfb) never respond, so after this it is taken as ignored.
const STATE_RESPONSE_LIMIT_MS: u64 = 1000;

/// A top-level window.
///
/// Create it inside the callback passed to `run`. The framework (`GtkApplication`)
/// keeps a reference to it, so dropping the return value does not close it.
#[derive(Clone)]
pub struct Window(Rc<WindowInner>);

/// A weak reference for referring to a window from event handlers without holding
/// it strongly.
#[derive(Clone)]
pub struct WeakWindow(Weak<WindowInner>);

impl WeakWindow {
    pub fn upgrade(&self) -> Option<Window> {
        self.0.upgrade().map(Window)
    }
}

impl Window {
    pub(crate) fn new(app: &adw::Application, title: &str, width: f64, height: f64) -> Self {
        // 既定の大きさはヘッダーバーを含むウィンドウ全体なので、中身の
        // 大きさから決め直す (下の `apply_default_size`)。
        let native = adw::ApplicationWindow::builder()
            .application(app)
            .title(title)
            .build();

        // ヘッダーバーは自分でタイトルを描かず、ウィンドウの `title` を映す。
        let header = adw::HeaderBar::new();
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        // GTK4 は既定でははみ出した中身を切り取らない。窓より中身が大きいとき
        // (縮めすぎたとき) に、ウィンドウの外へ描かれてしまうのを止める。
        view.set_overflow(gtk::Overflow::Hidden);
        // アプリの中身は、トーストを重ねられる入れ物ごしに置く。
        let overlay = adw::ToastOverlay::new();
        view.set_content(Some(&overlay));
        native.set_content(Some(&view));
        // `on_key_down` の受け口。通知先が無いあいだは素通りする。
        crate::keys::install(&native);
        // `on_focus_change` の見張り。
        crate::focus::install(&native);
        crate::app_icon::install(&native);

        let this = Self(Rc::new(WindowInner {
            native,
            overlay,
            view,
            header,
            child: RefCell::new(None),
            toolbar: RefCell::new(None),
            menu_bar: RefCell::new(None),
            sidebar: RefCell::new(None),
            on_close_request: CloseHandler::default(),
            on_resize: Notifier::default(),
            last_size: Cell::new((f64::from(to_px(width)), f64::from(to_px(height)))),
            after_paint: RefCell::new(None),
            closing: Cell::new(false),
            initial_size: Cell::new(None),
            normal_frame: Cell::new(None),
            restore_size: Cell::new(None),
            restore_due: Cell::new(false),
            was_out_of_frame: Cell::new(false),
            fit: Cell::new(None),
            fitting: Cell::new(false),
            on_active_change: ActiveHandler::default(),
            on_state_change: StateHandler::default(),
            shown: Cell::new(false),
            initial_state: Cell::new(WindowState::Normal),
            pending_state: Cell::new(None),
            minimize_requested: Cell::new(false),
            maximize_requested: Cell::new(false),
            fullscreen_requested: Cell::new(false),
            state_requests: Cell::new(0),
            after_fullscreen: Cell::new(None),
            state_handler: RefCell::new(None),
        }));
        this.observe();
        this.apply_default_size((width.max(0.0), height.max(0.0)));
        this.0
            .initial_size
            .set(Some((width.max(0.0), height.max(0.0))));
        this
    }

    /// Sets the window's default size so that the content becomes `size`.
    ///
    /// GTK4's default size is for the whole window (excluding the shadow), including
    /// the header bar and menu bar strips and the window's own border, so those are
    /// added. The strip heights may be estimates, so when it affects what is shown,
    /// the actual size after layout is checked with
    /// [`fit_after_layout`](Self::fit_after_layout).
    fn apply_default_size(&self, size: (f64, f64)) {
        let (width, height) = self.default_size_for(size);
        self.0.native.set_default_size(width, height);
    }

    /// The window's default size needed to make the content `(width, height)`.
    ///
    /// Remembers the frame it added, so that [`placement`](Self::placement) subtracts
    /// the same one when converting the default size back.
    fn default_size_for(&self, (width, height): (f64, f64)) -> (i32, i32) {
        let bars = self.top_bars_height();
        let (frame_width, frame_height) = self.normal_frame_size();
        if self.0.native.is_realized() {
            self.0.normal_frame.set(Some((frame_width, frame_height)));
        }
        (
            to_px(width + frame_width),
            to_px(height + bars + frame_height),
        )
    }

    /// The width and height of the window's own CSS frame (padding and border).
    ///
    /// The default size is the window's border box, and the content is laid out inside
    /// it. On X11 without a compositor, `solid-csd` padding is added instead of a
    /// shadow (5px on every side in Adwaita). This class is added on realize, so
    /// before layout it is read from CSS if realized, and taken as 0 before that.
    fn frame_size(&self) -> (f64, f64) {
        let native = &self.0.native;
        let (width, height) = (native.width(), native.height());
        if width <= 0 || height <= 0 {
            if !native.is_realized() {
                return (0.0, 0.0);
            }
            // CSS の枠を読む API は GtkStyleContext にしか無い。
            #[allow(deprecated)]
            let (padding, border) = {
                let style = native.style_context();
                (style.padding(), style.border())
            };
            let sum = |a: i16, b: i16, c: i16, d: i16| {
                f64::from(i32::from(a) + i32::from(b) + i32::from(c) + i32::from(d)).max(0.0)
            };
            return (
                sum(
                    padding.left(),
                    padding.right(),
                    border.left(),
                    border.right(),
                ),
                sum(
                    padding.top(),
                    padding.bottom(),
                    border.top(),
                    border.bottom(),
                ),
            );
        }
        native.compute_bounds(native).map_or((0.0, 0.0), |bounds| {
            (
                (f64::from(bounds.width()) - f64::from(width)).max(0.0),
                (f64::from(bounds.height()) - f64::from(height)).max(0.0),
            )
        })
    }

    /// The window's CSS frame in the normal state. While out of it (see
    /// [`out_of_normal_frame`](Self::out_of_normal_frame)), the one last measured in
    /// the normal state.
    fn normal_frame_size(&self) -> (f64, f64) {
        match self.0.normal_frame.get() {
            Some(frame) if self.out_of_normal_frame() => frame,
            _ => self.frame_size(),
        }
    }

    /// The height of the top strips (header bar and menu bar).
    ///
    /// Once laid out, it is the difference between the heights of the window's content
    /// and the `AdwToastOverlay`. A menu bar just attached while shown is not laid out
    /// yet, so its measured height is added (right after detaching, or right after the
    /// toolbar changes the header bar's height, the old height remains until it is
    /// laid out again). Before layout, it is an estimate from measuring each strip
    /// (which comes out low before CSS applies).
    fn top_bars_height(&self) -> f64 {
        let content = self
            .0
            .native
            .content()
            .map_or(0, |content| content.height());
        let overlay = self.0.overlay.height();
        let menu_bar: Option<gtk::Widget> = self
            .0
            .menu_bar
            .borrow()
            .as_ref()
            .map(|menu_bar| menu_bar.mount().upcast());
        if content > 0 && overlay > 0 {
            let unplaced = menu_bar
                .filter(|bar| bar.height() <= 0)
                .map_or(0, |bar| bar.measure(gtk::Orientation::Vertical, -1).1);
            return f64::from((content - overlay).max(0) + unplaced.max(0));
        }
        let header: gtk::Widget = self.0.header.clone().upcast();
        let bars = std::iter::once(header)
            .chain(menu_bar)
            .map(|bar| bar.measure(gtk::Orientation::Vertical, -1).1)
            .sum::<i32>();
        f64::from(bars.max(0))
    }

    /// Refits using the actual size after layout until the content becomes `target`.
    ///
    /// The strip heights added to the default size are estimates before layout and
    /// right after strips are attached or detached, so they can be off. Also, on
    /// Wayland, a size requested right after showing can be overwritten by a
    /// compositor configure that arrives later (with the old size). GTK4 has no
    /// notification that the size has settled, so it measures every frame, requests
    /// again if the strip heights differ, and if the requested size is not reached,
    /// waits a while and requests the same value again. It gives up after
    /// [`FIT_LIMIT_US`].
    fn fit_after_layout(&self, target: (f64, f64)) {
        self.0.fit.set(Some(Fit {
            target,
            ticks: 0,
            started: None,
        }));
        // 呼び出しが付いていれば、それが新しい大きさを拾う。
        if self.0.fitting.replace(true) {
            return;
        }
        let weak = Rc::downgrade(&self.0);
        self.0.native.add_tick_callback(move |_, clock| {
            let Some(inner) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let window = Window(inner);
            if window.step_fit(clock.frame_time()) {
                glib::ControlFlow::Continue
            } else {
                window.0.fitting.set(false);
                glib::ControlFlow::Break
            }
        });
    }

    /// Advances the refit by one frame. `true` to continue.
    fn step_fit(&self, now: i64) -> bool {
        let Some(mut fit) = self.0.fit.take() else {
            return false;
        };
        let native = &self.0.native;
        let started = *fit.started.get_or_insert(now);
        // 最大化・全画面の間はウィンドウの大きさを頼めない。
        if now - started > FIT_LIMIT_US || native.is_maximized() || native.is_fullscreen() {
            return false;
        }
        fit.ticks += 1;
        if fit.ticks < FIT_SETTLE_TICKS || self.0.overlay.height() <= 0 {
            self.0.fit.set(Some(fit));
            return true;
        }
        let (width, height) = (to_px(fit.target.0), to_px(fit.target.1));
        if self.size() == (f64::from(width), f64::from(height)) {
            return false;
        }
        let want = self.default_size_for(fit.target);
        if native.default_size() != want {
            native.set_default_size(want.0, want.1);
            fit.ticks = 0;
        } else if fit.ticks >= FIT_RETRY_TICKS {
            // X11 の GDK は前に計算したのと同じ大きさを送り直さない
            // (最大化の返事を待つ間に頼んだ大きさが、そのまま残っていることがある)。
            // 1px ずらして頼み、次の確かめで頼んだ値へ戻す。
            native.set_default_size(want.0 + 1, want.1);
            fit.ticks = 0;
        }
        self.0.fit.set(Some(fit));
        true
    }

    fn observe(&self) {
        let weak = Rc::downgrade(&self.0);
        self.0.native.connect_close_request(move |_| {
            let Some(inner) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if inner.closing.get() || inner.on_close_request.ask() == CloseResponse::Close {
                glib::Propagation::Proceed
            } else {
                glib::Propagation::Stop
            }
        });
        let weak = Rc::downgrade(&self.0);
        self.0.native.connect_is_active_notify(move |_| {
            if let Some(inner) = weak.upgrade() {
                Window(inner).report_active_soon();
            }
        });
        // 閉じた窓に `is-active` の変化が届くとは限らないので、出入りでも読み直す。
        let weak = Rc::downgrade(&self.0);
        self.0.native.connect_map(move |_| {
            if let Some(inner) = weak.upgrade() {
                Window(inner).report_active_soon();
            }
        });
        let weak = Rc::downgrade(&self.0);
        self.0.native.connect_unmap(move |_| {
            if let Some(inner) = weak.upgrade() {
                Window(inner).report_active_soon();
            }
        });
        // 中身の大きさが配られるのはレイアウトの中なので、描き終わった後に
        // 比べる。利用者のドラッグ・最大化・画面端へのスナップ・`set_size`・
        // メニューバーやサイドバーの付け外しのどれで変わっても届く。
        // (`default-width` は最大化やスナップでは変わらず、変わった直後には
        // まだ中身へ配られていないので、それを合図にはしない。)
        let weak = Rc::downgrade(&self.0);
        self.0.native.connect_realize(move |native| {
            let Some(clock) = native.frame_clock() else {
                return;
            };
            let weak = weak.clone();
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let handler = clock.connect_after_paint({
                let weak = weak.clone();
                move |_| {
                    if let Some(inner) = weak.upgrade() {
                        Window(inner).report_size();
                    }
                }
            });
            if let Some((old, id)) = inner.after_paint.replace(Some((clock, handler))) {
                old.disconnect(id);
            }
            // 最大化・最小化・全画面は、どれもコンポジタから届く面の状態に出る。
            if let Some(surface) = native.surface() {
                let weak = weak.clone();
                let handler = surface.connect_notify_local(Some("state"), move |_, _| {
                    if let Some(inner) = weak.upgrade() {
                        Window(inner).report_state();
                    }
                });
                if let Some((old, id)) = inner.state_handler.replace(Some((surface, handler))) {
                    old.disconnect(id);
                }
            }
        });
        let weak = Rc::downgrade(&self.0);
        self.0.native.connect_unrealize(move |_| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            if let Some((clock, id)) = inner.after_paint.take() {
                clock.disconnect(id);
            }
            if let Some((surface, id)) = inner.state_handler.take() {
                surface.disconnect(id);
            }
        });
        // 画面に出ていないウィンドウは描かれないので、`set_size` で指定した
        // 大きさ (= `size`) をループを 1 周させてから知らせる。出ているときは
        // まだ前の大きさを返すので、ここでは何も起きず、描いた後に届く。
        for property in ["default-width", "default-height"] {
            let weak = Rc::downgrade(&self.0);
            self.0
                .native
                .connect_notify_local(Some(property), move |_, _| {
                    let weak = weak.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(inner) = weak.upgrade() {
                            Window(inner).report_size();
                        }
                    });
                });
        }
    }

    /// Calls `on_resize` if the current [`size`](Self::size) differs from the one last
    /// reported.
    fn report_size(&self) {
        if self.0.shown.get() && self.0.overlay.height() > 0 && !self.out_of_normal_frame() {
            self.0.normal_frame.set(Some(self.frame_size()));
        }
        let size = self.size();
        // 通常の枠で (返事待ちでも合わせ直し中でもなく) 覚えた大きさから
        // 変わったなら、利用者が変えたので、後の復元へ持ち越さない。
        if let Some(restore) = self.0.restore_size.get() {
            let restore = (f64::from(to_px(restore.0)), f64::from(to_px(restore.1)));
            if self.0.overlay.height() > 0
                && size != restore
                && !self.leaving_normal_frame()
                && !self.0.restore_due.get()
                && !self.0.fitting.get()
            {
                self.0.restore_size.set(None);
            }
        }
        if self.0.last_size.replace(size) != size {
            self.0.on_resize.emit(size);
        }
    }

    /// Confirmation when the user tries to close the window.
    ///
    /// Returning [`CloseResponse::KeepOpen`] keeps it open (to ask for confirmation
    /// when there are unsaved changes, for example). Not called for
    /// [`close`](Self::close) from code.
    pub fn on_close_request(&self, f: impl FnMut() -> CloseResponse + 'static) {
        self.0.on_close_request.set(f);
    }

    /// Tries to close it the way the user does with its close button (for tests and
    /// automation): `gtk_window_close` without marking it as closed from code, so
    /// `close-request` asks [`on_close_request`](Self::on_close_request) first, and it
    /// closes unless the answer is [`CloseResponse::KeepOpen`]. Synchronous.
    pub fn request_close(&self) {
        self.0.native.close();
    }

    /// The size of the content area (width, height) in logical pixels, excluding the
    /// header bar and menu bar. With a sidebar attached, it includes the sidebar's
    /// width, as on the other platforms.
    ///
    /// Before it is on screen, this is the size given to `ui.window` or
    /// [`set_size`](Self::set_size).
    pub fn size(&self) -> (f64, f64) {
        if let Some(size) = self.0.initial_size.get() {
            return size;
        }
        let width = self.0.native.content().map_or(0, |content| content.width());
        let height = self.0.overlay.height();
        if width > 0 && height > 0 {
            return (f64::from(width), f64::from(height));
        }
        self.content_for_default_size(self.frame_size())
    }

    /// The content size the window's default size makes, given the window's CSS
    /// `frame` (the reverse of [`default_size_for`](Self::default_size_for)).
    fn content_for_default_size(&self, (frame_width, frame_height): (f64, f64)) -> (f64, f64) {
        let (width, height) = self.0.native.default_size();
        let bars = self.top_bars_height();
        (
            (f64::from(width.max(0)) - frame_width).max(0.0),
            (f64::from(height.max(0)) - bars - frame_height).max(0.0),
        )
    }

    /// Whether the window is not in its normal frame: maximized, minimized, fullscreen
    /// (including a request waiting for the compositor) or tiled to a screen edge.
    fn out_of_normal_frame(&self) -> bool {
        use gtk::gdk::ToplevelState;
        let tiled = ToplevelState::TILED
            | ToplevelState::TOP_TILED
            | ToplevelState::RIGHT_TILED
            | ToplevelState::BOTTOM_TILED
            | ToplevelState::LEFT_TILED;
        self.state() != WindowState::Normal
            || self
                .toplevel()
                .is_some_and(|toplevel| toplevel.state().intersects(tiled))
    }

    /// [`out_of_normal_frame`](Self::out_of_normal_frame), or maximizing or fullscreen
    /// was requested and the compositor has not responded yet.
    fn leaving_normal_frame(&self) -> bool {
        self.out_of_normal_frame()
            || self.0.maximize_requested.get()
            || self.0.fullscreen_requested.get()
    }

    /// The size and state to save, and to show it in next time. **The position is
    /// always `None`** (see [`position`](Self::position)).
    ///
    /// The size is that of the normal state. GTK4 keeps the size from before
    /// maximizing, going fullscreen or tiling as the window's default size, so while
    /// in one of those it is converted from there. The size given to `set_size` there
    /// (or while waiting for the compositor to respond to maximizing or fullscreen)
    /// is reported as is. A minimized window reports the state it returns to
    /// (maximized if it was maximized, as far as X11 tells).
    pub fn placement(&self) -> WindowPlacement {
        let restore = self
            .0
            .restore_size
            .get()
            .filter(|_| self.leaving_normal_frame() || self.0.restore_due.get());
        let size = match (self.0.initial_size.get(), restore) {
            (Some(size), _) | (None, Some(size)) => size,
            (None, None) if self.out_of_normal_frame() => {
                self.content_for_default_size(self.normal_frame_size())
            }
            (None, None) => self.size(),
        };
        WindowPlacement {
            size,
            position: None,
            state: self.state_to_restore(),
        }
    }

    /// [`state`](Self::state), with minimized replaced by the state it returns to.
    fn state_to_restore(&self) -> WindowState {
        let state = self.state();
        if state != WindowState::Minimized {
            return state;
        }
        let Some(flags) = self.toplevel().map(|toplevel| toplevel.state()) else {
            return WindowState::Normal;
        };
        use gtk::gdk::ToplevelState;
        WindowState::from_flags(
            false,
            flags.contains(ToplevelState::FULLSCREEN),
            flags.contains(ToplevelState::MAXIMIZED),
        )
    }

    /// Applies a saved [`placement`](Self::placement): the size, then the state. **The
    /// position is ignored** (see [`set_position`](Self::set_position)).
    ///
    /// While maximized or in fullscreen, the size becomes the one for returning to
    /// normal (GTK4's default size), as with [`set_size`](Self::set_size).
    pub fn set_placement(&self, placement: &WindowPlacement) {
        let (width, height) = placement.size;
        self.set_size(width, height);
        self.set_state(placement.state);
    }

    /// The position of the window's top-left corner. **It cannot be obtained on Linux,
    /// so this is always `None`.**
    ///
    /// GTK4 has no API to read or move a window's position. On Wayland there is no
    /// mechanism at all for an app to know its window's position (the compositor
    /// decides placement), and GTK4 dropped it on X11 too to match.
    pub fn position(&self) -> Option<(f64, f64)> {
        None
    }

    /// Moves the window. **Does nothing on Linux** (see [`position`](Self::position)).
    pub fn set_position(&self, x: f64, y: f64) {
        let _ = (x, y);
    }

    /// The current display state.
    ///
    /// Reads the surface state delivered by the compositor (`GdkToplevelState`).
    /// Before it is shown, and after showing until the compositor's first state
    /// arrives, it is the state requested with [`set_state`](Self::set_state) (the
    /// default is [`WindowState::Normal`]).
    ///
    /// **Wayland has no way to know about minimization**, so minimizing does not make
    /// it [`WindowState::Minimized`] (it returns the state from before it was put
    /// away).
    pub fn state(&self) -> WindowState {
        if !self.0.shown.get() {
            return self.0.initial_state.get();
        }
        let native = &self.0.native;
        match self.toplevel() {
            Some(toplevel) => {
                use gtk::gdk::ToplevelState;
                let state = toplevel.state();
                // 何も届いていない面の状態は空。そこで読むと頼んだ状態が
                // `Normal` に戻って見えるので、頼んだ状態のままにしておく。
                if state.is_empty() {
                    if let Some(pending) = self.0.pending_state.get() {
                        return pending;
                    }
                }
                WindowState::from_flags(
                    state.contains(ToplevelState::MINIMIZED),
                    state.contains(ToplevelState::FULLSCREEN),
                    state.contains(ToplevelState::MAXIMIZED),
                )
            }
            None => WindowState::from_flags(false, native.is_fullscreen(), native.is_maximized()),
        }
    }

    /// The window's surface (`GdkToplevel`), if realized.
    fn toplevel(&self) -> Option<gtk::gdk::Toplevel> {
        self.0
            .native
            .surface()
            .and_then(|surface| surface.dynamic_cast::<gtk::gdk::Toplevel>().ok())
    }

    /// Changes the display state. When called before it is shown, it is applied when
    /// shown.
    ///
    /// | Requested state | GTK4 |
    /// | --- | --- |
    /// | `Normal` | `unfullscreen` / `unmaximize` / `unminimize` and `present` |
    /// | `Maximized` | `maximize` |
    /// | `Minimized` | `minimize` |
    /// | `Fullscreen` | `fullscreen` |
    ///
    /// All of these are requests to the compositor, and `state` changes only after the
    /// compositor responds ([`on_state_change`](Self::on_state_change) is called when
    /// it changes). When moving from fullscreen to another state, it is applied after
    /// leaving fullscreen has finished. When restoring from minimized, `present` is
    /// requested in addition to `unminimize` to bring it to the front (X11 window
    /// managers sometimes do not restore it with `unminimize` alone). **On Wayland,
    /// restoring from minimized is not guaranteed** (there is no mechanism for it, and
    /// whether `present` is honored is up to the compositor).
    ///
    /// If you request again before the compositor responds, the unanswered request is
    /// withdrawn before the next one, so you end up in the last state requested.
    ///
    /// Minimizing before showing is the one exception: window managers ignore it when
    /// requested before showing, so it is applied after the window is shown and the
    /// compositor's first state arrives (it appears on screen for a moment).
    pub fn set_state(&self, state: WindowState) {
        if !self.0.shown.get() {
            self.0.initial_state.set(state);
            return;
        }
        // 表示する前の頼みより、後から頼まれた状態を優先する。
        self.0.pending_state.set(None);
        self.apply_state(state);
    }

    fn apply_state(&self, target: WindowState) {
        let native = &self.0.native;
        if target == WindowState::Minimized {
            self.0.minimize_requested.set(true);
        } else if self.0.minimize_requested.replace(false) || self.state() == WindowState::Minimized
        {
            native.unminimize();
            native.present();
        }
        if target != WindowState::Fullscreen {
            if native.is_fullscreen() {
                self.0.after_fullscreen.set(Some(target));
                self.0.fullscreen_requested.set(false);
                native.unfullscreen();
                return;
            }
            // 頼んだ全画面にコンポジタがまだ応えていなければ、応える前に
            // 取り消す (頼みは順に届くので、出終わりを待たずに次を頼める)。
            if self.0.fullscreen_requested.replace(false) {
                native.unfullscreen();
            }
        }
        self.0.after_fullscreen.set(None);
        match target {
            WindowState::Normal => {
                if self.0.maximize_requested.replace(false) || native.is_maximized() {
                    native.unmaximize();
                }
            }
            WindowState::Maximized => {
                self.0.maximize_requested.set(true);
                native.maximize();
                self.await_state_response();
            }
            WindowState::Minimized => native.minimize(),
            WindowState::Fullscreen => {
                self.0.fullscreen_requested.set(true);
                native.fullscreen();
                self.await_state_response();
            }
        }
        // 返事待ちを取り消して通常の枠のままなら、待っていた大きさを当てる。
        if self.0.restore_due.get() {
            self.apply_restore_size();
        }
    }

    /// Stops waiting for the maximize or fullscreen request just made after
    /// [`STATE_RESPONSE_LIMIT_MS`]: by then the compositor has responded, or it is
    /// taken as ignored (window managers that refuse it never respond, and a request
    /// for the state it is already in gets no response either). A `restore_size` that
    /// was waiting on it is applied then. Otherwise `restore_size` is left as is: the
    /// size is already applied by `set_size`'s refit, and if the response comes late,
    /// coming back from it still returns to that size.
    fn await_state_response(&self) {
        let request = self.0.state_requests.get().wrapping_add(1);
        self.0.state_requests.set(request);
        let weak = Rc::downgrade(&self.0);
        glib::timeout_add_local_once(
            std::time::Duration::from_millis(STATE_RESPONSE_LIMIT_MS),
            move || {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let window = Window(inner);
                if window.0.state_requests.get() != request {
                    return;
                }
                window.0.maximize_requested.set(false);
                window.0.fullscreen_requested.set(false);
                if window.0.restore_due.get() {
                    window.apply_restore_size();
                }
            },
        );
    }

    /// Notified when the display state changes. Receives the new
    /// [`state`](Self::state).
    ///
    /// Called both for user actions (header bar buttons, snapping to a screen edge and
    /// so on) and for [`set_state`](Self::set_state).
    pub fn on_state_change(&self, f: impl FnMut(WindowState) + 'static) {
        self.0.on_state_change.set(f);
    }

    /// Whether this is the window the user is working in: shown, and in front of the
    /// app's other windows and of other apps.
    ///
    /// Reads `gtk_window_is_active`. A `Dialog` and a `Sheet` are drawn inside the
    /// window, so it stays active under them. A file dialog and the color picker's dialog
    /// are windows of their own.
    pub fn is_active(&self) -> bool {
        self.is_visible()
            && self
                .0
                .on_active_change
                .resolve(|| self.0.native.is_mapped() && GtkWindowExt::is_active(&self.0.native))
    }

    /// Notified when the window becomes active (`true`) or inactive (`false`). Receives
    /// the new [`is_active`](Self::is_active).
    ///
    /// It arrives on the event loop's next turn, so the window may be closed from inside
    /// it. Closing an active window notifies `false` too.
    pub fn on_active_change(&self, f: impl FnMut(bool) + 'static) {
        self.0.on_active_change.set(f);
    }

    /// Makes the window active or inactive whatever the platform says, from now on.
    /// For tests and automation.
    pub fn simulate_active(&self, active: bool) {
        self.0.on_active_change.simulate(active);
        self.report_active_soon();
    }

    /// Reports the activity once the main loop is idle.
    fn report_active_soon(&self) {
        if !self.0.on_active_change.schedule() {
            return;
        }
        let weak = self.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(window) = weak.upgrade() {
                window.0.on_active_change.report(window.is_active());
            }
        });
    }

    /// Calls `on_state_change` if the current state differs from the one last
    /// reported.
    ///
    /// When the compositor's first state arrives, a minimize requested before showing
    /// is applied. When leaving fullscreen has finished, the state requested after it
    /// is applied.
    fn report_state(&self) {
        if !self.0.shown.get() {
            return;
        }
        let arrived = self
            .toplevel()
            .is_some_and(|toplevel| !toplevel.state().is_empty());
        if arrived && self.0.pending_state.take() == Some(WindowState::Minimized) {
            self.apply_state(WindowState::Minimized);
        }
        // コンポジタが応えた頼みは、ここからは面の状態で分かる。
        if let Some(toplevel) = self.toplevel() {
            use gtk::gdk::ToplevelState;
            let flags = toplevel.state();
            if flags.contains(ToplevelState::MAXIMIZED) {
                self.0.maximize_requested.set(false);
            }
            if flags.contains(ToplevelState::FULLSCREEN) {
                self.0.fullscreen_requested.set(false);
            }
        }
        let state = self.state();
        self.0.on_state_change.update(state);
        if state != WindowState::Fullscreen {
            if let Some(next) = self.0.after_fullscreen.take() {
                self.apply_state(next);
            }
        }
        // 通常の枠の外から戻ったときだけ、その間に頼まれた大きさを頼み直す。
        let out = self.out_of_normal_frame();
        if self.0.was_out_of_frame.replace(out) && !out {
            self.apply_restore_size();
        }
    }

    /// Requests `restore_size` again, back in the normal frame. While still waiting
    /// for another maximize or fullscreen request, it is applied once that wait ends.
    fn apply_restore_size(&self) {
        if self.out_of_normal_frame() {
            return;
        }
        if self.leaving_normal_frame() {
            self.0.restore_due.set(true);
            return;
        }
        self.0.restore_due.set(false);
        if let Some(size) = self.0.restore_size.take() {
            self.apply_default_size(size);
            self.fit_after_layout(size);
        }
    }

    /// Whether the user can resize the window by dragging its edges. `true` by default.
    pub fn is_resizable(&self) -> bool {
        self.0.native.is_resizable()
    }

    /// Decides whether the user can resize the window.
    ///
    /// Uses `gtk_window_set_resizable`. Turning it off also removes the header bar's
    /// maximize button. [`set_size`](Self::set_size) works either way.
    pub fn set_resizable(&self, resizable: bool) {
        self.0.native.set_resizable(resizable);
    }

    /// Notified when the size changes. Receives the new [`size`](Self::size).
    pub fn on_resize(&self, f: impl FnMut((f64, f64)) + 'static) {
        self.0.on_resize.set(f);
    }

    /// Called with the files dropped onto the window from a file manager or another
    /// app.
    ///
    /// A widget under the pointer with its own `on_file_drop` takes the drop
    /// instead. Text fields take dropped files as text themselves, so drops onto them
    /// do not arrive. Only files with a local path are passed. Setting it again
    /// replaces the previous closure.
    pub fn on_file_drop(&self, f: impl FnMut(&[naui_core::FileEntry]) + 'static) {
        crate::file_drop::set_handler(&self.0.native, f);
    }

    /// Drops `files` onto the window where no widget takes them, the way the user
    /// drops files from a file manager (for tests and automation): naui's
    /// `GtkDropTarget` on the window gets `drop`, so
    /// [`on_file_drop`](Self::on_file_drop) is called with `files` as given. Nothing
    /// happens if `files` is empty or the window has no `on_file_drop`.
    pub fn drop_files(&self, files: &[naui_core::FileEntry]) {
        crate::file_drop::drop_onto(self.0.native.upcast_ref(), files);
    }

    /// The corresponding GTK4 window. Public as a backend-specific escape hatch.
    pub fn native_window(&self) -> adw::ApplicationWindow {
        self.0.native.clone()
    }

    /// The header bar with the title and the minimize, maximize and close buttons.
    ///
    /// Public as a backend-specific escape hatch.
    pub fn native_header_bar(&self) -> adw::HeaderBar {
        self.0.header.clone()
    }

    /// The `AdwToastOverlay` toasts overlap in.
    ///
    /// Public as a backend-specific escape hatch.
    pub fn native_toast_overlay(&self) -> adw::ToastOverlay {
        self.0.overlay.clone()
    }

    pub fn downgrade(&self) -> WeakWindow {
        WeakWindow(Rc::downgrade(&self.0))
    }

    /// Notified of keys pressed inside this window.
    ///
    /// Keys for which the focused widget's `on_key_down` returned `Continue` arrive
    /// here. Returning `Handled` keeps the key from reaching the widget. Keys pressed
    /// while an IME is composing are not delivered.
    pub fn on_key_down(
        &self,
        f: impl FnMut(&naui_core::KeyEvent) -> naui_core::EventResponse + 'static,
    ) {
        crate::keys::set_window_handler(self.0.native.upcast_ref(), f);
    }

    /// Runs `f` when `shortcut` is pressed while this window has keyboard focus.
    /// Giving the same shortcut again replaces the closure.
    ///
    /// The widgets around the focus (their `on_key_down` and shortcuts) and this
    /// window's `on_key_down` come first, and the menu bar comes after. A shortcut
    /// that fires takes the key, so neither the focused control nor the menu bar gets
    /// it. Invalid shortcuts never fire.
    pub fn on_shortcut(&self, shortcut: naui_core::Shortcut, f: impl FnMut() + 'static) {
        crate::keys::set_window_shortcut(self.0.native.upcast_ref(), shortcut, f);
    }

    /// Removes a shortcut given with [`on_shortcut`](Self::on_shortcut). Nothing
    /// happens if it was not given.
    pub fn remove_shortcut(&self, shortcut: naui_core::Shortcut) {
        crate::keys::remove_window_shortcut(self.0.native.upcast_ref(), shortcut);
    }

    /// Delivers `event` as a key pressed in this window, starting from the widget
    /// that has keyboard focus: the `on_key_down`s and shortcuts in naui's order,
    /// then the menu bar's shortcuts. `Handled` if one of them took it. For tests and
    /// automation.
    ///
    /// The key does not reach the focused control (no text is typed), and keys are
    /// not delivered while an IME is composing.
    pub fn send_key(&self, event: &naui_core::KeyEvent) -> naui_core::EventResponse {
        if crate::keys::dispatch(self.0.native.upcast_ref(), event)
            == naui_core::EventResponse::Handled
        {
            return naui_core::EventResponse::Handled;
        }
        let menu_bar = self.0.menu_bar.borrow().clone();
        if menu_bar.is_some_and(|menu_bar| menu_bar.press_shortcut(event)) {
            naui_core::EventResponse::Handled
        } else {
            naui_core::EventResponse::Continue
        }
    }

    /// Moves the focus to the next control in the Tab order, the way Tab does.
    /// `true` if it moved to another control.
    ///
    /// Calls `gtk_widget_child_focus` on the window, which is what GTK's own Tab
    /// binding does.
    pub fn focus_next(&self) -> bool {
        crate::interaction::move_focus(self.0.native.upcast_ref(), gtk::DirectionType::TabForward)
    }

    /// Moves the focus to the previous control in the Tab order, the way Shift + Tab
    /// does. `true` if it moved to another control.
    pub fn focus_previous(&self) -> bool {
        crate::interaction::move_focus(self.0.native.upcast_ref(), gtk::DirectionType::TabBackward)
    }

    pub fn set_title(&self, title: &str) {
        self.0.native.set_title(Some(title));
    }

    pub fn title(&self) -> String {
        self.0
            .native
            .title()
            .map(|t| t.to_string())
            .unwrap_or_default()
    }

    /// The minimum size the user can shrink it to (content width, height). The units
    /// are the same as [`set_size`](Self::set_size).
    ///
    /// Prevents the layout from breaking when it is made too small.
    ///
    /// A GTK4 window never shrinks below its content's minimum size, so the minimum is
    /// set on the content container (the header bar is added on top of that). While a
    /// sidebar is attached, the minimum width applies to the pane right of the sidebar
    /// (it stops at a width larger by the sidebar's width).
    pub fn set_min_size(&self, width: f64, height: f64) {
        self.0
            .overlay
            .set_size_request(to_px(width.max(0.0)), to_px(height.max(0.0)));
    }

    /// Changes the size of the content area. The units and extent are the same as
    /// [`size`](Self::size), excluding the header bar and menu bar (the same as the
    /// other platforms).
    ///
    /// GTK4's `set_default_size` takes the size of the whole window, so the heights of
    /// the header bar and menu bar strips are added. When called before it is on
    /// screen, it is shown at this size. While maximized, in fullscreen or tiled, the
    /// window keeps its frame and this becomes the size it returns to (GTK4 uses the
    /// default size when it leaves those states; X11 window managers return to the
    /// size from before, so it is requested again once back in the normal frame).
    pub fn set_size(&self, width: f64, height: f64) {
        let size = (width.max(0.0), height.max(0.0));
        self.apply_default_size(size);
        if self.0.initial_size.get().is_some() {
            // 表示するときに `show` が合わせる。
            self.0.initial_size.set(Some(size));
        } else {
            // 通常の枠の外 (と、そこへ出る頼みの返事待ち) では、通常の枠へ
            // 戻ったときに `report_state` が頼み直す。
            let leaving = self.leaving_normal_frame();
            self.0.restore_size.set(leaving.then_some(size));
            if !leaving {
                self.0.restore_due.set(false);
            }
            // 帯を付け外した直後は、足した帯の高さが前のままなので、
            // 並び直した後の実寸で確かめる。最大化などが当たればそこで止まり、
            // コンポジタが頼みに応えなければこちらで合う。
            self.fit_after_layout(size);
        }
    }

    /// Replaces the window's content.
    ///
    /// A widget still in another container is refused, as GTK refuses it, and the
    /// previous content stays.
    pub fn set_child(&self, child: &dyn Widget) {
        let bin = child.size_bin();
        let previous = self.0.child.borrow().as_ref().map(|child| child.size_bin());
        let mine = previous.as_ref() == Some(&bin);
        if crate::handover::refuses(&bin, mine, "Window::set_child") {
            return;
        }
        if let Some(previous) = previous {
            if previous != bin {
                crate::interaction::clear_focus(&previous);
            }
        }
        // ウィンドウの中身は、他のバックエンドと同じく窓いっぱいに広がる。
        bin.fill_parent();
        // ヘッダーバーの下が、アプリの中身の置き場になる。
        // 直接ではなく、トーストを重ねる入れ物ごしに入れる。
        self.0.overlay.set_child(Some(&bin));
        *self.0.child.borrow_mut() = Some(child.boxed_clone());
    }

    /// The sidebar attached to the left of the window. Each call replaces it.
    ///
    /// The window's content is replaced with a `GtkPaned`, and the previous content
    /// (header bar, menu bar, child) moves to the pane on its right.
    pub fn set_sidebar(&self, sidebar: &Sidebar) {
        self.clear_sidebar();
        let paned = sidebar.native_paned();
        self.0.native.set_content(None::<&gtk::Widget>);
        paned.set_end_child(Some(&self.0.view));
        self.0.native.set_content(Some(&paned));
        *self.0.sidebar.borrow_mut() = Some(sidebar.clone());
        self.mount_header_start();
        sidebar.set_content_header(Some(&self.0.header));
    }

    /// Removes the attached sidebar. Does nothing if none is attached.
    ///
    /// The content of the right pane goes back to being the window's content.
    pub fn clear_sidebar(&self) {
        let Some(old) = self.0.sidebar.borrow_mut().take() else {
            return;
        };
        let paned = old.native_paned();
        self.0.native.set_content(None::<&gtk::Widget>);
        paned.set_end_child(None::<&gtk::Widget>);
        self.0.native.set_content(Some(&self.0.view));
        let slot = old.content_slot();
        if slot.parent().is_some() {
            self.0.header.remove(&slot);
        }
        old.set_content_header(None);
    }

    /// Reorders the left side of the header bar as: the sidebar button's slot, then the
    /// toolbar.
    ///
    /// The slot holds the sidebar button only while the sidebar is collapsed.
    /// `pack_start` keeps appending, so whatever was attached first is removed before
    /// reordering (the slot is always at the left end).
    fn mount_header_start(&self) {
        let sidebar = self.0.sidebar.borrow().clone();
        let toolbar = self.0.toolbar.borrow().clone();
        if let Some(sidebar) = &sidebar {
            let slot = sidebar.content_slot();
            if slot.parent().is_some() {
                self.0.header.remove(&slot);
            }
        }
        if let Some(toolbar) = &toolbar {
            let mount = toolbar.mount();
            if mount.parent().is_some() {
                self.0.header.remove(&mount);
            }
        }
        if let Some(sidebar) = &sidebar {
            self.0.header.pack_start(&sidebar.content_slot());
        }
        if let Some(toolbar) = &toolbar {
            self.0.header.pack_start(&toolbar.mount());
        }
    }

    /// The toolbar attached to the top of the window. Each call replaces it.
    ///
    /// Following GNOME conventions, items are laid out on the left side of the header
    /// bar.
    pub fn set_toolbar(&self, toolbar: &Toolbar) {
        self.clear_toolbar();
        *self.0.toolbar.borrow_mut() = Some(toolbar.clone());
        self.mount_header_start();
    }

    /// Removes the attached toolbar. Does nothing if none is attached.
    pub fn clear_toolbar(&self) {
        if let Some(old) = self.0.toolbar.borrow_mut().take() {
            self.0.header.remove(&old.mount());
        }
    }

    /// The menu bar attached to the top of the window. Each call replaces it.
    ///
    /// The `GtkPopoverMenuBar` goes below the header bar. Item actions are added as a
    /// group of window actions, so accelerators (shortcuts) registered with the
    /// `GtkApplication` work without opening the menu.
    pub fn set_menu_bar(&self, menu_bar: &MenuBar) {
        self.clear_menu_bar();
        self.0.view.add_top_bar(&menu_bar.mount());
        self.0
            .native
            .insert_action_group(&menu_bar.group(), Some(&menu_bar.action_group()));
        menu_bar.attach();
        *self.0.menu_bar.borrow_mut() = Some(menu_bar.clone());
    }

    /// Removes the attached menu bar. Does nothing if none is attached.
    pub fn clear_menu_bar(&self) {
        let old = self.0.menu_bar.borrow_mut().take();
        if let Some(old) = old {
            self.0.view.remove(&old.mount());
            self.0
                .native
                .insert_action_group(&old.group(), None::<&gtk::gio::SimpleActionGroup>);
            // アプリ全体のアクセラレータの表からも外す。
            old.detach();
        }
    }

    /// Shows it on screen and brings it to the front.
    ///
    /// On first show, the content is sized as given to `ui.window` (or to
    /// [`set_size`](Self::set_size) before showing), and the state requested with
    /// [`set_state`](Self::set_state) before showing is applied.
    pub fn show(&self) {
        if !self.0.shown.replace(true) {
            // GTK4 は表示する前に頼んだ最大化・全画面を、出すときに当てる。
            // 最小化は、コンポジタから最初の状態が届いたら `report_state` が当てる。
            let state = self.0.initial_state.get();
            if state != WindowState::Normal {
                self.0.pending_state.set(Some(state));
                if state != WindowState::Minimized {
                    self.apply_state(state);
                }
            }
        }
        if let Some(size) = self.0.initial_size.take() {
            // メニューバーは表示の前に付くことが多いので、ここで測り直す。
            // ウィンドウの枠のクラス (`solid-csd` など) は realize で付くので
            // 先に realize しておく。並ぶ前の見積もりなので、並んだ後に
            // 合わせ直す。
            WidgetExt::realize(&self.0.native);
            self.apply_default_size(size);
            self.fit_after_layout(size);
        }
        self.0.native.present();
    }

    /// Closes it, along with the dialogs and sheets open on it (they are cancelled).
    ///
    /// libadwaita's `close-request` closes the topmost dialog and keeps the window
    /// open, which is what the close button should do, so the dialogs are closed first
    /// here.
    ///
    /// libadwaita 1.5 cannot close a dialog before it opens (on its second frame after
    /// it is mapped). Such a dialog is told it closed, and the window is destroyed
    /// along with it.
    pub fn close(&self) {
        self.0.closing.set(true);
        for dialog in self.dialogs() {
            dialog.force_close();
        }
        let left = self.dialogs();
        if left.is_empty() {
            self.0.native.close();
        } else {
            // `closed` で naui のダイアログとシートへ取り消しを知らせる。
            // `close-request` は残ったダイアログを閉じようとして窓を残すので、
            // 窓は直に壊す (`hide-on-close` でない窓を閉じたときと同じ)。
            for dialog in left {
                dialog.emit_by_name::<()>("closed", &[]);
            }
            self.0.native.destroy();
        }
        self.0.closing.set(false);
    }

    /// The dialogs open on the window, topmost first. Taken out of the list model,
    /// since closing one changes it on the spot.
    fn dialogs(&self) -> Vec<adw::Dialog> {
        let dialogs = self.0.native.dialogs();
        (0..dialogs.n_items())
            .rev()
            .filter_map(|i| dialogs.item(i).and_downcast())
            .collect()
    }

    pub fn is_visible(&self) -> bool {
        WidgetExt::is_visible(&self.0.native)
    }

    /// Shows the print dialog for `job` on this window (`GtkPrintOperation`). Returns at
    /// once; the job's `on_finish` is called when the print is over.
    pub fn print(&self, job: &PrintJob) -> Result<()> {
        crate::print::print(self.0.native.upcast_ref(), job)
    }

    /// Applies a color theme to this window.
    ///
    /// libadwaita has one theme for the whole app, so in practice it applies to the
    /// whole app.
    pub fn set_theme(&self, theme: Theme) -> Result<()> {
        crate::apply_theme(theme);
        Ok(())
    }
}

/// The `AdwToastOverlay` in `window`. `None` if it is not a window naui created.
///
/// [`Toast`](crate::Toast) is shown in "the frontmost window", so starting from a
/// window found through the `GtkApplication`, it descends the structure naui built
/// (`AdwApplicationWindow` → `AdwToolbarView` → `AdwToastOverlay`). With a sidebar
/// attached, the right pane of a `GtkPaned` sits in between.
pub(crate) fn toast_overlay(window: &gtk::Window) -> Option<adw::ToastOverlay> {
    let window = window.clone().downcast::<adw::ApplicationWindow>().ok()?;
    let mut content = window.content()?;
    if let Some(paned) = content.downcast_ref::<gtk::Paned>() {
        content = paned.end_child()?;
    }
    let view = content.downcast::<adw::ToolbarView>().ok()?;
    view.content()?.downcast::<adw::ToastOverlay>().ok()
}

fn to_px(value: f64) -> i32 {
    value.round().clamp(1.0, i32::MAX as f64) as i32
}
