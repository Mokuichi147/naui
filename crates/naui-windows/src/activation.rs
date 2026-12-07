//! Single instance, and the files and URLs the app is asked to open, through the
//! Windows App SDK's `Microsoft.Windows.AppLifecycle.AppInstance`.
//!
//! At launch, [`begin`] reads how the app was activated: a plain launch (its
//! command line), a file (`File`, from an MSIX file type association) or a URI
//! (`Protocol`, from an MSIX protocol). With [`Settings::single_instance`] it then
//! registers the app ID as the instance's key. When another process already holds
//! the key, the activation is redirected to that process
//! (`RedirectActivationToAsync`) and this one ends without starting XAML.
//!
//! The process holding the key hears of redirected activations through
//! `AppInstance::Activated`, which is raised on a thread pool thread. They wait in
//! [`INBOX`] until the `Ui` exists, and then cross to the UI thread through a
//! `Tasks` channel ([`attach`]).
//!
//! An unpackaged app (`cargo run`, an installer that writes the registry) is always
//! activated as `Launch`, with the file or URL on its command line, as the
//! registry's `"app.exe" "%1"` passes it.

use std::path::Path;
use std::sync::{Mutex, OnceLock};

use naui_core::{open_targets_from_args, OpenTarget, Sender, Settings};
use naui_winui3::Microsoft::Windows::AppLifecycle::{
    AppActivationArguments, AppInstance, ExtendedActivationKind,
};
use windows::ApplicationModel::Activation::{
    IFileActivatedEventArgs, ILaunchActivatedEventArgs, IProtocolActivatedEventArgs,
};
use windows::Foundation::EventHandler;
use windows_core::{Interface, HSTRING};

use crate::Ui;

/// What a redirected activation asks of the running app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Activation {
    /// Open these files and URLs.
    Open(Vec<OpenTarget>),
    /// Launched again with nothing to open.
    Reopen,
}

impl Activation {
    fn from_targets(targets: Vec<OpenTarget>) -> Self {
        if targets.is_empty() {
            Activation::Reopen
        } else {
            Activation::Open(targets)
        }
    }
}

/// How the launch goes on after [`begin`].
pub(crate) enum Launch {
    /// This process runs the app, opening these at first.
    Run(Vec<OpenTarget>),
    /// The launch went to the process that already runs; this one ends.
    HandedOver,
}

/// Redirected activations on their way to the UI thread.
#[derive(Default)]
struct Inbox {
    /// Arrived before the `Ui` existed.
    pending: Vec<Activation>,
    /// The channel to the UI thread, once [`attach`] has opened it.
    sender: Option<Sender<Activation>>,
}

static INBOX: Mutex<Inbox> = Mutex::new(Inbox {
    pending: Vec::new(),
    sender: None,
});

/// The instance whose `Activated` is followed, and the registration token. Kept
/// for the life of the process.
static CURRENT: OnceLock<(AppInstance, i64)> = OnceLock::new();

/// Reads how this process was activated and, for a single instance, hands the
/// launch over to the process that already runs.
///
/// Called on the thread that goes on to run the UI, and must be: `AppInstance`
/// holds the key with a named mutex, which belongs to the thread that called
/// `FindOrRegisterForKey`. Registered on a thread that ends, the mutex is
/// abandoned, and a later launch takes the key for itself instead of finding this
/// process. Only the wait for `RedirectActivationToAsync` runs on a thread of its
/// own, as waiting in a single-threaded apartment could deadlock. Failures of the
/// AppLifecycle API (an old runtime, for example) leave the app running as it would
/// without single instance, reading its command line.
pub(crate) fn begin(settings: &Settings) -> Launch {
    let fallback = settings.launch_targets();
    let key = HSTRING::from(&settings.app_id);
    begin_on_this_thread(&key, settings.single_instance, &fallback).unwrap_or(Launch::Run(fallback))
}

fn begin_on_this_thread(
    key: &HSTRING,
    single: bool,
    fallback: &[OpenTarget],
) -> windows_core::Result<Launch> {
    let current = AppInstance::GetCurrent()?;
    let args = current.GetActivatedEventArgs()?;
    // 素の起動ではコマンドラインを読む (`Settings::open_targets` があればそれ)。
    // MSIX のファイルや URI の起動では、OS が渡したものを読む。
    let targets = match args.Kind()? {
        ExtendedActivationKind::Launch => fallback.to_vec(),
        _ => targets_from_activation(&args).unwrap_or_else(|_| fallback.to_vec()),
    };
    if !single {
        return Ok(Launch::Run(targets));
    }
    // 鍵の名前付きミューテックスは、このスレッドが持つ。UI を動かすこのスレッドが
    // 生きている間は、後の起動がこのプロセスを見つける (別スレッドで呼ぶと、その
    // スレッドの終わりでミューテックスが放棄され、後の起動が鍵を取ってしまう)。
    let instance = AppInstance::FindOrRegisterForKey(key)?;
    if !instance.IsCurrent()? {
        // 起動したばかりのこのプロセスは前面に出る権利を持つ。動いているほうへ
        // 譲っておくと、そちらが窓を前へ出せる。
        if let Ok(pid) = instance.ProcessId() {
            // SAFETY: プロセス ID を渡すだけ。
            let _ =
                unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid) };
        }
        let redirect = instance.RedirectActivationToAsync(&args)?;
        // 待つのは別のスレッドで (STA で待つとデッドロックしうる)。
        std::thread::scope(|scope| {
            scope
                .spawn(move || redirect.join())
                .join()
                .unwrap_or_else(|_| Err(windows::Win32::Foundation::E_FAIL.into()))
        })?;
        return Ok(Launch::HandedOver);
    }
    let token = current.Activated(&EventHandler::<AppActivationArguments>::new(|_, args| {
        if let Some(args) = args.as_ref() {
            let targets = targets_from_activation(args).unwrap_or_default();
            receive(Activation::from_targets(targets));
        }
        Ok(())
    }))?;
    let _ = CURRENT.set((current, token));
    Ok(Launch::Run(targets))
}

