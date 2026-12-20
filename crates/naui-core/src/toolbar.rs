//! Toolbar items and icons.

/// The kinds of actions that can be placed on a toolbar.
///
/// Toolbars show icons on every platform, but icons are named differently per
/// platform (SF Symbols names on macOS, icon theme names on Linux, Segoe Fluent
/// Icons code points on Windows). naui takes **only the kind of action** and maps
/// it to the platform's standard icon.
///
/// ```
/// # use naui_core::ToolbarIcon;
/// assert_eq!(ToolbarIcon::Save.sf_symbol(), "square.and.arrow.down");
/// assert_eq!(ToolbarIcon::Save.icon_name(), "document-save-symbolic");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolbarIcon {
    /// New.
    New,
    /// Open.
    Open,
    /// Save.
    Save,
    /// Add.
    Add,
    /// Remove.
    Remove,
    /// Delete (trash).
    Delete,
    /// Edit.
    Edit,
    /// Copy.
    Copy,
    /// Cut.
    Cut,
    /// Paste.
    Paste,
    /// Undo.
    Undo,
    /// Redo.
    Redo,
    /// Search.
    Search,
    /// Reload.
    Refresh,
    /// Share.
    Share,
    /// Settings.
    Settings,
    /// Back.
    Back,
    /// Forward.
    Forward,
    /// Print.
    Print,
    /// Info.
    Info,
    /// Sound on (a speaker with waves), such as reading aloud. Pair it with
    /// [`SpeakerOff`](Self::SpeakerOff) to show a setting that is on or off.
    Speaker,
    /// Sound off (a speaker crossed out).
    SpeakerOff,
    /// Close (an ×), such as closing a panel or a tab.
    Close,
    /// Clear (an × in a circle), such as emptying a text field.
    Clear,
    /// Done (a check mark).
    Done,
    /// Menu (three horizontal lines).
    Menu,
    /// More actions (three dots).
    More,
    /// Up.
    Up,
    /// Down.
    Down,
    /// Home.
    Home,
    /// Help (a question mark).
    Help,
    /// Warning (an exclamation mark in a triangle).
    Warning,
    /// Error (an exclamation mark in a circle).
    Error,
    /// Zoom in.
    ZoomIn,
    /// Zoom out.
    ZoomOut,
    /// Enter full screen.
    Fullscreen,
    /// Leave full screen.
    ExitFullscreen,
    /// Show or hide a sidebar.
    Sidebar,
    /// Show as a grid.
    GridView,
    /// Show as a list.
    ListView,
    /// Play.
    Play,
    /// Pause.
    Pause,
    /// Stop.
    Stop,
    /// Record.
    Record,
    /// Go to the previous track or the start.
    SkipBackward,
    /// Go to the next track.
    SkipForward,
    /// Rewind.
    SeekBackward,
    /// Fast forward.
    SeekForward,
    /// Shuffle.
    Shuffle,
    /// Repeat.
    Repeat,
    /// Repeat one item.
    RepeatOne,
    /// Microphone on. Pair it with [`MicrophoneOff`](Self::MicrophoneOff) like
    /// [`Speaker`](Self::Speaker).
    Microphone,
    /// Microphone off (a microphone crossed out).
    MicrophoneOff,
    /// Camera (take a photo).
    Camera,
    /// Video (a film strip). Not a video camera: the camera symbol on Apple
    /// platforms may only refer to FaceTime.
    Video,
    /// Image.
    Image,
    /// Document.
    Document,
    /// New folder.
    NewFolder,
    /// Save as.
    SaveAs,
    /// Attach (a paper clip).
    Attach,
    /// Link.
    Link,
    /// Send (a paper plane).
    Send,
    /// Reply.
    Reply,
    /// Calendar.
    Calendar,
    /// History (a clock with a turning arrow).
    History,
    /// Not a favorite (an outlined star). Pair it with
    /// [`StarFilled`](Self::StarFilled).
    Star,
    /// A favorite (a filled star).
    StarFilled,
    /// Bookmark.
    Bookmark,
    /// Pin.
    Pin,
    /// Locked. Pair it with [`Unlock`](Self::Unlock).
    Lock,
    /// Unlocked.
    Unlock,
    /// Show (an eye), such as revealing a password. Pair it with
    /// [`Hide`](Self::Hide).
    Show,
    /// Hide (an eye crossed out).
    ///
    /// On Windows the glyph is only in Segoe Fluent Icons (Windows 11). Windows 10
    /// without that font falls back to Segoe MDL2 Assets, which has no crossed-out
    /// eye, so the icon is blank there.
    Hide,
    /// A person or an account.
    User,
    /// A place (a map pin).
    Location,
    /// Call (a phone handset).
    Call,
    /// Bold.
    Bold,
    /// Italic.
    Italic,
    /// Underline.
    Underline,
    /// Strikethrough.
    Strikethrough,
    /// Align to the left.
    AlignLeft,
    /// Align to the center.
    AlignCenter,
    /// Align to the right.
    AlignRight,
    /// Font.
    Font,
    /// Color (a palette).
    Color,
    /// Power.
    Power,
    /// Emoji (a smiling face).
    Emoji,
}

