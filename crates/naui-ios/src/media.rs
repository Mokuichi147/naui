//! Images, video and audio.
//!
//! Images are handled by **`UIImageView`** (SVG by WebKit, see the `svg` module), and video and audio by **AVKit's
//! `AVPlayerViewController`**. Opening files, decoding and drawing the playback
//! controls are all the job of UIKit / AVFoundation; naui only passes URLs and sets
//! properties.
//!
//! Playback state notifications are made by observing AVPlayer's `timeControlStatus`
//! with KVO. They arrive through the same path not only when `play()` is called but
//! **also when the user taps the playback controls**.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use block2::RcBlock;
use naui_core::{Fit, Length, PlaybackState, Sizing};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{
    define_class, extern_class, extern_methods, msg_send, sel, AnyThread, DefinedClass,
    MainThreadMarker, MainThreadOnly,
};
use objc2_av_foundation::{
    AVLayerVideoGravity, AVLayerVideoGravityResize, AVLayerVideoGravityResizeAspect,
    AVLayerVideoGravityResizeAspectFill, AVPlayer, AVPlayerActionAtItemEnd, AVPlayerItem,
    AVPlayerItemDidPlayToEndTimeNotification, AVPlayerTimeControlStatus,
};
use objc2_core_foundation::CGSize;
use objc2_core_media::{CMTime, CMTimeFlags};
use objc2_foundation::{
    NSData, NSNotification, NSNotificationCenter, NSObjectNSKeyValueObserverRegistration, NSString,
    NSURL,
};
use objc2_ui_kit::{
    NSObjectUIAccessibility as _, UIImage, UIImageView, UIResponder, UIView, UIViewContentMode,
    UIViewController,
};

use crate::layout::{self, Available, RetainView};
use crate::svg::SvgView;
use crate::widgets::{impl_widget, Widget};

/// The AVPlayer property observed with KVO.
const TIME_CONTROL_STATUS: &str = "timeControlStatus";

/// The size of the picture, also observed with KVO. Not known until the media loads.
const PRESENTATION_SIZE: &str = "currentItem.presentationSize";

/// The time resolution of the CMTime created by `seek` (how many parts a second is
/// divided into).
///
/// 600 divides evenly by 24 / 25 / 30 / 60 fps and is the value conventionally used
/// in AVFoundation.
const TIMESCALE: i32 = 600;

/// The interval (seconds) at which the playback position is reported.
///
/// Four times a second, roughly matching how often HTMLMediaElement's `timeupdate`
/// fires.
const POSITION_INTERVAL: f64 = 0.25;

/// Turns a media location into an NSURL.
///
/// If `is_url` is true it is interpreted as is; otherwise it is taken as a local
/// file path. Paths are passed to `fileURLWithPath:`, leaving the encoding to
/// Foundation.
fn to_url(source: &str) -> Option<Retained<NSURL>> {
    if source.is_empty() {
        return None;
    }
    if naui_core::media::is_url(source) {
        NSURL::URLWithString(&NSString::from_str(source))
    } else {
        Some(NSURL::fileURLWithPath(&NSString::from_str(source)))
    }
}

// ------------------------------------------------------------------ Image

struct ImageInner {
    native: Retained<UIImageView>,
    source: RefCell<String>,
    fit: Cell<Fit>,
    svg: RefCell<Option<Svg>>,
}

/// The SVG an `Image` shows, over its empty image view.
struct Svg {
    view: Retained<SvgView>,
    data: Retained<NSData>,
    size: layout::Size,
}

/// Image display (`UIImageView`).
///
/// Loading is done by `UIImage`, which reads the formats iOS supports (PNG, JPEG, HEIC,
/// GIF, WebP and so on). **It loads synchronously, so specifying a remote URL freezes
/// the UI until it has loaded.** Pass a local file, or download it beforehand and pass
/// that.
///
/// UIKit reads no SVG, so one is drawn by a `WKWebView` inside the image view. It appears
/// a moment later than other images do.
#[derive(Clone)]
pub struct Image(Rc<ImageInner>);