/// Reads an activation's files and URLs: the files of a `File` activation, the URI
/// of a `Protocol` one, and the command line of a `Launch` (a later launch
/// redirected here), read with [`open_targets_from_args`].
fn targets_from_activation(args: &AppActivationArguments) -> windows_core::Result<Vec<OpenTarget>> {
    let data = args.Data()?;
    match args.Kind()? {
        ExtendedActivationKind::File => {
            let files = data.cast::<IFileActivatedEventArgs>()?.Files()?;
            let mut targets = Vec::new();
            for index in 0..files.Size()? {
                let path = files.GetAt(index)?.Path()?;
                if !path.is_empty() {
                    targets.push(OpenTarget::File(path.to_string().into()));
                }
            }
            Ok(targets)
        }
        ExtendedActivationKind::Protocol => {
            let uri = data.cast::<IProtocolActivatedEventArgs>()?.Uri()?;
            Ok(vec![OpenTarget::from_url(&uri.AbsoluteUri()?.to_string())])
        }
        ExtendedActivationKind::Launch => {
            let line = data.cast::<ILaunchActivatedEventArgs>()?.Arguments()?;
            let exe = std::env::current_exe().unwrap_or_default();
            let cwd = std::env::current_dir().unwrap_or_default();
            Ok(open_targets_from_args(
                arguments_without_program(&split_command_line(&line.to_string()), &exe),
                &cwd,
            ))
        }
        _ => Ok(Vec::new()),
    }
}

/// Splits a command line the way the C runtime does (`CommandLineToArgvW`).
fn split_command_line(line: &str) -> Vec<String> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::UI::Shell::CommandLineToArgvW;

    if line.trim().is_empty() {
        return Vec::new();
    }
    let wide = HSTRING::from(line);
    let mut count = 0;
    // SAFETY: NUL 終端の文字列を渡し、返った配列は `count` 個を読んでから
    // `LocalFree` で返す。
    unsafe {
        let argv = CommandLineToArgvW(&wide, &mut count);
        if argv.is_null() {
            return Vec::new();
        }
        let args = (0..count.max(0) as usize)
            .filter_map(|i| (*argv.add(i)).to_string().ok())
            .collect();
        let _ = LocalFree(Some(HLOCAL(argv.cast())));
        args
    }
}

/// Drops the program from the front of a redirected command line. An unpackaged
/// app's `Arguments` hold the whole command line, the program included; a
/// packaged app's hold only the arguments. The first one is taken for the program
/// when its file name is the running exe's, with or without `.exe`.
fn arguments_without_program(args: &[String], exe: &Path) -> Vec<String> {
    let Some(first) = args.first() else {
        return Vec::new();
    };
    let name = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .map(|name| name.strip_suffix(".exe").map(str::to_owned).unwrap_or(name))
    };
    let is_program = name(Path::new(first)).is_some() && name(Path::new(first)) == name(exe);
    args[usize::from(is_program)..].to_vec()
}

/// Takes a redirected activation from any thread: sends it to the UI thread, or
/// keeps it until [`attach`] when there is no `Ui` yet.
pub(crate) fn receive(activation: Activation) {
    let Ok(mut inbox) = INBOX.lock() else {
        return;
    };
    if let Some(sender) = &inbox.sender {
        if sender.send(activation.clone()).is_ok() {
            return;
        }
    }
    inbox.pending.push(activation);
}

/// Opens the channel from [`INBOX`] to `ui` and sends it what has waited. Does
/// nothing once a channel is open (the process has one `Ui`).
pub(crate) fn attach(ui: &Ui) {
    if INBOX.lock().is_ok_and(|inbox| inbox.sender.is_some()) {
        return;
    }
    let weak = std::rc::Rc::downgrade(&ui.0);
    let sender = ui.0.tasks.channel(move |activation: Activation| {
        if let Some(inner) = weak.upgrade() {
            launched_again(&Ui(inner), activation);
        }
    });
    let Ok(mut inbox) = INBOX.lock() else {
        return;
    };
    for activation in std::mem::take(&mut inbox.pending) {
        let _ = sender.send(activation);
    }
    inbox.sender = Some(sender);
}