impl ToolbarIcon {
    /// Every kind. Used to check that the mapping tables are exhaustive.
    pub const ALL: [ToolbarIcon; 87] = [
        ToolbarIcon::New,
        ToolbarIcon::Open,
        ToolbarIcon::Save,
        ToolbarIcon::Add,
        ToolbarIcon::Remove,
        ToolbarIcon::Delete,
        ToolbarIcon::Edit,
        ToolbarIcon::Copy,
        ToolbarIcon::Cut,
        ToolbarIcon::Paste,
        ToolbarIcon::Undo,
        ToolbarIcon::Redo,
        ToolbarIcon::Search,
        ToolbarIcon::Refresh,
        ToolbarIcon::Share,
        ToolbarIcon::Settings,
        ToolbarIcon::Back,
        ToolbarIcon::Forward,
        ToolbarIcon::Print,
        ToolbarIcon::Info,
        ToolbarIcon::Speaker,
        ToolbarIcon::SpeakerOff,
        ToolbarIcon::Close,
        ToolbarIcon::Clear,
        ToolbarIcon::Done,
        ToolbarIcon::Menu,
        ToolbarIcon::More,
        ToolbarIcon::Up,
        ToolbarIcon::Down,
        ToolbarIcon::Home,
        ToolbarIcon::Help,
        ToolbarIcon::Warning,
        ToolbarIcon::Error,
        ToolbarIcon::ZoomIn,
        ToolbarIcon::ZoomOut,
        ToolbarIcon::Fullscreen,
        ToolbarIcon::ExitFullscreen,
        ToolbarIcon::Sidebar,
        ToolbarIcon::GridView,
        ToolbarIcon::ListView,
        ToolbarIcon::Play,
        ToolbarIcon::Pause,
        ToolbarIcon::Stop,
        ToolbarIcon::Record,
        ToolbarIcon::SkipBackward,
        ToolbarIcon::SkipForward,
        ToolbarIcon::SeekBackward,
        ToolbarIcon::SeekForward,
        ToolbarIcon::Shuffle,
        ToolbarIcon::Repeat,
        ToolbarIcon::RepeatOne,
        ToolbarIcon::Microphone,
        ToolbarIcon::MicrophoneOff,
        ToolbarIcon::Camera,
        ToolbarIcon::Video,
        ToolbarIcon::Image,
        ToolbarIcon::Document,
        ToolbarIcon::NewFolder,
        ToolbarIcon::SaveAs,
        ToolbarIcon::Attach,
        ToolbarIcon::Link,
        ToolbarIcon::Send,
        ToolbarIcon::Reply,
        ToolbarIcon::Calendar,
        ToolbarIcon::History,
        ToolbarIcon::Star,
        ToolbarIcon::StarFilled,
        ToolbarIcon::Bookmark,
        ToolbarIcon::Pin,
        ToolbarIcon::Lock,
        ToolbarIcon::Unlock,
        ToolbarIcon::Show,
        ToolbarIcon::Hide,
        ToolbarIcon::User,
        ToolbarIcon::Location,
        ToolbarIcon::Call,
        ToolbarIcon::Bold,
        ToolbarIcon::Italic,
        ToolbarIcon::Underline,
        ToolbarIcon::Strikethrough,
        ToolbarIcon::AlignLeft,
        ToolbarIcon::AlignCenter,
        ToolbarIcon::AlignRight,
        ToolbarIcon::Font,
        ToolbarIcon::Color,
        ToolbarIcon::Power,
        ToolbarIcon::Emoji,
    ];

