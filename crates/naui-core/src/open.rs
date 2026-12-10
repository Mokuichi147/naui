//! Files and URLs the OS asks the app to open, and launches of the app while it
//! is already running.
//!
//! The backends hear about them in different ways (`application:openURLs:` on
//! macOS, `GApplication`'s `open` signal on Linux, `AppInstance` activations on
//! Windows, and the command line everywhere) and hand them to
//! [`OpenRequests`], which keeps what arrives before the app has set its closure
//! and delivers it once the closure is there.

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::Slot;

/// A file or URL the app is asked to open: a document double-clicked in the
/// file manager, a link with the app's own URL scheme, or an argument on the
/// command line.
///
/// Files come as [`File`](OpenTarget::File) with an absolute path, and anything
/// else as [`Url`](OpenTarget::Url) with the URL as the OS gave it
/// (`myapp://open?id=42`). A `file:` URL is turned into a path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum OpenTarget {
    /// A file or folder, as an absolute path.
    File(PathBuf),
    /// A URL other than `file:`, such as one with the app's own scheme.
    Url(String),
}

impl OpenTarget {
    /// The path, for a [`File`](OpenTarget::File).
    pub fn path(&self) -> Option<&Path> {
        match self {
            OpenTarget::File(path) => Some(path),
            OpenTarget::Url(_) => None,
        }
    }

    /// The URL, for a [`Url`](OpenTarget::Url).
    pub fn url(&self) -> Option<&str> {
        match self {
            OpenTarget::File(_) => None,
            OpenTarget::Url(url) => Some(url),
        }
    }

    /// Reads a URL the OS handed over. A `file:` URL becomes a
    /// [`File`](OpenTarget::File) with its path, and anything else stays a
    /// [`Url`](OpenTarget::Url).
    ///
    /// ```
    /// # use naui_core::OpenTarget;
    /// # use std::path::PathBuf;
    /// assert_eq!(
    ///     OpenTarget::from_url("myapp://open?id=42"),
    ///     OpenTarget::Url("myapp://open?id=42".into())
    /// );
    /// # #[cfg(unix)]
    /// assert_eq!(
    ///     OpenTarget::from_url("file:///tmp/My%20Notes.txt"),
    ///     OpenTarget::File(PathBuf::from("/tmp/My Notes.txt"))
    /// );
    /// ```
    pub fn from_url(url: &str) -> OpenTarget {
        match file_url_to_path(url) {
            Some(path) => OpenTarget::File(path),
            None => OpenTarget::Url(url.to_owned()),
        }
    }

    /// Reads one command-line argument: a URL when it starts with a scheme
    /// (`myapp:`, `https:`; two letters or more, so that `C:\` stays a path),
    /// and otherwise a path, made absolute against `cwd`.
    ///
    /// ```
    /// # use naui_core::OpenTarget;
    /// # use std::path::{Path, PathBuf};
    /// let cwd = Path::new("/home/me");
    /// assert_eq!(
    ///     OpenTarget::from_arg("notes.txt", cwd),
    ///     OpenTarget::File(PathBuf::from("/home/me/notes.txt"))
    /// );
    /// assert_eq!(
    ///     OpenTarget::from_arg("myapp://item/7", cwd),
    ///     OpenTarget::Url("myapp://item/7".into())
    /// );
    /// ```
    pub fn from_arg(arg: impl Into<OsString>, cwd: &Path) -> OpenTarget {
        let arg = arg.into();
        if let Some(text) = arg.to_str() {
            if has_scheme(text) {
                return OpenTarget::from_url(text);
            }
        }
        let path = PathBuf::from(arg);
        if path.is_absolute() {
            OpenTarget::File(path)
        } else {
            OpenTarget::File(cwd.join(path))
        }
    }
}

/// Reads command-line arguments (without the program name) as files and URLs to
/// open, following the convention of `GApplication`: an argument that starts
/// with `-` is an option and is skipped, and everything after a lone `--` is
/// read as a file or URL even when it starts with `-`. Each one is read with
/// [`OpenTarget::from_arg`].
///
/// This is what naui does with the command line when the app does not name the
/// targets itself ([`Settings::open_targets`](crate::Settings::open_targets)).
/// An option that takes a value (`--config app.toml`) cannot be told from a file,
/// so an app with options of its own reads its command line itself and passes
/// only the files.
///
/// ```
/// # use naui_core::{open_targets_from_args, OpenTarget};
/// # use std::path::{Path, PathBuf};
/// let targets = open_targets_from_args(["-v", "a.txt", "--", "-b.txt"], Path::new("/w"));
/// assert_eq!(
///     targets,
///     [
///         OpenTarget::File(PathBuf::from("/w/a.txt")),
///         OpenTarget::File(PathBuf::from("/w/-b.txt")),
///     ]
/// );
/// ```
pub fn open_targets_from_args<I, S>(args: I, cwd: &Path) -> Vec<OpenTarget>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let mut targets = Vec::new();
    let mut options_ended = false;
    for arg in args {
        let arg: OsString = arg.into();
        if !options_ended {
            if arg == "--" {
                options_ended = true;
                continue;
            }
            // OsStr のままでは先頭の文字を見られないので、バイト列の表現で見る。
            if arg.as_encoded_bytes().first() == Some(&b'-') {
                continue;
            }
        }
        if arg.is_empty() {
            continue;
        }
        targets.push(OpenTarget::from_arg(arg, cwd));
    }
    targets
}

