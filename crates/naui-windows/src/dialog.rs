//! General-purpose dialogs (WinUI 3).
//!
//! WinUI 3's modal is the **`ContentDialog`** itself; the overlay, placement, button
//! row and cancelling with Esc are all done by WinUI. naui only passes it the title,
//! body text, content widget and button labels.
//!
//! naui's dialog has the shape "a title + body text + an optional widget + up to
//! three buttons with roles" in order to match this `ContentDialog`.
//!
//! ## Differences from other platforms
//!
//! - [`Dialog::open`] returns right away, and closing arrives through
//!   `on_response` (macOS's `NSAlert` does not return until it is closed).
//! - `ContentDialog` appears over a `XamlRoot`, so it cannot be shown **until a
//!   window has been shown**.
//! - Two dialogs cannot be shown on the same `XamlRoot` (a WinUI restriction).
//!
//! [`Sheet`](crate::Sheet) is the same `ContentDialog` without the body text, so it
//! is built on this type.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use naui_core::{default_response, DialogButtons, DialogResponse, EnabledButtons, Result, Theme};
use naui_winui3::Microsoft::UI::Xaml::Controls::{
    ContentDialog, ContentDialogButton, ContentDialogClosingEventArgs, ContentDialogResult,
    Control, Orientation as XamlOrientation, StackPanel, TextBlock,
};
use naui_winui3::Microsoft::UI::Xaml::{RoutedEventHandler, UIElement, Visibility};
use windows::Foundation::TypedEventHandler;
use windows_core::{Interface, HSTRING};

use crate::to_error;
use crate::ui_thread::UiThreadCell;
use crate::widgets::Widget;
use crate::window::{owner_xaml_root, set_theme_on_element};
use crate::Slot;

/// How long [`Dialog::open`] and [`Dialog::respond`] wait before trying again.
const RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_millis(20);
/// How long [`Dialog::respond`] waits for a clicked button to close the dialog
/// before closing it with that role itself.
const RECHECK_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);
/// How many more times [`Dialog::respond`] looks for the button (about a second).
const PRESS_TRIES: u32 = 50;
/// How many more times [`Dialog::open`] tries to show it (about 10 seconds).
const SHOW_TRIES: u32 = 500;

struct DialogInner {
    native: ContentDialog,
    title: TextBlock,
    /// The box stacking the body text and the content widget vertically.
    content: StackPanel,
    message: TextBlock,
    child: RefCell<Option<Box<dyn Widget>>>,
    buttons: RefCell<DialogButtons>,
    enabled: Cell<EnabledButtons>,
    on_response: RefCell<Slot<dyn FnMut(DialogResponse)>>,
    theme: Cell<Theme>,
    open: Cell<bool>,
    /// Whether it was closed with [`Dialog::close`]. A marker so that the reason for
    /// closing is not notified.
    closed_by_app: Cell<bool>,
    /// The answer [`Dialog::respond`] keeps for the next time it opens.
    pending: Cell<Option<DialogResponse>>,
    /// Whether the `ContentDialog` has been shown in this opening. `open` is set
    /// first and stays set while it waits for the window's `XamlRoot`.
    shown: Cell<bool>,
    /// The role an answer closed it with where its button could not be clicked
    /// (see [`Dialog::respond`]). `Closing` notifies it instead of the result.
    forced: Cell<Option<DialogResponse>>,
    /// Whether a `Closing` still to come belongs to an opening already finished.
    stale_closing: Cell<bool>,
    /// Counts the times it has been shown, to tell one opening from the next.
    opening: Cell<u64>,
}

/// A modal dialog (ContentDialog).
#[derive(Clone)]
pub struct Dialog(Rc<DialogInner>);