    /// The SF Symbols name used on macOS (AppKit) and iOS (UIKit).
    ///
    /// An icon that points along the reading direction uses the symbol named by
    /// `forward` / `backward` / `leading` rather than `right` / `left`: SF Symbols
    /// draws those mirrored in a right-to-left app, as `Back`, `Undo`, `Reply` and
    /// `Sidebar` (the sidebar sits at the right there) should be. A `left` or
    /// `right` symbol keeps its direction, which is right for `AlignLeft` and
    /// `AlignRight`. The playback icons (`Play`, `SkipForward` and the others) are
    /// not mirrored either, following the direction of time on the tape.
    ///
    /// ```
    /// # use naui_core::ToolbarIcon;
    /// assert_eq!(ToolbarIcon::Reply.sf_symbol(), "arrowshape.turn.up.backward");
    /// ```
    pub fn sf_symbol(self) -> &'static str {
        match self {
            ToolbarIcon::New => "doc.badge.plus",
            ToolbarIcon::Open => "folder",
            ToolbarIcon::Save => "square.and.arrow.down",
            ToolbarIcon::Add => "plus",
            ToolbarIcon::Remove => "minus",
            ToolbarIcon::Delete => "trash",
            ToolbarIcon::Edit => "pencil",
            ToolbarIcon::Copy => "doc.on.doc",
            ToolbarIcon::Cut => "scissors",
            ToolbarIcon::Paste => "doc.on.clipboard",
            ToolbarIcon::Undo => "arrow.uturn.backward",
            ToolbarIcon::Redo => "arrow.uturn.forward",
            ToolbarIcon::Search => "magnifyingglass",
            ToolbarIcon::Refresh => "arrow.clockwise",
            ToolbarIcon::Share => "square.and.arrow.up",
            ToolbarIcon::Settings => "gearshape",
            ToolbarIcon::Back => "chevron.backward",
            ToolbarIcon::Forward => "chevron.forward",
            ToolbarIcon::Print => "printer",
            ToolbarIcon::Info => "info.circle",
            ToolbarIcon::Speaker => "speaker.wave.2",
            ToolbarIcon::SpeakerOff => "speaker.slash",
            ToolbarIcon::Close => "xmark",
            ToolbarIcon::Clear => "xmark.circle",
            ToolbarIcon::Done => "checkmark",
            ToolbarIcon::Menu => "line.horizontal.3",
            ToolbarIcon::More => "ellipsis",
            ToolbarIcon::Up => "chevron.up",
            ToolbarIcon::Down => "chevron.down",
            ToolbarIcon::Home => "house",
            ToolbarIcon::Help => "questionmark.circle",
            ToolbarIcon::Warning => "exclamationmark.triangle",
            ToolbarIcon::Error => "exclamationmark.circle",
            ToolbarIcon::ZoomIn => "plus.magnifyingglass",
            ToolbarIcon::ZoomOut => "minus.magnifyingglass",
            ToolbarIcon::Fullscreen => "arrow.up.left.and.arrow.down.right",
            ToolbarIcon::ExitFullscreen => "arrow.down.right.and.arrow.up.left",
            ToolbarIcon::Sidebar => "sidebar.leading",
            ToolbarIcon::GridView => "square.grid.2x2",
            ToolbarIcon::ListView => "list.bullet",
            ToolbarIcon::Play => "play.fill",
            ToolbarIcon::Pause => "pause.fill",
            ToolbarIcon::Stop => "stop.fill",
            ToolbarIcon::Record => "record.circle",
            ToolbarIcon::SkipBackward => "backward.end.fill",
            ToolbarIcon::SkipForward => "forward.end.fill",
            ToolbarIcon::SeekBackward => "backward.fill",
            ToolbarIcon::SeekForward => "forward.fill",
            ToolbarIcon::Shuffle => "shuffle",
            ToolbarIcon::Repeat => "repeat",
            ToolbarIcon::RepeatOne => "repeat.1",
            ToolbarIcon::Microphone => "mic",
            ToolbarIcon::MicrophoneOff => "mic.slash",
            ToolbarIcon::Camera => "camera",
            ToolbarIcon::Video => "film",
            ToolbarIcon::Image => "photo",
            ToolbarIcon::Document => "doc",
            ToolbarIcon::NewFolder => "folder.badge.plus",
            ToolbarIcon::SaveAs => "square.and.arrow.down.on.square",
            ToolbarIcon::Attach => "paperclip",
            ToolbarIcon::Link => "link",
            ToolbarIcon::Send => "paperplane",
            ToolbarIcon::Reply => "arrowshape.turn.up.backward",
            ToolbarIcon::Calendar => "calendar",
            ToolbarIcon::History => "clock.arrow.circlepath",
            ToolbarIcon::Star => "star",
            ToolbarIcon::StarFilled => "star.fill",
            ToolbarIcon::Bookmark => "bookmark",
            ToolbarIcon::Pin => "pin",
            ToolbarIcon::Lock => "lock",
            ToolbarIcon::Unlock => "lock.open",
            ToolbarIcon::Show => "eye",
            ToolbarIcon::Hide => "eye.slash",
            ToolbarIcon::User => "person",
            ToolbarIcon::Location => "mappin.and.ellipse",
            ToolbarIcon::Call => "phone",
            ToolbarIcon::Bold => "bold",
            ToolbarIcon::Italic => "italic",
            ToolbarIcon::Underline => "underline",
            ToolbarIcon::Strikethrough => "strikethrough",
            ToolbarIcon::AlignLeft => "text.alignleft",
            ToolbarIcon::AlignCenter => "text.aligncenter",
            ToolbarIcon::AlignRight => "text.alignright",
            ToolbarIcon::Font => "textformat",
            ToolbarIcon::Color => "paintpalette",
            ToolbarIcon::Power => "power",
            ToolbarIcon::Emoji => "face.smiling",
        }
    }

    /// The icon theme name used on Linux (GTK4) (a freedesktop standard name).
    pub fn icon_name(self) -> &'static str {
        match self {
            ToolbarIcon::New => "document-new-symbolic",
            ToolbarIcon::Open => "document-open-symbolic",
            ToolbarIcon::Save => "document-save-symbolic",
            ToolbarIcon::Add => "list-add-symbolic",
            ToolbarIcon::Remove => "list-remove-symbolic",
            ToolbarIcon::Delete => "user-trash-symbolic",
            ToolbarIcon::Edit => "document-edit-symbolic",
            ToolbarIcon::Copy => "edit-copy-symbolic",
            ToolbarIcon::Cut => "edit-cut-symbolic",
            ToolbarIcon::Paste => "edit-paste-symbolic",
            ToolbarIcon::Undo => "edit-undo-symbolic",
            ToolbarIcon::Redo => "edit-redo-symbolic",
            ToolbarIcon::Search => "system-search-symbolic",
            ToolbarIcon::Refresh => "view-refresh-symbolic",
            // `emblem-shared-symbolic` は Adwaita の新しい版 (51 で確認) から消えた。
            ToolbarIcon::Share => "send-to-symbolic",
            ToolbarIcon::Settings => "preferences-system-symbolic",
            ToolbarIcon::Back => "go-previous-symbolic",
            ToolbarIcon::Forward => "go-next-symbolic",
            ToolbarIcon::Print => "document-print-symbolic",
            ToolbarIcon::Info => "dialog-information-symbolic",
            ToolbarIcon::Speaker => "audio-volume-high-symbolic",
            ToolbarIcon::SpeakerOff => "audio-volume-muted-symbolic",
            ToolbarIcon::Close => "window-close-symbolic",
            ToolbarIcon::Clear => "edit-clear-symbolic",
            ToolbarIcon::Done => "object-select-symbolic",
            ToolbarIcon::Menu => "open-menu-symbolic",
            ToolbarIcon::More => "view-more-horizontal-symbolic",
            ToolbarIcon::Up => "go-up-symbolic",
            ToolbarIcon::Down => "go-down-symbolic",
            ToolbarIcon::Home => "go-home-symbolic",
            ToolbarIcon::Help => "dialog-question-symbolic",
            ToolbarIcon::Warning => "dialog-warning-symbolic",
            ToolbarIcon::Error => "dialog-error-symbolic",
            ToolbarIcon::ZoomIn => "zoom-in-symbolic",
            ToolbarIcon::ZoomOut => "zoom-out-symbolic",
            ToolbarIcon::Fullscreen => "view-fullscreen-symbolic",
            ToolbarIcon::ExitFullscreen => "view-restore-symbolic",
            ToolbarIcon::Sidebar => "sidebar-show-symbolic",
            ToolbarIcon::GridView => "view-grid-symbolic",
            ToolbarIcon::ListView => "view-list-symbolic",
            ToolbarIcon::Play => "media-playback-start-symbolic",
            ToolbarIcon::Pause => "media-playback-pause-symbolic",
            ToolbarIcon::Stop => "media-playback-stop-symbolic",
            ToolbarIcon::Record => "media-record-symbolic",
            ToolbarIcon::SkipBackward => "media-skip-backward-symbolic",
            ToolbarIcon::SkipForward => "media-skip-forward-symbolic",
            ToolbarIcon::SeekBackward => "media-seek-backward-symbolic",
            ToolbarIcon::SeekForward => "media-seek-forward-symbolic",
            ToolbarIcon::Shuffle => "media-playlist-shuffle-symbolic",
            ToolbarIcon::Repeat => "media-playlist-repeat-symbolic",
            ToolbarIcon::RepeatOne => "media-playlist-repeat-song-symbolic",
            ToolbarIcon::Microphone => "audio-input-microphone-symbolic",
            ToolbarIcon::MicrophoneOff => "microphone-sensitivity-muted-symbolic",
            ToolbarIcon::Camera => "camera-photo-symbolic",
            ToolbarIcon::Video => "video-x-generic-symbolic",
            ToolbarIcon::Image => "image-x-generic-symbolic",
            ToolbarIcon::Document => "text-x-generic-symbolic",
            ToolbarIcon::NewFolder => "folder-new-symbolic",
            ToolbarIcon::SaveAs => "document-save-as-symbolic",
            ToolbarIcon::Attach => "mail-attachment-symbolic",
            ToolbarIcon::Link => "insert-link-symbolic",
            ToolbarIcon::Send => "mail-send-symbolic",
            ToolbarIcon::Reply => "mail-reply-sender-symbolic",
            ToolbarIcon::Calendar => "x-office-calendar-symbolic",
            ToolbarIcon::History => "document-open-recent-symbolic",
            ToolbarIcon::Star => "non-starred-symbolic",
            ToolbarIcon::StarFilled => "starred-symbolic",
            ToolbarIcon::Bookmark => "user-bookmarks-symbolic",
            ToolbarIcon::Pin => "view-pin-symbolic",
            ToolbarIcon::Lock => "changes-prevent-symbolic",
            ToolbarIcon::Unlock => "changes-allow-symbolic",
            ToolbarIcon::Show => "view-reveal-symbolic",
            ToolbarIcon::Hide => "view-conceal-symbolic",
            ToolbarIcon::User => "avatar-default-symbolic",
            ToolbarIcon::Location => "mark-location-symbolic",
            ToolbarIcon::Call => "call-start-symbolic",
            ToolbarIcon::Bold => "format-text-bold-symbolic",
            ToolbarIcon::Italic => "format-text-italic-symbolic",
            ToolbarIcon::Underline => "format-text-underline-symbolic",
            ToolbarIcon::Strikethrough => "format-text-strikethrough-symbolic",
            ToolbarIcon::AlignLeft => "format-justify-left-symbolic",
            ToolbarIcon::AlignCenter => "format-justify-center-symbolic",
            ToolbarIcon::AlignRight => "format-justify-right-symbolic",
            ToolbarIcon::Font => "font-x-generic-symbolic",
            ToolbarIcon::Color => "applications-graphics-symbolic",
            ToolbarIcon::Power => "system-shutdown-symbolic",
            ToolbarIcon::Emoji => "face-smile-symbolic",
        }
    }

    /// The Segoe Fluent Icons character used on Windows (WinUI 3).
    pub fn fluent_glyph(self) -> char {
        match self {
            ToolbarIcon::New => '\u{E7C3}',
            ToolbarIcon::Open => '\u{E8E5}',
            ToolbarIcon::Save => '\u{E74E}',
            ToolbarIcon::Add => '\u{E710}',
            ToolbarIcon::Remove => '\u{E738}',
            ToolbarIcon::Delete => '\u{E74D}',
            ToolbarIcon::Edit => '\u{E70F}',
            ToolbarIcon::Copy => '\u{E8C8}',
            ToolbarIcon::Cut => '\u{E8C6}',
            ToolbarIcon::Paste => '\u{E77F}',
            ToolbarIcon::Undo => '\u{E7A7}',
            ToolbarIcon::Redo => '\u{E7A6}',
            ToolbarIcon::Search => '\u{E721}',
            ToolbarIcon::Refresh => '\u{E72C}',
            ToolbarIcon::Share => '\u{E72D}',
            ToolbarIcon::Settings => '\u{E713}',
            ToolbarIcon::Back => '\u{E72B}',
            ToolbarIcon::Forward => '\u{E72A}',
            ToolbarIcon::Print => '\u{E749}',
            ToolbarIcon::Info => '\u{E946}',
            ToolbarIcon::Speaker => '\u{E767}',
            ToolbarIcon::SpeakerOff => '\u{E74F}',
            ToolbarIcon::Close => '\u{E711}',
            ToolbarIcon::Clear => '\u{EA39}',
            ToolbarIcon::Done => '\u{E73E}',
            ToolbarIcon::Menu => '\u{E700}',
            ToolbarIcon::More => '\u{E712}',
            ToolbarIcon::Up => '\u{E74A}',
            ToolbarIcon::Down => '\u{E74B}',
            ToolbarIcon::Home => '\u{E80F}',
            ToolbarIcon::Help => '\u{E897}',
            ToolbarIcon::Warning => '\u{E7BA}',
            ToolbarIcon::Error => '\u{E783}',
            ToolbarIcon::ZoomIn => '\u{E8A3}',
            ToolbarIcon::ZoomOut => '\u{E71F}',
            ToolbarIcon::Fullscreen => '\u{E740}',
            ToolbarIcon::ExitFullscreen => '\u{E73F}',
            ToolbarIcon::Sidebar => '\u{E90C}',
            ToolbarIcon::GridView => '\u{E8A9}',
            ToolbarIcon::ListView => '\u{EA37}',
            ToolbarIcon::Play => '\u{E768}',
            ToolbarIcon::Pause => '\u{E769}',
            ToolbarIcon::Stop => '\u{E71A}',
            ToolbarIcon::Record => '\u{E7C8}',
            ToolbarIcon::SkipBackward => '\u{E892}',
            ToolbarIcon::SkipForward => '\u{E893}',
            ToolbarIcon::SeekBackward => '\u{EB9E}',
            ToolbarIcon::SeekForward => '\u{EB9D}',
            ToolbarIcon::Shuffle => '\u{E8B1}',
            ToolbarIcon::Repeat => '\u{E8EE}',
            ToolbarIcon::RepeatOne => '\u{E8ED}',
            ToolbarIcon::Microphone => '\u{E720}',
            ToolbarIcon::MicrophoneOff => '\u{EC54}',
            ToolbarIcon::Camera => '\u{E722}',
            ToolbarIcon::Video => '\u{E8B2}',
            ToolbarIcon::Image => '\u{E8B9}',
            ToolbarIcon::Document => '\u{E8A5}',
            ToolbarIcon::NewFolder => '\u{E8F4}',
            ToolbarIcon::SaveAs => '\u{E792}',
            ToolbarIcon::Attach => '\u{E723}',
            ToolbarIcon::Link => '\u{E71B}',
            ToolbarIcon::Send => '\u{E724}',
            ToolbarIcon::Reply => '\u{E97A}',
            ToolbarIcon::Calendar => '\u{E787}',
            ToolbarIcon::History => '\u{E81C}',
            ToolbarIcon::Star => '\u{E734}',
            ToolbarIcon::StarFilled => '\u{E735}',
            ToolbarIcon::Bookmark => '\u{E8A4}',
            ToolbarIcon::Pin => '\u{E718}',
            ToolbarIcon::Lock => '\u{E72E}',
            ToolbarIcon::Unlock => '\u{E785}',
            ToolbarIcon::Show => '\u{E890}',
            ToolbarIcon::Hide => '\u{ED1A}',
            ToolbarIcon::User => '\u{E77B}',
            ToolbarIcon::Location => '\u{E707}',
            ToolbarIcon::Call => '\u{E717}',
            ToolbarIcon::Bold => '\u{E8DD}',
            ToolbarIcon::Italic => '\u{E8DB}',
            ToolbarIcon::Underline => '\u{E8DC}',
            ToolbarIcon::Strikethrough => '\u{EDE0}',
            ToolbarIcon::AlignLeft => '\u{E8E4}',
            ToolbarIcon::AlignCenter => '\u{E8E3}',
            ToolbarIcon::AlignRight => '\u{E8E2}',
            ToolbarIcon::Font => '\u{E8D2}',
            ToolbarIcon::Color => '\u{E790}',
            ToolbarIcon::Power => '\u{E7E8}',
            ToolbarIcon::Emoji => '\u{E76E}',
        }
    }

    /// The SVG contents used on the Web (24x24 coordinate space, line drawing).
    ///
    /// Browsers have no OS icon theme, so this is the one place where naui owns the
    /// shapes. The color follows `currentColor`, so it blends in with the browser's
    /// color scheme.
    pub fn svg_path(self) -> &'static str {
        match self {
            ToolbarIcon::New => {
                "M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h6M14 3l5 5M14 3v5h5M18 14v6M15 17h6"
            }
            ToolbarIcon::Open => "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
            ToolbarIcon::Save => "M12 3v11M8 10l4 4 4-4M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2",
            ToolbarIcon::Add => "M12 5v14M5 12h14",
            ToolbarIcon::Remove => "M5 12h14",
            ToolbarIcon::Delete => "M4 7h16M10 7V5h4v2M6 7l1 13h10l1-13M10 11v6M14 11v6",
            ToolbarIcon::Edit => "M4 20h4L20 8l-4-4L4 16zM14 6l4 4",
            ToolbarIcon::Copy => "M9 9h10v12H9zM5 15V3h10v2",
            ToolbarIcon::Cut => "M6 4l12 14M18 4L6 18M7 21a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5M17 21a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5",
            ToolbarIcon::Paste => "M8 5H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2h-2M9 5V3h6v2z",
            ToolbarIcon::Undo => "M9 8H5V4M5 8a8 8 0 1 1-1.6 6",
            ToolbarIcon::Redo => "M15 8h4V4M19 8a8 8 0 1 0 1.6 6",
            ToolbarIcon::Search => "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14M20 20l-4-4",
            ToolbarIcon::Refresh => "M20 12a8 8 0 1 1-2.3-5.7M20 4v5h-5",
            ToolbarIcon::Share => "M12 16V4M8 8l4-4 4 4M4 15v4a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-4",
            ToolbarIcon::Settings => {
                "M12 15.5a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.2 2.2M16.9 16.9l2.2 2.2M19.1 4.9l-2.2 2.2M7.1 16.9l-2.2 2.2"
            }
            ToolbarIcon::Back => "M15 5l-7 7 7 7",
            ToolbarIcon::Forward => "M9 5l7 7-7 7",
            ToolbarIcon::Print => "M7 9V3h10v6M7 19H5a2 2 0 0 1-2-2v-5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2h-2M7 15h10v6H7z",
            ToolbarIcon::Info => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18M12 11v6M12 7.5v.5",
            ToolbarIcon::Speaker => "M4 9h4l5-4v14l-5-4H4zM16.5 8.5a5 5 0 0 1 0 7M19 6a8.5 8.5 0 0 1 0 12",
            ToolbarIcon::SpeakerOff => "M4 9h4l5-4v14l-5-4H4zM16 9l6 6M22 9l-6 6",
            ToolbarIcon::Close => "M6 6l12 12M18 6L6 18",
            ToolbarIcon::Clear => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18M9 9l6 6M15 9l-6 6",
            ToolbarIcon::Done => "M5 12.5l4.5 4.5L19 7",
            ToolbarIcon::Menu => "M4 7h16M4 12h16M4 17h16",
            ToolbarIcon::More => {
                "M5 12a1 1 0 1 0 2 0 1 1 0 1 0-2 0M11 12a1 1 0 1 0 2 0 1 1 0 1 0-2 0M17 12a1 1 0 1 0 2 0 1 1 0 1 0-2 0"
            }
            ToolbarIcon::Up => "M5 15l7-7 7 7",
            ToolbarIcon::Down => "M5 9l7 7 7-7",
            ToolbarIcon::Home => "M4 10.5L12 4l8 6.5M6 9v11h4v-6h4v6h4V9",
            ToolbarIcon::Help => {
                "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18M9.5 9.5a2.5 2.5 0 1 1 3.5 2.3c-.6.3-1 .9-1 1.6v.6M12 17v.5"
            }
            ToolbarIcon::Warning => "M12 4L2.5 20h19zM12 10v4.5M12 17.5v.5",
            ToolbarIcon::Error => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18M12 7v6M12 16.5v.5",
            ToolbarIcon::ZoomIn => "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14M20 20l-4-4M8 11h6M11 8v6",
            ToolbarIcon::ZoomOut => "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14M20 20l-4-4M8 11h6",
            ToolbarIcon::Fullscreen => "M14 4h6v6M20 4l-6 6M10 20H4v-6M4 20l6-6",
            ToolbarIcon::ExitFullscreen => "M20 10h-6V4M14 10l6-6M4 14h6v6M10 14l-6 6",
            ToolbarIcon::Sidebar => "M4 5h16v14H4zM9 5v14",
            ToolbarIcon::GridView => "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z",
            ToolbarIcon::ListView => "M9 6h11M9 12h11M9 18h11M4 6h1M4 12h1M4 18h1",
            ToolbarIcon::Play => "M7 4.5v15l12-7.5z",
            ToolbarIcon::Pause => "M6 5h4v14H6zM14 5h4v14h-4z",
            ToolbarIcon::Stop => "M6 6h12v12H6z",
            ToolbarIcon::Record => {
                "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6M12 13.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3"
            }
            ToolbarIcon::SkipBackward => "M6 5v14M19 5v14L8 12z",
            ToolbarIcon::SkipForward => "M18 5v14M5 5v14l11-7z",
            ToolbarIcon::SeekBackward => "M12 6v12l-9-6zM21 6v12l-9-6z",
            ToolbarIcon::SeekForward => "M12 6v12l9-6zM3 6v12l9-6z",
            ToolbarIcon::Shuffle => {
                "M3 7h3c5 0 7 10 12 10h3M18 14l3 3-3 3M3 17h3c5 0 7-10 12-10h3M18 4l3 3-3 3"
            }
            ToolbarIcon::Repeat => {
                "M17 3l3 3-3 3M4 11V9a3 3 0 0 1 3-3h13M7 21l-3-3 3-3M20 13v2a3 3 0 0 1-3 3H4"
            }
            ToolbarIcon::RepeatOne => {
                "M17 3l3 3-3 3M4 11V9a3 3 0 0 1 3-3h13M7 21l-3-3 3-3M20 13v2a3 3 0 0 1-3 3H4M11 10.5l1.5-1.5v6"
            }
            ToolbarIcon::Microphone => {
                "M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3M8.5 21h7"
            }
            ToolbarIcon::MicrophoneOff => {
                "M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3M8.5 21h7M4 4l16 16"
            }
            ToolbarIcon::Camera => {
                "M4 8h3l2-3h6l2 3h3a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V9a1 1 0 0 1 1-1zM12 16.5a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7"
            }
            ToolbarIcon::Video => {
                "M4 4h16v16H4zM8 4v16M16 4v16M4 8h4M4 12h4M4 16h4M16 8h4M16 12h4M16 16h4"
            }
            ToolbarIcon::Image => {
                "M4 5h16v14H4zM4 17l5-5 5 5 2-2 4 4M15.5 11a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3"
            }
            ToolbarIcon::Document => {
                "M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5M9 13h6M9 17h6"
            }
            ToolbarIcon::NewFolder => {
                "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM12 10.5v6M9 13.5h6"
            }
            ToolbarIcon::SaveAs => {
                "M10 3v9M7 9l3 3 3-3M4 14v3a2 2 0 0 0 2 2h8a2 2 0 0 0 2-2v-3M8 21h10a2 2 0 0 0 2-2v-8"
            }
            ToolbarIcon::Attach => {
                "M20 11.5l-7.8 7.8a5 5 0 0 1-7.1-7.1l8.5-8.5a3.3 3.3 0 0 1 4.7 4.7l-8.5 8.5a1.7 1.7 0 0 1-2.4-2.4l7.8-7.8"
            }
            ToolbarIcon::Link => {
                "M10 14a4 4 0 0 0 5.7 0l3.3-3.3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0L5 13.3a4 4 0 0 0 5.7 5.7l1-1"
            }
            ToolbarIcon::Send => "M21 3L3 10.5l7 3 3 7.5zM10 13.5L21 3",
            ToolbarIcon::Reply => "M9 5L4 10l5 5M4 10h10a6 6 0 0 1 6 6v3",
            ToolbarIcon::Calendar => {
                "M5 5h14a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM4 10h16M8 3v4M16 3v4"
            }
            ToolbarIcon::History => "M3.5 12a8.5 8.5 0 1 0 2.5-6L3.5 8.5M3.5 4v4.5H8M12 7.5V12l3 2",
            ToolbarIcon::Star => {
                "M12 3l2.8 5.7 6.2.9-4.5 4.4 1.1 6.2L12 17.3l-5.6 2.9 1.1-6.2L3 9.6l6.2-.9z"
            }
            ToolbarIcon::StarFilled => {
                "M12 3l2.8 5.7 6.2.9-4.5 4.4 1.1 6.2L12 17.3l-5.6 2.9 1.1-6.2L3 9.6l6.2-.9z"
            }
            ToolbarIcon::Bookmark => "M6 3h12v18l-6-4.5L6 21z",
            ToolbarIcon::Pin => "M9 3h6l-1 6 4 4H6l4-4zM12 13v8",
            ToolbarIcon::Lock => "M6 11h12v10H6zM8 11V8a4 4 0 0 1 8 0v3",
            ToolbarIcon::Unlock => "M6 11h12v10H6zM8 11V8a4 4 0 0 1 7.8-1.2",
            ToolbarIcon::Show => {
                "M2.5 12S6 5 12 5s9.5 7 9.5 7-3.5 7-9.5 7-9.5-7-9.5-7zM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6"
            }
            ToolbarIcon::Hide => {
                "M2.5 12S6 5 12 5s9.5 7 9.5 7-3.5 7-9.5 7-9.5-7-9.5-7zM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6M4 4l16 16"
            }
            ToolbarIcon::User => "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8M4 21a8 8 0 0 1 16 0",
            ToolbarIcon::Location => {
                "M12 17s-6-5.3-6-10a6 6 0 0 1 12 0c0 4.7-6 10-6 10zM12 9a2 2 0 1 0 0-4 2 2 0 0 0 0 4M7 18.5c-2 .4-3 1-3 1.5 0 1.1 3.6 2 8 2s8-.9 8-2c0-.5-1-1.1-3-1.5"
            }
            ToolbarIcon::Call => {
                "M5 4h3.5l1.5 4-2 1.5a11 11 0 0 0 6.5 6.5l1.5-2 4 1.5V19a1 1 0 0 1-1 1A16 16 0 0 1 4 5a1 1 0 0 1 1-1z"
            }
            ToolbarIcon::Bold => "M7 4h6a4 4 0 0 1 0 8H7zM7 12h7a4 4 0 0 1 0 8H7z",
            ToolbarIcon::Italic => "M10 4h8M6 20h8M14 4l-4 16",
            ToolbarIcon::Underline => "M7 4v7a5 5 0 0 0 10 0V4M5 21h14",
            ToolbarIcon::Strikethrough => {
                "M17 7.5C16.5 5.5 14.5 4 12 4 9 4 7 5.5 7 8c0 1.5 1 2.5 2.5 3.2M4 12h16M15 14.5c1.3.7 2 1.7 2 3 0 2.2-2.2 3.5-5 3.5-2.6 0-4.6-1.3-5-3.5"
            }
            ToolbarIcon::AlignLeft => "M4 6h16M4 10h10M4 14h16M4 18h10",
            ToolbarIcon::AlignCenter => "M4 6h16M7 10h10M4 14h16M7 18h10",
            ToolbarIcon::AlignRight => "M4 6h16M10 10h10M4 14h16M10 18h10",
            ToolbarIcon::Font => {
                "M4 19l5.5-14L15 19M6.3 14h6.4M17 14a2.5 2.5 0 1 1 0 5 2.5 2.5 0 0 1 0-5zM19.5 13.5V19"
            }
            ToolbarIcon::Color => {
                "M12 3a9 9 0 0 0 0 18c1.1 0 2-.9 2-2 0-.5-.2-1-.5-1.3-.3-.4-.5-.8-.5-1.3 0-1.1.9-2 2-2h2.4A4.6 4.6 0 0 0 21 9.8C21 6 17 3 12 3zM7.5 12.5a1 1 0 1 0 0-2 1 1 0 0 0 0 2M10 8a1 1 0 1 0 0-2 1 1 0 0 0 0 2M15 8a1 1 0 1 0 0-2 1 1 0 0 0 0 2"
            }
            ToolbarIcon::Power => "M12 3v9M7.5 5.5a8 8 0 1 0 9 0",
            ToolbarIcon::Emoji => {
                "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18M8 14.5a5 5 0 0 0 8 0M9 9.5v.5M15 9.5v.5"
            }
        }
    }

    /// Whether the Web fills the shape of [`svg_path`](Self::svg_path) with
    /// `currentColor` as well as stroking it.
    ///
    /// The media controls and [`StarFilled`](Self::StarFilled) are solid shapes on
    /// the other platforms too (SF Symbols' `.fill` variants).
    pub fn svg_filled(self) -> bool {
        matches!(
            self,
            ToolbarIcon::Play
                | ToolbarIcon::Pause
                | ToolbarIcon::Stop
                | ToolbarIcon::SkipBackward
                | ToolbarIcon::SkipForward
                | ToolbarIcon::SeekBackward
                | ToolbarIcon::SeekForward
                | ToolbarIcon::StarFilled
        )
    }

    /// Whether the icon points along the reading direction, so that a right-to-left
    /// layout shows it mirrored.
    ///
    /// These are the icons the RTL guidelines of Fluent, Material and Apple mirror:
    /// going back and forward ([`Back`](Self::Back), [`Forward`](Self::Forward)),
    /// stepping back and forward through edits ([`Undo`](Self::Undo),
    /// [`Redo`](Self::Redo)), a message going out or coming back
    /// ([`Send`](Self::Send), [`Reply`](Self::Reply)), lines of text that start at
    /// the bullets ([`ListView`](Self::ListView)), and the sidebar, which moves to
    /// the right ([`Sidebar`](Self::Sidebar)).
    ///
    /// The others keep their shape: media controls follow the direction of the
    /// tape and time, not of text; clocks and circular arrows turn clockwise either
    /// way; [`AlignLeft`](Self::AlignLeft) and [`AlignRight`](Self::AlignRight)
    /// name a side; and a check mark, a magnifying glass or a pencil has no
    /// direction to follow.
    ///
    /// Windows and the Web mirror these themselves (`FontIcon`'s
    /// `MirroredWhenRightToLeft`, and a CSS `scaleX(-1)` under `:dir(rtl)`). macOS,
    /// iOS and Linux leave it to the system: SF Symbols named `backward` /
    /// `forward` turn with the layout, and GTK picks an icon's `-rtl` variant.
    ///
    /// ```
    /// # use naui_core::ToolbarIcon;
    /// assert!(ToolbarIcon::Back.mirrors_in_rtl());
    /// assert!(!ToolbarIcon::Search.mirrors_in_rtl());
    /// ```
    pub fn mirrors_in_rtl(self) -> bool {
        matches!(
            self,
            ToolbarIcon::Back
                | ToolbarIcon::Forward
                | ToolbarIcon::Undo
                | ToolbarIcon::Redo
                | ToolbarIcon::Send
                | ToolbarIcon::Reply
                | ToolbarIcon::ListView
                | ToolbarIcon::Sidebar
        )
    }
}