/// The running app was launched again: its last shown window comes to the front,
/// and the files go to `on_open`, or the launch to `on_reopen`.
fn launched_again(ui: &Ui, activation: Activation) {
    bring_to_front(ui);
    match activation {
        Activation::Open(targets) => ui.0.open_requests.open(targets),
        Activation::Reopen => {
            ui.0.open_requests.reopen();
        }
    }
}

/// Restores the last visible window if minimized and makes it the foreground
/// window. The later launch passed this process its right to the foreground
/// (`AllowSetForegroundWindow`), so Windows lets it.
fn bring_to_front(ui: &Ui) {
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    let windows = ui.0.windows.borrow();
    // WinUI 3 の `Window.Visible` は最小化している間 false になるので、表示中かは
    // Win32 の WS_VISIBLE で見る (最小化しても立ったまま、hide では落ちる)。
    let Some(hwnd) = windows
        .iter()
        .rev()
        .filter_map(|window| window.hwnd())
        // SAFETY: naui の窓の HWND を、UI スレッドから渡している。
        .find(|&hwnd| unsafe { IsWindowVisible(hwnd) }.as_bool())
    else {
        return;
    };
    // SAFETY: 表示中の naui の窓の HWND を、UI スレッドから渡している。
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_is_dropped_only_when_it_is_this_exe() {
        let exe = Path::new(r"C:\Apps\Viewer\viewer.exe");
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            arguments_without_program(&args(&[r"C:\Apps\Viewer\viewer.exe", "a.txt"]), exe),
            ["a.txt"]
        );
        assert_eq!(
            arguments_without_program(&args(&["Viewer", "a.txt"]), exe),
            ["a.txt"]
        );
        assert_eq!(
            arguments_without_program(&args(&["a.txt", "b.txt"]), exe),
            ["a.txt", "b.txt"]
        );
        assert!(arguments_without_program(&[], exe).is_empty());
    }

    /// Attaches an installed Windows App SDK framework package for `AppInstance`,
    /// in both configurations. With `self-contained` the bundle would have to be
    /// next to the test exe, which build.rs only arranges for Cargo up to 1.99
    /// (`deps/`); from 1.100 each test exe has a directory of its own. Instancing
    /// does not depend on where the runtime comes from, and the CI installs the
    /// framework package for the self-contained jobs too.
    fn runtime_for_app_instance() -> crate::sdk::Runtime {
        crate::sdk::initialize_framework().expect("an installed Windows App SDK runtime")
    }

    /// The child process of [`a_later_launch_finds_the_registered_key`] reads the
    /// key and the parent's process ID from these.
    const CHILD_KEY: &str = "NAUI_TEST_SINGLE_INSTANCE_KEY";
    const CHILD_PARENT: &str = "NAUI_TEST_SINGLE_INSTANCE_PARENT";

    /// After [`begin`] has registered the key, a later process of the same exe
    /// finds this one with it, instead of taking the key for itself.
    ///
    /// `AppInstance` holds the key with a named mutex owned by the thread that
    /// registered it. Registered on a thread that has ended, the mutex is abandoned
    /// and the later process takes the key, so every launch ran as an app of its
    /// own. `begin` runs here on the test's thread, as it does on the UI thread.
    #[test]
    fn a_later_launch_finds_the_registered_key() {
        let _runtime = runtime_for_app_instance();
        let key = format!("naui.tests.single-instance.{}", std::process::id());
        let settings = Settings::new("naui tests").app_id(&key).open_targets([]);
        assert!(matches!(begin(&settings), Launch::Run(targets) if targets.is_empty()));

        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "activation::tests::later_launch_of_the_same_exe",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .env(CHILD_KEY, &key)
            .env(CHILD_PARENT, std::process::id().to_string())
            .status()
            .expect("start the later process");
        assert!(status.success(), "the later process took the key: {status}");
    }

    /// The later launch of [`a_later_launch_finds_the_registered_key`], run by it
    /// as a child process. Does nothing when run on its own.
    #[test]
    #[ignore = "a_later_launch_finds_the_registered_key runs it in a child process"]
    fn later_launch_of_the_same_exe() {
        let (Ok(key), Ok(parent)) = (std::env::var(CHILD_KEY), std::env::var(CHILD_PARENT)) else {
            return;
        };
        let _runtime = runtime_for_app_instance();
        let instance = AppInstance::FindOrRegisterForKey(&HSTRING::from(key)).unwrap();
        assert!(!instance.IsCurrent().unwrap(), "took the key for itself");
        assert_eq!(instance.ProcessId().unwrap().to_string(), parent);
    }

    #[test]
    fn command_lines_split_like_the_c_runtime() {
        assert_eq!(
            split_command_line(r#""C:\Program Files\v.exe" "C:\My Docs\a b.txt" x"#),
            [r"C:\Program Files\v.exe", r"C:\My Docs\a b.txt", "x"]
        );
        assert!(split_command_line("  ").is_empty());
    }
}