impl Image {
    pub(crate) fn new(mtm: MainThreadMarker, source: &str) -> Self {
        let native = UIImageView::new(mtm);
        native.setClipsToBounds(true);
        let this = Self(Rc::new(ImageInner {
            native,
            source: RefCell::new(String::new()),
            fit: Cell::new(Fit::default()),
            svg: RefCell::new(None),
        }));
        layout::set_shrinks(&this.0.native, true);
        let weak = Rc::downgrade(&this.0);
        layout::set_natural(&this.0.native, move |available| {
            weak.upgrade()
                .map_or((0.0, 0.0), |inner| inner.natural_size(available))
        });
        this.set_fit(Fit::default());
        this.set_source(source);
        this
    }

    /// The location currently specified (exactly the string that was passed).
    pub fn source(&self) -> String {
        self.0.source.borrow().clone()
    }

    /// The location of the image to show. Either a file path or a URL.
    ///
    /// Passing an empty string removes the image. The image is also removed if it could
    /// not be loaded (because `UIImage` returns nil).
    pub fn set_source(&self, source: &str) {
        *self.0.source.borrow_mut() = source.to_string();
        let data = to_url(source).and_then(|url| NSData::dataWithContentsOfURL(&url));
        self.0.show(data.as_deref());
    }

    /// Shows an image from the contents of an image file held in memory
    /// (`UIImage`'s `initWithData:`, so the formats are those `UIImage` reads, and SVG).
    /// [`source`](Self::source) becomes empty.
    ///
    /// If it cannot be read, nothing is shown and [`is_loaded`](Self::is_loaded) is
    /// `false`.
    pub fn set_bytes(&self, bytes: &[u8]) {
        self.0.source.borrow_mut().clear();
        self.0.show(Some(&NSData::with_bytes(bytes)));
    }

    /// Shows pixels the app made itself: `width` × `height` pixels, rows from top to
    /// bottom, each pixel 4 bytes of red, green, blue and alpha (straight alpha).
    /// [`source`](Self::source) becomes empty.
    ///
    /// The pixels are packed into an uncompressed PNG and read like
    /// [`set_bytes`](Self::set_bytes), so `UIImage` treats them as sRGB, as it would a
    /// file. Returns `Err` without changing the image when `rgba` is not exactly
    /// `width * height * 4` bytes.
    pub fn set_pixels(&self, width: u32, height: u32, rgba: &[u8]) -> naui_core::Result<()> {
        let png = naui_core::media::encode_png(width, height, rgba)?;
        self.set_bytes(&png);
        Ok(())
    }

    /// Whether it has loaded. For an SVG, whether its size could be read.
    pub fn is_loaded(&self) -> bool {
        self.0.native.image().is_some() || self.0.svg.borrow().is_some()
    }

    /// How it is fitted into the display area (`UIView.contentMode`).
    pub fn set_fit(&self, fit: Fit) {
        if self.0.fit.replace(fit) != fit {
            if let Some(svg) = self.0.svg.borrow().as_ref() {
                svg.view.show(&svg.data, fit);
            }
        }
        self.0.native.setContentMode(match fit {
            Fit::Contain => UIViewContentMode::ScaleAspectFit,
            Fit::Cover => UIViewContentMode::ScaleAspectFill,
            Fit::Fill => UIViewContentMode::ScaleToFill,
            Fit::None => UIViewContentMode::Center,
        });
        layout::invalidate(&self.0.native);
    }

    /// Text describing the image's content. Read aloud by VoiceOver.
    pub fn set_alt(&self, text: &str) {
        self.0
            .native
            .setIsAccessibilityElement(!text.is_empty(), self.0.native.mtm());
        crate::interaction::set_accessible_label(
            &self.0.native,
            Some(text).filter(|text| !text.is_empty()),
        );
    }

    /// Sets the size. Each call discards the previous setting.
    ///
    /// On an `Auto` axis the image asks for its pixel size, one point per pixel. Where
    /// that is wider than the room there is, as photos on a phone are, it takes the
    /// width there is, and with [`Fit::Contain`] only as much height as the picture then
    /// needs. On a `Fill` axis it asks for nothing and fits into the space it is given.
    pub fn set_sizing(&self, sizing: Sizing) {
        layout::apply_sizing(&self.0.native, sizing);
    }
}