/// Whether `text` starts with a URL scheme (RFC 3986: a letter, then letters,
/// digits, `+`, `-` or `.`, then `:`). One letter is not counted, so that a
/// Windows drive (`C:\notes.txt`) stays a path.
fn has_scheme(text: &str) -> bool {
    let Some((scheme, _)) = text.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    scheme.len() >= 2
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// The path of a `file:` URL (`file:///tmp/a%20b`, `file://localhost/tmp/x`),
/// with percent escapes decoded. `None` for other URLs and for `file:` URLs
/// naming another host.
fn file_url_to_path(url: &str) -> Option<PathBuf> {
    let scheme_end = url.find(':')?;
    if !url[..scheme_end].eq_ignore_ascii_case("file") {
        return None;
    }
    let rest = &url[scheme_end + 1..];
    let path = match rest.strip_prefix("//") {
        Some(after) => {
            let slash = after.find('/').unwrap_or(after.len());
            let host = &after[..slash];
            if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                return None;
            }
            &after[slash..]
        }
        None => rest,
    };
    // クエリとフラグメントはパスの一部ではない。
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let decoded = percent_decode(path)?;
    // Windows の `file:///C:/x` は、先頭の `/` を落とすと `C:/x` になる。
    let decoded = if cfg!(windows) {
        let bytes = decoded.as_bytes();
        if bytes.len() >= 3
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':'
        {
            decoded[1..].to_owned()
        } else {
            decoded
        }
    } else {
        decoded
    };
    if decoded.is_empty() {
        return None;
    }
    Some(PathBuf::from(decoded))
}

/// Decodes `%XX` escapes. `None` if the result is not UTF-8 or an escape is
/// broken.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The app's closure for files and URLs to open.
type OpenHandler = RefCell<Slot<dyn FnMut(&[OpenTarget])>>;
/// The app's closure for being launched again while running.
type ReopenHandler = RefCell<Slot<dyn FnMut()>>;

/// Requests to open files and URLs, and to reopen the app, on their way from the
/// OS to the app's closures. Each backend's `Ui` holds one.
///
/// Files given at launch arrive before the app has built its UI (on macOS,
/// `application:openURLs:` comes before `applicationDidFinishLaunching:`), so
/// they wait here until [`on_open`](OpenRequests::on_open) sets a closure; the
/// backend then delivers them with
/// [`deliver_pending`](OpenRequests::deliver_pending) on a later turn of the
/// event loop, after the app's `build` has returned.
///
/// ```
/// # use naui_core::{OpenRequests, OpenTarget};
/// # use std::{cell::RefCell, rc::Rc};
/// let requests = OpenRequests::default();
/// requests.open(vec![OpenTarget::Url("myapp://a".into())]);
/// let seen = Rc::new(RefCell::new(Vec::new()));
/// let sink = seen.clone();
/// let waiting = requests.on_open(move |targets| sink.borrow_mut().extend_from_slice(targets));
/// assert!(waiting, "届いていたものは後で渡す");
/// assert!(seen.borrow().is_empty());
/// requests.deliver_pending();
/// requests.open(vec![OpenTarget::Url("myapp://b".into())]);
/// assert_eq!(seen.borrow().len(), 2);
/// ```
#[derive(Default)]
pub struct OpenRequests {
    pending: RefCell<Vec<OpenTarget>>,
    on_open: OpenHandler,
    on_reopen: ReopenHandler,
}

impl OpenRequests {
    /// Takes files and URLs the OS asked to open. They go to the app's closure
    /// right away when it is set and nothing is waiting before them, and are
    /// kept otherwise. An empty list is dropped.
    pub fn open(&self, targets: Vec<OpenTarget>) {
        if targets.is_empty() {
            return;
        }
        let waiting = !self.pending.borrow().is_empty();
        if waiting || self.on_open.borrow().is_none() {
            self.pending.borrow_mut().extend(targets);
            return;
        }
        self.call_open(&targets);
    }

    /// Replaces the closure for files and URLs. Returns `true` when some arrived
    /// before it and wait for [`deliver_pending`](Self::deliver_pending).
    pub fn on_open(&self, f: impl FnMut(&[OpenTarget]) + 'static) -> bool {
        *self.on_open.borrow_mut() = Some(Box::new(f));
        !self.pending.borrow().is_empty()
    }

    /// Hands what arrived before the closure was set to it, in the order it
    /// arrived. Does nothing when there is no closure or nothing waiting.
    pub fn deliver_pending(&self) {
        if self.on_open.borrow().is_none() {
            return;
        }
        let targets = std::mem::take(&mut *self.pending.borrow_mut());
        if !targets.is_empty() {
            self.call_open(&targets);
        }
    }