impl Dialog {
    pub(crate) fn new(title: &str, theme: Theme) -> Result<Self> {
        let native = ContentDialog::new().map_err(|e| to_error("create the ContentDialog", e))?;
        // ダイアログは窓の中身とは別の層に出るので、向きを継がない。
        crate::direction::apply_app_direction(&native);
        let title_block = TextBlock::new().map_err(|e| to_error("create the dialog title", e))?;

        let content = StackPanel::new().map_err(|e| to_error("create the dialog content", e))?;
        content
            .SetOrientation(XamlOrientation::Vertical)
            .map_err(|e| to_error("set the dialog content orientation", e))?;
        content
            .SetSpacing(12.0)
            .map_err(|e| to_error("set the dialog content spacing", e))?;
        let message = TextBlock::new().map_err(|e| to_error("create the dialog body", e))?;
        message
            .SetVisibility(Visibility::Collapsed)
            .map_err(|e| to_error("set the dialog body visibility", e))?;
        content
            .Children()
            .map_err(|e| to_error("get the dialog content children", e))?
            .Append(&message)
            .map_err(|e| to_error("place the dialog body", e))?;
        native
            .SetContent(&content)
            .map_err(|e| to_error("apply the dialog content", e))?;

        let this = Self(Rc::new(DialogInner {
            native,
            title: title_block,
            content,
            message,
            child: RefCell::new(None),
            buttons: RefCell::new(DialogButtons::new()),
            enabled: Cell::new(EnabledButtons::default()),
            on_response: RefCell::new(None),
            theme: Cell::new(theme),
            open: Cell::new(false),
            closed_by_app: Cell::new(false),
            pending: Cell::new(None),
            shown: Cell::new(false),
            forced: Cell::new(None),
            stale_closing: Cell::new(false),
            opening: Cell::new(0),
        }));
        this.set_title(title);
        this.apply_buttons()?;
        this.install_closing_handler()?;
        this.watch_focus()
            .map_err(|e| to_error("watch the focus in the dialog", e))?;
        Ok(this)
    }

    /// Lets the widgets inside get `on_focus_change`. The handlers do not hold the
    /// dialog.
    fn watch_focus(&self) -> windows_core::Result<()> {
        crate::focus::watch_popup(&self.0.native.cast()?)?;
        // `Closing` ではまだ中にフォーカスがあるので、画面から外れたところで見る。
        let unloaded = RoutedEventHandler::new(|sender, _| {
            let dialog = sender
                .as_ref()
                .and_then(|sender| sender.cast::<UIElement>().ok());
            if let Some(dialog) = dialog {
                crate::focus::popup_closed(&dialog);
            }
            Ok(())
        });
        self.0.native.Unloaded(&unloaded)?;
        Ok(())
    }

    /// Receives closing in one place.
    ///
    /// `ContentDialog`'s `Closed` is not in the [`naui_winui3`] projection (its event
    /// argument type is not generated). `Closing`, right before it closes, is, and the
    /// clicked button is known from its `Result`, so that one is used. It never cancels
    /// (`Cancel`), so it does not prevent closing.
    fn install_closing_handler(&self) -> Result<()> {
        // WinRT のデリゲートは Send + Sync を要求するが、XAML のイベントは
        // 必ず UI スレッドで呼ばれる。UiThreadCell に載せて渡す。
        let weak = UiThreadCell::new(Rc::downgrade(&self.0));
        let handler = TypedEventHandler::<ContentDialog, ContentDialogClosingEventArgs>::new(
            move |_sender, args| {
                let result = args
                    .as_ref()
                    .and_then(|args| args.Result().ok())
                    .unwrap_or(ContentDialogResult::None);
                weak.with_mut(|weak: &mut Weak<DialogInner>| {
                    if let Some(inner) = weak.upgrade() {
                        Dialog(inner).finish(result);
                    }
                });
                Ok(())
            },
        );
        self.0
            .native
            .Closing(&handler)
            .map_err(|e| to_error("subscribe to dialog closing", e))?;
        Ok(())
    }

    /// Cleanup and notification on close.
    fn finish(&self, result: ContentDialogResult) {
        if self.0.stale_closing.replace(false) {
            return; // もう閉じたことにした回の `Closing`。
        }
        self.0.open.set(false);
        self.0.shown.set(false);
        if let Some(response) = self.0.forced.take() {
            self.0.closed_by_app.set(false);
            self.emit(response);
            return;
        }
        if self.0.closed_by_app.replace(false) {
            return; // アプリ側から閉じた。通知はしない。
        }
        self.emit(response_for(result));
    }

    /// Notification. So that setting it again from inside the notification does not
    /// double-borrow, the closure is taken out only for the duration of the call.
    fn emit(&self, response: DialogResponse) {
        let Some(mut f) = self.0.on_response.borrow_mut().take() else {
            return;
        };
        f(response);
        let mut slot = self.0.on_response.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }

    /// The heading. An empty string shows none (the title area is left out).
    pub fn set_title(&self, title: &str) {
        let _ = self.0.title.SetText(&HSTRING::from(title));
        let _ = if title.is_empty() {
            self.0.native.SetTitle(None)
        } else {
            self.0.native.SetTitle(&self.0.title)
        };
    }