impl ImageInner {
    fn show(&self, data: Option<&NSData>) {
        let svg = data.and_then(|data| Some((data, naui_core::media::svg_size(&data.to_vec())?)));
        let shown = self.svg.take();
        if let Some((data, size)) = svg {
            // SVG から SVG へは、同じビューのまま差し替える。
            let view = shown.map_or_else(|| SvgView::new_in(&self.native), |svg| svg.view);
            view.show(data, self.fit.get());
            *self.svg.borrow_mut() = Some(Svg {
                view,
                data: NSData::dataWithData(data),
                size,
            });
        } else if let Some(svg) = shown {
            svg.view.removeFromSuperview();
        }
        let image = data.and_then(|data| UIImage::initWithData(UIImage::alloc(), data));
        self.native.setImage(image.as_deref());
        layout::invalidate(&self.native);
    }

    fn natural_size(&self, available: Available) -> layout::Size {
        let size = if let Some(svg) = self.svg.borrow().as_ref() {
            svg.size
        } else if let Some(image) = self.native.image() {
            // SAFETY: 生きている画像の大きさを読むだけ。
            let size = unsafe { image.size() };
            (size.width, size.height)
        } else {
            return (0.0, 0.0);
        };
        let sizing = layout::sizing_of(&self.native);
        let (width, height) = shrunk_to(size, available.width, self.fit.get() == Fit::Contain);
        let asked = |length: Length, size: f64| if length == Length::Fill { 0.0 } else { size };
        (asked(sizing.width, width), asked(sizing.height, height))
    }
}