/// One toolbar item.
///
/// A toolbar is a row of "frequently used actions" placed at the top of the
/// screen. Unlike navigation, it **has no selected item**. Every click runs the
/// command right away.
///
/// It is shown as an icon; `label` is used for accessibility, tooltips and the
/// menu shown when items do not fit.
///
/// Items are identified by the order (index) the app owns, and notifications come
/// back as **the index within the sequence, separators included**. Separators
/// cannot be clicked, so their indices never come back.
///
/// ```
/// # use naui_core::{ToolbarIcon, ToolbarItem};
/// let items = [
///     ToolbarItem::new(ToolbarIcon::New, "New"),
///     ToolbarItem::separator(),
///     ToolbarItem::new(ToolbarIcon::Save, "Save").enabled(false),
/// ];
/// assert!(items[1].is_separator());
/// assert!(!items[2].enabled);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolbarItem {
    /// The icon shown. Not used for separators.
    pub icon: ToolbarIcon,
    /// The name of the action. Used for screen readers, tooltips and the overflow menu.
    pub label: String,
    /// Whether it can be clicked.
    pub enabled: bool,
    /// Whether this is a separator.
    pub separator: bool,
}

impl ToolbarItem {
    /// Creates a clickable item.
    pub fn new(icon: ToolbarIcon, label: impl Into<String>) -> Self {
        Self {
            icon,
            label: label.into(),
            enabled: true,
            separator: false,
        }
    }