    pub fn title(&self) -> String {
        self.0
            .title
            .Text()
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    /// The body text shown below the title. Not shown if empty.
    pub fn set_message(&self, message: &str) {
        let _ = self.0.message.SetText(&HSTRING::from(message));
        let _ = self.0.message.SetVisibility(if message.is_empty() {
            Visibility::Collapsed
        } else {
            Visibility::Visible
        });
    }

    pub fn message(&self) -> String {
        self.0
            .message
            .Text()
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    /// The widget placed between the body text and the buttons. Each call replaces it.
    ///
    /// It is placed right away, open or not. A child still in another container is
    /// refused, and the current one stays.
    pub fn set_child(&self, child: &dyn Widget) {
        let element = child.native_element();
        let current = self
            .0
            .child
            .borrow()
            .as_ref()
            .map(|child| child.native_element());
        // 前の中身を外す前に断る。
        if crate::layout::refuses(&element, current.as_ref()) {
            return;
        }
        let Ok(children) = self.0.content.Children() else {
            return;
        };
        // 本文だけを残して、前の中身を外す。
        let _ = children.Clear();
        let _ = children.Append(&self.0.message);
        if children.Append(&element).is_ok() {
            crate::layout::note_place(&element, crate::layout::Place::panel(&self.0.content));
            *self.0.child.borrow_mut() = Some(child.boxed_clone());
        } else if let Some(current) = current {
            // 入れられなかったときは前の中身へ戻す。
            let _ = children.Append(&current);
        }
    }

    /// The buttons to show. By default there are none, in which case only "OK" is
    /// shown.
    pub fn set_buttons(&self, buttons: DialogButtons) {
        *self.0.buttons.borrow_mut() = buttons;
        let _ = self.apply_buttons();
    }

    pub fn buttons(&self) -> DialogButtons {
        self.0.buttons.borrow().clone()
    }

    /// Enables or disables the button for `response`. The Close button (cancel)
    /// cannot be disabled.
    pub(crate) fn set_button_enabled(&self, response: DialogResponse, enabled: bool) {
        let mut state = self.0.enabled.get();
        state.set(response, enabled);
        self.0.enabled.set(state);
        let _ = self.apply_enabled();
    }

    pub(crate) fn is_button_enabled(&self, response: DialogResponse) -> bool {
        self.0.enabled.get().get(response)
    }

    fn apply_enabled(&self) -> Result<()> {
        let state = self.0.enabled.get();
        self.0
            .native
            .SetIsPrimaryButtonEnabled(state.get(DialogResponse::Primary))
            .map_err(|e| to_error("enable the dialog primary button", e))?;
        self.0
            .native
            .SetIsSecondaryButtonEnabled(state.get(DialogResponse::Secondary))
            .map_err(|e| to_error("enable the dialog secondary button", e))
    }

    /// Maps the buttons for each role onto the `ContentDialog`'s three slots.
    ///
    /// Cancel becomes the Close button. WinUI assigns Esc to it.
    fn apply_buttons(&self) -> Result<()> {
        let buttons = self.0.buttons.borrow().resolved();
        let text = |response| HSTRING::from(buttons.label(response).unwrap_or(""));
        self.0
            .native
            .SetPrimaryButtonText(&text(DialogResponse::Primary))
            .map_err(|e| to_error("set the dialog primary button", e))?;
        self.0
            .native
            .SetSecondaryButtonText(&text(DialogResponse::Secondary))
            .map_err(|e| to_error("set the dialog secondary button", e))?;
        self.0
            .native
            .SetCloseButtonText(&text(DialogResponse::Cancel))
            .map_err(|e| to_error("set the dialog close button", e))?;
        // 主となる操作があれば、それを既定のボタン (Enter) にする。
        let default = match default_response(&buttons) {
            Some(DialogResponse::Primary) => ContentDialogButton::Primary,
            Some(_) => ContentDialogButton::Close,
            None => ContentDialogButton::None,
        };
        self.0
            .native
            .SetDefaultButton(default)
            .map_err(|e| to_error("set the dialog default button", e))?;
        self.apply_enabled()
    }

    /// Called with the reason when it closes. Setting it again removes the previous
    /// one.
    ///
    /// Not called when it is closed with [`Dialog::close`].
    pub fn on_response(&self, f: impl FnMut(DialogResponse) + 'static) {
        *self.0.on_response.borrow_mut() = Some(Box::new(f));
    }

    /// Shows the dialog. **It returns right away, and closing arrives through
    /// `on_response`.**
    ///
    /// `ContentDialog` appears over the window's `XamlRoot`, so **it cannot be shown
    /// before the window is shown**. Does nothing if it is already shown.
    pub fn open(&self) {
        if self.0.open.get() {
            return;
        }
        self.0.open.set(true);
        self.0.closed_by_app.set(false);
        self.try_show(SHOW_TRIES);
    }

    /// Shows the `ContentDialog`. Right after the first window is shown its
    /// `XamlRoot` may not exist yet, and a dialog closed a moment ago may still be
    /// on its way out, so while a window has been shown it tries again `tries` more
    /// times, [`RETRY_INTERVAL`] apart. [`Dialog::close`] in the meantime stops it.
    fn try_show(&self, tries: u32) {
        if !self.0.open.get() || self.0.shown.get() {
            return;
        }
        // 前の回がまだ閉じきっていない (読み込まれたまま) うちに `ShowAsync` を
        // 呼ぶと、成功を返すのに出てこない。外れるまで待つ。
        let leaving = self.is_loaded();
        if leaving && tries > 0 {
            self.later(move |this| this.try_show(tries - 1));
            return;
        }
        match self.show() {
            Ok(()) => {
                self.0.shown.set(true);
                self.0.stale_closing.set(false);
                self.0.opening.set(self.0.opening.get().wrapping_add(1));
                if let Some(response) = self.0.pending.take() {
                    self.press(response, PRESS_TRIES);
                }
            }
            Err(_) if tries > 0 && crate::window::has_owner_window() => {
                self.later(move |this| this.try_show(tries - 1));
            }
            Err(error) => {
                eprintln!("naui-windows: could not show the dialog: {error}");
                self.0.open.set(false);
            }
        }
    }

    /// Whether the `ContentDialog` is still in the visual tree, from this opening or
    /// one on its way out.
    fn is_loaded(&self) -> bool {
        is_element_loaded(&self.0.native)
    }

    /// Calls `f` on the UI thread after [`RETRY_INTERVAL`], if the dialog is still
    /// alive.
    fn later(&self, f: impl FnOnce(&Dialog) + 'static) {
        self.later_by(RETRY_INTERVAL, f);
    }

    /// Calls `f` on the UI thread after `delay`, if the dialog is still alive.
    fn later_by(&self, delay: std::time::Duration, f: impl FnOnce(&Dialog) + 'static) {
        let weak = UiThreadCell::new(Rc::downgrade(&self.0));
        let f = UiThreadCell::new(Some(f));
        naui_core::MainThread::post_after(
            &crate::main_thread::Dispatcher::for_current_thread(),
            delay,
            Box::new(move || {
                let inner = weak.with_mut(|weak| weak.upgrade());
                let f = f.with_mut(Option::take);
                if let (Some(inner), Some(f)) = (inner, f) {
                    f(&Dialog(inner));
                }
            }),
        );
    }

    /// Answers it the way the user does, by clicking its button for `response`
    /// through UI Automation's Invoke pattern, so WinUI closes it and `on_response`
    /// is called with it (for tests and automation). Nothing happens if it has no
    /// such button or the button is disabled.
    ///
    /// If it is not open, the answer is kept and given once it next opens. The
    /// buttons are part of the `ContentDialog`'s template, which is applied a moment
    /// after it is shown, so the click waits for them. When it opens again, the
    /// buttons from the last opening are there before they are loaded again, and a
    /// click on them does nothing, so the click also waits until they are loaded.
    /// Where they are still missing or not loaded after about a second, or a click
    /// WinUI took leaves it open for half a second (windows nothing draws, as on CI
    /// runners), it closes the dialog with that role itself.
    pub fn respond(&self, response: DialogResponse) {
        if self.0.open.get() && self.0.shown.get() {
            self.press(response, PRESS_TRIES);
        } else {
            // 閉じているか、開いたがまだ出せていない。出たところで押す。
            self.0.pending.set(Some(response));
        }
    }

    /// Clicks the button for `response` once the template has it, trying again
    /// `tries` more times, [`RETRY_INTERVAL`] apart, and then closing it with that
    /// role itself.
    fn press(&self, response: DialogResponse, tries: u32) {
        if !self.0.open.get() || self.0.buttons.borrow().resolved().label(response).is_none() {
            return;
        }
        let part = match response {
            DialogResponse::Primary => "PrimaryButton",
            DialogResponse::Secondary => "SecondaryButton",
            DialogResponse::Cancel => "CloseButton",
        };
        let button = self
            .0
            .native
            .GetTemplateChild(&HSTRING::from(part))
            .and_then(|part| part.cast::<Control>());
        // 開き直した直後は、前の回のテンプレートのボタンがまだ読み込まれていない。
        // それを Invoke しても受け付けるだけで何も起きないので、読み込まれるまで待つ。
        // 無効なボタンは利用者と同じく押せない。押せるはずなのに断られたときは、
        // まだ出きっていないとみなして待つ。
        let pressed = match &button {
            Ok(button) if !is_element_loaded(button) => false,
            Ok(button) if !button.IsEnabled().unwrap_or(false) => return,
            Ok(button) => button
                .cast::<UIElement>()
                .is_ok_and(|button| crate::automation::invoke(&button).is_ok()),
            Err(_) => false,
        };
        if pressed {
            // WinUI が受け付けたのに閉じないことがある (何も描かれていない窓)。
            // 同じ回のまま開いていれば、その役割で閉じる。
            let opening = self.0.opening.get();
            self.later_by(RECHECK_INTERVAL, move |this| {
                if this.0.open.get() && this.0.opening.get() == opening {
                    this.close_with(response);
                }
            });
            return;
        }
        if tries > 0 {
            self.later(move |this| this.press(response, tries - 1));
        } else {
            self.close_with(response);
        }
    }

    /// Closes it with `response` as a click on that button would, for where the
    /// button cannot be clicked. A disabled role does nothing, as its button does.
    fn close_with(&self, response: DialogResponse) {
        if response != DialogResponse::Cancel && !self.0.enabled.get().get(response) {
            return;
        }
        self.0.forced.set(Some(response));
        let _ = self.0.native.Hide();
        // `Closing` が来ないまま (何も描かれていない窓) なら、ここで閉じたことにする。
        self.later(|this| {
            let Some(response) = this.0.forced.take() else {
                return;
            };
            this.0.stale_closing.set(true);
            this.0.open.set(false);
            this.0.shown.set(false);
            this.emit(response);
        });
    }

    fn show(&self) -> Result<()> {
        let root = owner_xaml_root().ok_or_else(|| {
            naui_core::Error::new(
                "show the dialog",
                "show the window with window.show() first",
            )
        })?;
        self.0
            .native
            .SetXamlRoot(&root)
            .map_err(|e| to_error("set the dialog XamlRoot", e))?;
        // ダイアログはウィンドウの中身とは別の層に出るため、
        // テーマを引き継がない。ここで同じものを指定しておく。
        let element = self
            .0
            .native
            .cast::<UIElement>()
            .map_err(|e| to_error("convert the dialog to UIElement", e))?;
        set_theme_on_element(&element, self.0.theme.get())?;
        // 戻り値の非同期操作は使わない。閉じたことは `Closing` で受ける。
        self.0
            .native
            .ShowAsync()
            .map_err(|e| to_error("show the dialog", e))?;
        Ok(())
    }

    /// Closes the dialog being shown. `on_response` is not called.
    pub fn close(&self) {
        if !self.0.open.get() {
            return;
        }
        if !self.0.shown.get() {
            // まだ出せていない。出すのをやめる。
            self.0.open.set(false);
            return;
        }
        self.0.closed_by_app.set(true);
        if self.0.native.Hide().is_err() {
            self.0.closed_by_app.set(false);
        }
    }

    /// Whether it is showing now.
    pub fn is_open(&self) -> bool {
        self.0.open.get()
    }

    /// Sets this dialog's color theme.
    pub(crate) fn set_theme(&self, theme: Theme) {
        self.0.theme.set(theme);
    }

    /// The real WinUI 3 dialog. A backend-specific escape hatch.
    pub fn native_dialog(&self) -> ContentDialog {
        self.0.native.clone()
    }
}

/// Maps the `ContentDialog`'s result back to the role of the clicked button.
///
/// The Close button, Esc and clicks outside all come back as `None`, so they are
/// all treated as cancel.
fn response_for(result: ContentDialogResult) -> DialogResponse {
    match result {
        ContentDialogResult::Primary => DialogResponse::Primary,
        ContentDialogResult::Secondary => DialogResponse::Secondary,
        _ => DialogResponse::Cancel,
    }
}

/// Whether the element is in the live visual tree (`FrameworkElement.IsLoaded`).
fn is_element_loaded(element: &impl Interface) -> bool {
    element
        .cast::<naui_winui3::Microsoft::UI::Xaml::FrameworkElement>()
        .and_then(|element| element.IsLoaded())
        .unwrap_or(false)
}