/// `size` made to fit into `width`, keeping its shape if `in_proportion`.
fn shrunk_to(size: layout::Size, width: f64, in_proportion: bool) -> layout::Size {
    if size.0 <= width || size.0 <= 0.0 {
        return size;
    }
    let height = if in_proportion {
        size.1 * width / size.0
    } else {
        size.1
    };
    (width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_wider_than_the_room_keeps_its_shape() {
        assert_eq!(shrunk_to((400.0, 300.0), 200.0, true), (200.0, 150.0));
        assert_eq!(shrunk_to((400.0, 300.0), 200.0, false), (200.0, 300.0));
        assert_eq!(shrunk_to((400.0, 300.0), 500.0, true), (400.0, 300.0));
        assert_eq!(
            shrunk_to((400.0, 300.0), f64::INFINITY, true),
            (400.0, 300.0)
        );
    }
}

impl Widget for Image {
    fn native_view(&self) -> Retained<UIView> {
        self.0.native.retain_view()
    }

    fn boxed_clone(&self) -> Box<dyn Widget> {
        Box::new(self.clone())
    }
}

crate::widgets::impl_interaction!(Image);

// ------------------------------------------------------------------ AVKit の宣言

// `objc2-av-kit` は iOS の型を含まないので、使う分だけをここで宣言する。
#[link(name = "AVKit", kind = "framework")]
extern "C" {}
#[link(name = "AVFAudio", kind = "framework")]
extern "C" {
    static AVAudioSessionCategorySoloAmbient: &'static NSString;
    static AVAudioSessionCategoryPlayback: &'static NSString;
}

extern_class!(
    /// AVKit's player with its playback controls.
    #[unsafe(super(UIViewController, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[derive(Debug, PartialEq, Eq, Hash)]
    pub struct AVPlayerViewController;
);

unsafe impl NSObjectProtocol for AVPlayerViewController {}

/// The parts of `AVPlayerViewController` naui uses.
impl AVPlayerViewController {
    extern_methods!(
        #[unsafe(method(new))]
        #[unsafe(method_family = new)]
        fn new(mtm: MainThreadMarker) -> Retained<Self>;

        #[unsafe(method(setPlayer:))]
        #[unsafe(method_family = none)]
        fn set_player(&self, player: Option<&AVPlayer>);

        #[unsafe(method(setShowsPlaybackControls:))]
        #[unsafe(method_family = none)]
        fn set_shows_playback_controls(&self, shows: bool);

        #[unsafe(method(setVideoGravity:))]
        #[unsafe(method_family = none)]
        fn set_video_gravity(&self, gravity: &AVLayerVideoGravity);
    );
}

/// Lets playback be heard with the ringer switched off, as media apps do.
///
/// An app's audio starts out in the "solo ambient" category, which the switch silences.
/// It is the app's only session, so a category the app chose itself is left alone.
fn use_playback_audio() {
    let Some(class) = objc2::runtime::AnyClass::get(c"AVAudioSession") else {
        return;
    };
    // SAFETY: `AVAudioSession` の公開メソッドで、引数と戻り値は宣言どおりの型。誤りの
    // 受け取り先には nil を渡してよい。分類を変えるだけで、セッションは始めない。
    unsafe {
        let session: Retained<AnyObject> = msg_send![class, sharedInstance];
        let category: Retained<NSString> = msg_send![&*session, category];
        if &*category == AVAudioSessionCategorySoloAmbient {
            let _: bool = msg_send![
                &*session,
                setCategory: AVAudioSessionCategoryPlayback,
                error: std::ptr::null_mut::<*mut AnyObject>()
            ];
        }
    }
}

define_class!(
    /// The view naui places. Holds the view of the `AVPlayerViewController`, and makes
    /// that controller a child of whichever view controller is around it, as UIKit
    /// requires.
    #[unsafe(super(UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiPlayerView"]
    #[ivars = Retained<AVPlayerViewController>]
    struct PlayerView;

    unsafe impl NSObjectProtocol for PlayerView {}

    impl PlayerView {
        #[unsafe(method(layoutSubviews))]
        fn layout_subviews(&self) {
            let _: () = unsafe { msg_send![super(self), layoutSubviews] };
            if let Some(view) = self.ivars().view() {
                // 全画面の間は AVKit が別の所へ移している。
                if layout::is_placed_in(&view, self) {
                    view.setFrame(self.bounds());
                }
            }
        }

        #[unsafe(method(didMoveToWindow))]
        fn did_move_to_window(&self) {
            let _: () = unsafe { msg_send![super(self), didMoveToWindow] };
            // 全画面にすると窓から外れることがあるので、外れただけでは親を変えない。
            if self.window().is_some() {
                self.join_surrounding_controller();
            }
        }
    }
);

impl PlayerView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let controller = AVPlayerViewController::new(mtm);
        let this = Self::alloc(mtm).set_ivars(controller);
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        if let Some(view) = this.ivars().view() {
            this.addSubview(&view);
        }
        this
    }

    fn join_surrounding_controller(&self) {
        let controller: &UIViewController = self.ivars();
        let mut next = self.nextResponder();
        while let Some(responder) = next {
            if let Some(around) = responder.downcast_ref::<UIViewController>() {
                let joined = controller
                    .parentViewController()
                    .is_some_and(|parent| std::ptr::eq(&*parent, around));
                if !joined {
                    self.leave_controller();
                    around.addChildViewController(controller);
                    controller.didMoveToParentViewController(Some(around));
                }
                return;
            }
            next = responder.nextResponder();
        }
    }

    fn leave_controller(&self) {
        let controller = self.ivars();
        if controller.parentViewController().is_some() {
            controller.willMoveToParentViewController(None);
            controller.removeFromParentViewController();
        }
    }
}

// --------------------------------------------------------------- 再生の中身

/// The closure called when the playback state changes.
///
/// So that touching the same widget from inside the closure does not double-borrow,
/// it is taken out of the RefCell only for the duration of the call.
type StateCallback = RefCell<Option<Box<dyn FnMut(PlaybackState)>>>;

/// The closure called when the playback position advances.
type PositionCallback = RefCell<Option<Box<dyn FnMut(f64)>>>;

/// The playback object shared by video and audio.
///
/// A pair of `AVPlayerViewController` (screen) and `AVPlayer` (playback); both widgets hold it in
/// an `Rc`. The only difference is whether the picture is used.
struct PlaybackInner {
    native: Retained<PlayerView>,
    player: Retained<AVPlayer>,
    source: RefCell<String>,
    looping: Cell<bool>,
    autoplay: Cell<bool>,
    state: Cell<PlaybackState>,
    callback: StateCallback,
    position_callback: PositionCallback,
    /// The receiver of KVO and notifications. Held so that Drop can remove the
    /// registrations.
    observer: RefCell<Option<Retained<PlaybackObserver>>>,
    /// The observer that periodically reports the playback position. Held so that Drop
    /// can remove it.
    ///
    /// AVFoundation states explicitly that freeing it without calling
    /// `removeTimeObserver:` is undefined behavior, so it is always removed before
    /// being let go.
    time_observer: RefCell<Option<Retained<AnyObject>>>,
}