    /// The files and URLs waiting for a closure. For tests.
    #[doc(hidden)]
    pub fn pending(&self) -> Vec<OpenTarget> {
        self.pending.borrow().clone()
    }

    /// Replaces the closure for being launched again while running.
    pub fn on_reopen(&self, f: impl FnMut() + 'static) {
        *self.on_reopen.borrow_mut() = Some(Box::new(f));
    }

    /// Tells the app it was launched again with nothing to open. Returns `false`
    /// when it has no closure, so the backend does what it does by default.
    pub fn reopen(&self) -> bool {
        let Some(mut f) = self.on_reopen.borrow_mut().take() else {
            return false;
        };
        f();
        // 呼び出し中に差し替えられていたら、新しいほうを残す。
        let mut slot = self.on_reopen.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
        true
    }

    fn call_open(&self, targets: &[OpenTarget]) {
        let Some(mut f) = self.on_open.borrow_mut().take() else {
            return;
        };
        f(targets);
        let mut slot = self.on_open.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[test]
    fn schemes_need_two_letters() {
        assert!(has_scheme("myapp://x"));
        assert!(has_scheme("mailto:a@example.com"));
        assert!(has_scheme("x-my.app+v2:thing"));
        assert!(!has_scheme("C:\\notes.txt"));
        assert!(!has_scheme("c:/notes.txt"));
        assert!(!has_scheme("notes.txt"));
        assert!(!has_scheme("2fa:code"));
        assert!(!has_scheme(":x"));
    }

    #[test]
    fn file_urls_become_paths() {
        assert_eq!(
            file_url_to_path("file:///tmp/a%20b.txt"),
            Some(PathBuf::from("/tmp/a b.txt"))
        );
        assert_eq!(
            file_url_to_path("FILE://localhost/tmp/x"),
            Some(PathBuf::from("/tmp/x"))
        );
        assert_eq!(
            file_url_to_path("file:///tmp/%E3%83%A1%E3%83%A2.txt"),
            Some(PathBuf::from("/tmp/メモ.txt"))
        );
        assert_eq!(file_url_to_path("file://server/share/x"), None);
        assert_eq!(file_url_to_path("file:///bad%zz"), None);
        assert_eq!(file_url_to_path("https://example.com/"), None);
        assert_eq!(file_url_to_path("file://"), None);
    }

    #[test]
    fn arguments_skip_options_until_the_separator() {
        let cwd = Path::new("/w");
        let targets = open_targets_from_args(
            [
                "--verbose",
                "-",
                "a",
                "",
                "/abs/b",
                "myapp:c",
                "--",
                "--d",
                "--",
            ],
            cwd,
        );
        assert_eq!(
            targets,
            [
                OpenTarget::File(PathBuf::from("/w/a")),
                OpenTarget::File(PathBuf::from("/abs/b")),
                OpenTarget::Url("myapp:c".into()),
                OpenTarget::File(PathBuf::from("/w/--d")),
                OpenTarget::File(PathBuf::from("/w/--")),
            ]
        );
    }

    #[test]
    fn open_waits_for_a_closure_and_keeps_the_order() {
        let requests = OpenRequests::default();
        requests.open(vec![OpenTarget::Url("u:1".into())]);
        requests.open(Vec::new());
        let seen = Rc::new(RefCell::new(Vec::<Vec<OpenTarget>>::new()));
        let sink = seen.clone();
        assert!(requests.on_open(move |t| sink.borrow_mut().push(t.to_vec())));
        // 渡す前に届いたものは、待っているものの後ろへ並ぶ。
        requests.open(vec![OpenTarget::Url("u:2".into())]);
        assert!(seen.borrow().is_empty());
        requests.deliver_pending();
        assert_eq!(
            *seen.borrow(),
            [vec![
                OpenTarget::Url("u:1".into()),
                OpenTarget::Url("u:2".into())
            ]]
        );
        requests.open(vec![OpenTarget::Url("u:3".into())]);
        assert_eq!(seen.borrow().len(), 2);
        assert!(requests.pending().is_empty());
        // 何も待っていなければ、渡すものは無い。
        requests.deliver_pending();
        assert_eq!(seen.borrow().len(), 2);
    }

    #[test]
    fn closures_may_replace_themselves() {
        let requests = Rc::new(OpenRequests::default());
        let calls = Rc::new(RefCell::new(Vec::new()));
        let (inner, log) = (requests.clone(), calls.clone());
        requests.on_reopen(move || {
            log.borrow_mut().push("first");
            let log = log.clone();
            inner.on_reopen(move || log.borrow_mut().push("second"));
        });
        assert!(requests.reopen());
        assert!(requests.reopen());
        assert_eq!(*calls.borrow(), ["first", "second"]);
        assert!(!OpenRequests::default().reopen());
    }
}