    /// Creates a separator that divides groups of items. It cannot be clicked.
    pub fn separator() -> Self {
        Self {
            icon: ToolbarIcon::Add,
            label: String::new(),
            enabled: false,
            separator: true,
        }
    }

    /// Sets whether it can be clicked (clickable by default).
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Whether this is a separator.
    pub fn is_separator(&self) -> bool {
        self.separator
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_item_defaults_to_enabled() {
        let item = ToolbarItem::new(ToolbarIcon::New, "新規");
        assert_eq!(item.label, "新規");
        assert_eq!(item.icon, ToolbarIcon::New);
        assert!(item.enabled);
        assert!(!item.is_separator());
        assert!(
            !ToolbarItem::new(ToolbarIcon::Save, "保存")
                .enabled(false)
                .enabled
        );
    }

    #[test]
    fn separator_is_never_pressable() {
        let item = ToolbarItem::separator();
        assert!(item.is_separator());
        assert!(!item.enabled);
        assert!(item.label.is_empty());
    }

    /// A gap or mix-up in the mapping table would make the icon disappear on that
    /// platform only.
    #[test]
    fn every_icon_maps_to_all_backends() {
        for icon in ToolbarIcon::ALL {
            assert!(!icon.sf_symbol().is_empty(), "{icon:?} の SF Symbols");
            assert!(!icon.icon_name().is_empty(), "{icon:?} のアイコン名");
            assert!(
                icon.icon_name().ends_with("-symbolic"),
                "{icon:?} は symbolic アイコンを使う"
            );
            // Segoe Fluent Icons は私用領域に並ぶ。
            let glyph = icon.fluent_glyph() as u32;
            assert!(
                (0xE000..=0xF8FF).contains(&glyph),
                "{icon:?} の字面が私用領域にない"
            );
            assert!(icon.svg_path().starts_with('M'), "{icon:?} の SVG");
        }
    }

    /// No icon uses a symbol named after a physical side (`sidebar.left`), which keeps
    /// pointing the same way in a right-to-left app. `AlignLeft`'s `text.alignleft`
    /// has no `left` part of its own and passes.
    #[test]
    fn sf_symbols_follow_the_reading_direction() {
        for icon in ToolbarIcon::ALL {
            let name = icon.sf_symbol();
            // 全画面の斜めの矢印 (arrow.up.left.and.arrow.down.right) は両方の向きを
            // 持つので、鏡に映しても同じ意味になる。
            if name.contains(".and.") {
                continue;
            }
            assert!(
                !name
                    .split('.')
                    .any(|part| part == "left" || part == "right"),
                "{icon:?} の {name} は右から左でも向きが変わらない"
            );
        }
    }

    /// Checks that no icon is assigned to two actions.
    #[test]
    fn icons_do_not_collide() {
        for (i, a) in ToolbarIcon::ALL.iter().enumerate() {
            for b in &ToolbarIcon::ALL[i + 1..] {
                assert_ne!(a.sf_symbol(), b.sf_symbol(), "{a:?} と {b:?}");
                assert_ne!(a.icon_name(), b.icon_name(), "{a:?} と {b:?}");
                assert_ne!(a.fluent_glyph(), b.fluent_glyph(), "{a:?} と {b:?}");
                // 塗りだけが違う組 (Star と StarFilled) は別の絵として数える。
                assert_ne!(
                    (a.svg_path(), a.svg_filled()),
                    (b.svg_path(), b.svg_filled()),
                    "{a:?} と {b:?}"
                );
            }
        }
    }
}