impl PlaybackInner {
    fn new(mtm: MainThreadMarker) -> Rc<Self> {
        let player = unsafe { AVPlayer::new(mtm) };
        // 末尾で止まったことを自分で扱うため、AVPlayer には何もさせない。
        unsafe { player.setActionAtItemEnd(AVPlayerActionAtItemEnd::Pause) };
        let native = PlayerView::new(mtm);
        native.ivars().set_player(Some(&player));

        let this = Rc::new(Self {
            native,
            player,
            source: RefCell::new(String::new()),
            looping: Cell::new(false),
            autoplay: Cell::new(false),
            state: Cell::new(PlaybackState::Idle),
            callback: RefCell::new(None),
            position_callback: RefCell::new(None),
            observer: RefCell::new(None),
            time_observer: RefCell::new(None),
        });

        // 再生位置は KVO では観測できない (AVFoundation のドキュメントが
        // 明記している)。定期的に呼ばれるブロックで受け取る。
        // キューに None を渡すとメインキューになるので、
        // ブロックはメインスレッドで走る = Rc を触ってよい。
        let weak = Rc::downgrade(&this);
        let block = RcBlock::new(move |time: CMTime| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            inner.emit_position(seconds(time).unwrap_or(0.0));
        });
        let token = unsafe {
            this.player
                .addPeriodicTimeObserverForInterval_queue_usingBlock(
                    CMTime::with_seconds(POSITION_INTERVAL, TIMESCALE),
                    None,
                    &block,
                )
        };
        *this.time_observer.borrow_mut() = Some(token);

        let observer = PlaybackObserver::new(mtm, Rc::downgrade(&this));
        unsafe {
            for key in [TIME_CONTROL_STATUS, PRESENTATION_SIZE] {
                this.player.addObserver_forKeyPath_options_context(
                    &observer,
                    &NSString::from_str(key),
                    objc2_foundation::NSKeyValueObservingOptions::New,
                    std::ptr::null_mut(),
                );
            }
            // 項目を差し替えても購読し直さずに済むよう、送り主は限定しない。
            // どの項目からの通知かは受け取ってから確かめる。
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                &observer,
                sel!(itemDidPlayToEnd:),
                Some(AVPlayerItemDidPlayToEndTimeNotification),
                None,
            );
        }
        *this.observer.borrow_mut() = Some(observer);
        this
    }

    fn set_source(&self, source: &str) {
        *self.source.borrow_mut() = source.to_string();
        let item = to_url(source).map(|url| {
            use_playback_audio();
            let mtm = MainThreadMarker::from(&*self.native);
            unsafe { AVPlayerItem::playerItemWithURL(&url, mtm) }
        });
        unsafe {
            self.player
                .replaceCurrentItemWithPlayerItem(item.as_deref())
        };
        self.emit(PlaybackState::Idle);
        if self.autoplay.get() && item.is_some() {
            self.play();
        }
    }

    fn play(&self) {
        // 末尾まで再生し終えた後の `play()` は、AVPlayer では何も起こらない。
        // 先頭へ戻してから再生し、他のバックエンドと同じ挙動にそろえる。
        if self.state.get() == PlaybackState::Ended {
            self.seek(0.0);
        }
        unsafe { self.player.play() };
    }

    fn pause(&self) {
        unsafe { self.player.pause() };
    }

    fn seek(&self, seconds: f64) {
        let time = unsafe { CMTime::with_seconds(seconds.max(0.0), TIMESCALE) };
        unsafe { self.player.seekToTime(time) };
        // 先頭へ戻したら「再生し終えた」ではなくなる。
        if self.state.get() == PlaybackState::Ended {
            self.emit(PlaybackState::Paused);
        }
    }

    /// The size of the picture once it is known. 0 without one.
    fn picture_size(&self) -> layout::Size {
        // SAFETY: 生きている項目の属性を、宣言どおりの型で読むだけ。
        let size: Option<CGSize> = unsafe {
            self.player
                .currentItem()
                .map(|item| msg_send![&*item, presentationSize])
        };
        size.map_or((0.0, 0.0), |size| (size.width, size.height))
    }

    fn position(&self) -> f64 {
        seconds(unsafe { self.player.currentTime() }).unwrap_or(0.0)
    }

    fn duration(&self) -> Option<f64> {
        let item = unsafe { self.player.currentItem() }?;
        seconds(unsafe { item.duration() })
    }

    /// Called from KVO and notifications; maps AVPlayer's state onto naui's state.
    fn sync_state(&self) {
        // メディアが無いときの AVPlayer は「一時停止」を名乗るが、
        // 止めたのではなく、まだ何も渡していないだけ。
        if unsafe { self.player.currentItem() }.is_none() {
            self.emit(PlaybackState::Idle);
            return;
        }
        let status = unsafe { self.player.timeControlStatus() };
        let state = if status == AVPlayerTimeControlStatus::Playing {
            PlaybackState::Playing
        } else if status == AVPlayerTimeControlStatus::WaitingToPlayAtSpecifiedRate {
            PlaybackState::Buffering
        } else if self.state.get() == PlaybackState::Ended {
            // 末尾で止まったことによる Paused。Ended のままにしておく。
            PlaybackState::Ended
        } else {
            PlaybackState::Paused
        };
        self.emit(state);
    }

    /// The notification that playback reached the end. Only those from the item
    /// currently playing are handled.
    fn item_did_play_to_end(&self, notification: &NSNotification) {
        let Some(sender) = notification.object() else {
            return;
        };
        let Some(current) = (unsafe { self.player.currentItem() }) else {
            return;
        };
        if !std::ptr::eq(
            &*sender as *const AnyObject,
            &*current as *const AVPlayerItem as _,
        ) {
            return;
        }
        if self.looping.get() {
            // 末尾では止まらない設定にしてあるので、鳴らしたまま先頭へ戻す。
            // `play()` は取りこぼしの保険 (何かの拍子に止まっていたとき用)。
            self.seek(0.0);
            unsafe { self.player.play() };
            return;
        }
        self.emit(PlaybackState::Ended);
    }

    /// Notifies the playback position.
    fn emit_position(&self, seconds: f64) {
        // 状態の通知と同じく、呼び出しの間だけ取り出して再入を避ける。
        let Some(mut f) = self.position_callback.borrow_mut().take() else {
            return;
        };
        f(seconds);
        let mut slot = self.position_callback.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }

    /// If the state changed, records and notifies it. Not called for repeats of the
    /// same state.
    fn emit(&self, state: PlaybackState) {
        if self.state.get() == state {
            return;
        }
        self.state.set(state);
        let Some(mut f) = self.callback.borrow_mut().take() else {
            return;
        };
        f(state);
        // 呼び出し中に差し替えられていたら、新しいほうを残す。
        let mut slot = self.callback.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

impl Drop for PlaybackInner {
    fn drop(&mut self) {
        self.native.leave_controller();
        // 定期観測は、外さずに解放すると未定義動作になる。
        if let Some(token) = self.time_observer.borrow_mut().take() {
            unsafe { self.player.removeTimeObserver(&token) };
        }
        // KVO を張ったまま AVPlayer を解放すると異常終了する。
        let Some(observer) = self.observer.borrow_mut().take() else {
            return;
        };
        unsafe {
            for key in [TIME_CONTROL_STATUS, PRESENTATION_SIZE] {
                self.player
                    .removeObserver_forKeyPath(&observer, &NSString::from_str(key));
            }
            NSNotificationCenter::defaultCenter().removeObserver(&observer);
        }
    }
}

/// Converts a CMTime to seconds. `None` if the time is not defined.
///
/// The duration is `indefinite` until loading finishes, so it is `None` meanwhile.
fn seconds(time: CMTime) -> Option<f64> {
    if !time.flags.contains(CMTimeFlags::Valid) || time.timescale == 0 {
        return None;
    }
    // Indefinite / ±Infinity は値ではなく状態を表す。
    if time.flags.intersects(CMTimeFlags::ImpliedValueFlagsMask) {
        return None;
    }
    Some(time.value as f64 / time.timescale as f64)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiPlaybackObserver"]
    #[ivars = Weak<PlaybackInner>]
    /// Relays AVPlayer's KVO and end-of-playback notifications to the Rust side.
    ///
    /// It holds the widget weakly. A strong reference would create a cycle, since the
    /// widget holds the observer, and it would never be freed.
    struct PlaybackObserver;

    unsafe impl NSObjectProtocol for PlaybackObserver {}

    impl PlaybackObserver {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            key_path: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&AnyObject>,
            _context: *mut c_void,
        ) {
            let Some(inner) = self.ivars().upgrade() else {
                return;
            };
            if key_path.is_some_and(|key| key.to_string() == PRESENTATION_SIZE) {
                layout::invalidate(&inner.native);
            } else {
                inner.sync_state();
            }
        }

        #[unsafe(method(itemDidPlayToEnd:))]
        fn item_did_play_to_end(&self, notification: &NSNotification) {
            if let Some(inner) = self.ivars().upgrade() {
                inner.item_did_play_to_end(notification);
            }
        }
    }
);

impl PlaybackObserver {
    fn new(mtm: MainThreadMarker, inner: Weak<PlaybackInner>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(inner);
        unsafe { msg_send![super(this), init] }
    }
}

/// Adds the playback API shared by video and audio.
///
/// The only difference between the two is whether the picture is used, so every
/// operation has the same shape.
macro_rules! impl_playback {
    ($t:ty) => {
        impl $t {
            /// The location currently specified (exactly the string that was passed).
            pub fn source(&self) -> String {
                self.0.source.borrow().clone()
            }

            /// The location of the media to play. Either a file path or a URL.
            ///
            /// Calling it stops playback, and the state returns to [`PlaybackState::Idle`].
            /// Passing an empty string removes the media.
            pub fn set_source(&self, source: &str) {
                self.0.set_source(source);
            }

            /// Starts playback.
            ///
            /// Called after playing to the end, it goes back to the start before playing.
            pub fn play(&self) {
                self.0.play();
            }

            /// Pauses.
            pub fn pause(&self) {
                self.0.pause();
            }

            /// The current playback state.
            pub fn state(&self) -> PlaybackState {
                self.0.state.get()
            }

            /// Whether it is playing.
            pub fn is_playing(&self) -> bool {
                self.0.state.get().is_playing()
            }

            /// Sets the playback position in seconds. Negative values are treated as the start.
            pub fn seek(&self, seconds: f64) {
                self.0.seek(seconds);
            }

            /// The current playback position (seconds).
            pub fn position(&self) -> f64 {
                self.0.position()
            }

            /// The length of the media (seconds). **`None` until loading finishes.**
            ///
            /// Also returns `None` for streams whose length is undefined (live streams and so
            /// on).
            pub fn duration(&self) -> Option<f64> {
                self.0.duration()
            }

            /// The volume (0.0..=1.0). Out-of-range values are clamped.
            pub fn set_volume(&self, volume: f64) {
                unsafe { self.0.player.setVolume(volume.clamp(0.0, 1.0) as f32) };
            }

            pub fn volume(&self) -> f64 {
                unsafe { self.0.player.volume() as f64 }
            }

            /// Mutes it. Only the sound stops; the volume value is kept.
            pub fn set_muted(&self, muted: bool) {
                unsafe { self.0.player.setMuted(muted) };
            }

            pub fn is_muted(&self) -> bool {
                unsafe { self.0.player.isMuted() }
            }

            /// After playing to the end, goes back to the start and repeats.
            pub fn set_loop(&self, looping: bool) {
                self.0.looping.set(looping);
                // 繰り返すなら末尾で止めさせない。止めてしまうと、先頭へ
                // 戻して鳴らし直すまでの間だけ「一時停止」が通知され、
                // 繰り返しているのに再生が途切れたように見える。
                let action = if looping {
                    AVPlayerActionAtItemEnd::None
                } else {
                    AVPlayerActionAtItemEnd::Pause
                };
                unsafe { self.0.player.setActionAtItemEnd(action) };
            }

            pub fn is_loop(&self) -> bool {
                self.0.looping.get()
            }

            /// Starts playing automatically when media is specified.
            ///
            /// If a location is already specified and it has never played, playback starts with
            /// this call.
            pub fn set_autoplay(&self, autoplay: bool) {
                self.0.autoplay.set(autoplay);
                if autoplay
                    && self.0.state.get() == PlaybackState::Idle
                    && !self.0.source.borrow().is_empty()
                {
                    self.0.play();
                }
            }

            /// Whether to show the native playback controls (shown by default).
            pub fn set_controls(&self, controls: bool) {
                self.0.native.ivars().set_shows_playback_controls(controls);
            }

            /// Called when the playback state changes. Setting it again removes the previous
            /// one.
            ///
            /// It arrives not only when the app calls [`play`](Self::play) but **also when the
            /// user operates the playback controls**.
            pub fn on_state_change(&self, f: impl FnMut(PlaybackState) + 'static) {
                *self.0.callback.borrow_mut() = Some(Box::new(f));
            }

            /// Called with the position (seconds) every time the playback position advances.
            ///
            /// For keeping a seek bar in step with playback. The native side decides the
            /// interval, but it is about four times a second, and it also arrives right after
            /// playback starts, stops or seeks. **It is not called while not playing.**
            pub fn on_position_change(&self, f: impl FnMut(f64) + 'static) {
                *self.0.position_callback.borrow_mut() = Some(Box::new(f));
            }
        }
    };
}

// ------------------------------------------------------------------ Video

/// Video (AVKit's `AVPlayerViewController`).
///
/// On an axis without a set size it asks for the size of the picture once that is known,
/// made smaller to fit the width there is. Give it a size of its own to keep the layout
/// still while the media loads.
///
/// Playing is heard even with the ringer switched off: naui puts the app's
/// `AVAudioSession` into the playback category, unless the app has chosen one itself.
#[derive(Clone)]
pub struct Video(Rc<PlaybackInner>);
impl_widget!(Video);
impl_playback!(Video);

impl Video {
    pub(crate) fn new(mtm: MainThreadMarker, source: &str) -> Self {
        let this = Self(PlaybackInner::new(mtm));
        layout::set_shrinks(&this.0.native, true);
        let weak = Rc::downgrade(&this.0);
        layout::set_natural(&this.0.native, move |available| {
            weak.upgrade().map_or((0.0, 0.0), |inner| {
                shrunk_to(inner.picture_size(), available.width, true)
            })
        });
        this.set_fit(Fit::default());
        this.set_source(source);
        this
    }

    /// How the picture is fitted. Mapped onto AVPlayerLayer's videoGravity.
    ///
    /// AVFoundation has no "place at actual size", so [`Fit::None`] is treated the
    /// same as [`Fit::Contain`].
    pub fn set_fit(&self, fit: Fit) {
        let gravity: Option<&AVLayerVideoGravity> = unsafe {
            match fit {
                Fit::Contain | Fit::None => AVLayerVideoGravityResizeAspect,
                Fit::Cover => AVLayerVideoGravityResizeAspectFill,
                Fit::Fill => AVLayerVideoGravityResize,
            }
        };
        if let Some(gravity) = gravity {
            self.0.native.ivars().set_video_gravity(gravity);
        }
    }
}

// ------------------------------------------------------------------ Audio

/// Audio (AVKit's `AVPlayerViewController`; with no picture, only the playback controls
/// are visible).
///
/// UIKit has no standalone "audio player" control. The controls are AVKit's, the same as
/// a video's, so they need more height than the other platforms' playback bars.
///
/// Like [`Video`], it is heard with the ringer switched off.
#[derive(Clone)]
pub struct Audio(Rc<PlaybackInner>);
impl_widget!(Audio);
impl_playback!(Audio);

impl Audio {
    /// The minimum height at which the playback controls are usable.
    const CONTROLS_HEIGHT: f64 = 120.0;

    pub(crate) fn new(mtm: MainThreadMarker, source: &str) -> Self {
        let this = Self(PlaybackInner::new(mtm));
        layout::set_natural(&this.0.native, |_| (0.0, 0.0));
        // 映像が無いと大きさを求めるものが無く、操作部ごと潰れてしまう。`set_sizing`
        // を呼べば置き換わる。
        this.set_sizing(Sizing::fill_width().min_height(Self::CONTROLS_HEIGHT));
        this.set_source(source);
        this
    }
}
