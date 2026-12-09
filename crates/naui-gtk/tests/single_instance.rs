//! A second launch of a single-instance app hands its files, or a bare reopen, to
//! the process that already runs, through `GApplication` on the session bus.
//!
//! The test binary is the first instance itself: it runs `naui_gtk::run`, and from
//! inside it launches copies of itself as later instances. Each copy must return
//! from `run` without building a UI (exit code 0), and what it was given must reach
//! `on_open` or `on_reopen` here.
//!
//! It needs a D-Bus session bus (CI runs the tests under `dbus-run-session`).
//! Without one, GApplication is never unique, so the test is reported as SKIP and
//! the exit code is not 0, as the other integration tests do.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use gtk::gio;
use naui_core::{OpenTarget, Settings};

/// Each later launch's arguments and exit code.
type Launches = Vec<(Vec<String>, i32)>;

/// The environment variable that makes a copy of this binary a later launch, with
/// the app ID to use.
const LATER: &str = "NAUI_SINGLE_INSTANCE_LATER_APP_ID";

fn main() {
    if let Ok(app_id) = std::env::var(LATER) {
        later_launch(&app_id);
        return;
    }
    if gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).is_err() {
        println!("SKIP ... 単一インスタンスの受け渡し (セッションバスが無い)");
        std::process::exit(1);
    }
    first_launch();
}

/// A later launch: `run` must hand everything over and return without building.
fn later_launch(app_id: &str) {
    let settings = Settings::new("single instance test").app_id(app_id);
    let result = naui_gtk::run(settings, |_| {
        eprintln!("後の起動なのに UI を組み立てた");
        std::process::exit(3);
    });
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(4);
    }
}

fn first_launch() {
    let app_id = format!("org.naui.SingleInstanceTest.p{}", std::process::id());
    let dir = std::env::temp_dir().join(format!("naui-single-instance-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("作業用のディレクトリ");
    let dir = dir.canonicalize().expect("作業用のディレクトリの絶対パス");
    let first = dir.join("first.txt");

    let opened = Rc::new(RefCell::new(Vec::<Vec<OpenTarget>>::new()));
    let reopened = Rc::new(Cell::new(0));
    let launches: Rc<RefCell<Launches>> = Rc::default();

    let settings = Settings::new("single instance test")
        .app_id(&app_id)
        .open_targets([OpenTarget::File(first.clone())]);
    let (sink, count, results) = (opened.clone(), reopened.clone(), launches.clone());
    let (later_id, later_dir) = (app_id.clone(), dir.clone());
    naui_gtk::run(settings, move |ui| {
        ui.on_open(move |targets| sink.borrow_mut().push(targets.to_vec()));
        ui.on_reopen(move || count.set(count.get() + 1));
        let window = ui.window("single instance", 240.0, 120.0)?;
        window.show();

        // 後の起動を順に走らせ、終わったら UI スレッドで畳む。
        let done = ui.clone();
        let finish = ui.tasks().channel(move |codes: Launches| {
            *results.borrow_mut() = codes;
            let quit = done.clone();
            done.tasks().spawn(async move {
                // 最後の受け渡しが届くのを少し待つ。
                quit.tasks().sleep(Duration::from_millis(500)).await;
                quit.quit();
            });
        });
        std::thread::spawn(move || {
            let runs: [&[&str]; 3] = [
                // パスの無い URL も、GVfs が書き換えずにそのまま届くこと。
                &[
                    "second.txt",
                    "nauitest://item/7",
                    "nauitest://host?x=1",
                    "nauitest:bare",
                ],
                &[],
                &["--", "-dash.txt"],
            ];
            let codes = runs
                .iter()
                .map(|args| {
                    let code = launch_later(&later_id, &later_dir, args);
                    (args.iter().map(|a| a.to_string()).collect(), code)
                })
                .collect();
            let _ = finish.send(codes);
        });
        Ok(())
    })
    .expect("最初の起動");

    let _ = std::fs::remove_dir_all(&dir);
    let mut failed = false;
    for (args, code) in launches.borrow().iter() {
        if *code != 0 {
            println!("FAIL ... 後の起動 {args:?} の終了コードが {code}");
            failed = true;
        }
    }
    let expected = vec![
        vec![OpenTarget::File(first)],
        vec![
            OpenTarget::File(dir.join("second.txt")),
            OpenTarget::Url("nauitest://item/7".into()),
            OpenTarget::Url("nauitest://host?x=1".into()),
            OpenTarget::Url("nauitest:bare".into()),
        ],
        vec![OpenTarget::File(dir.join("-dash.txt"))],
    ];
    check(&mut failed, "開くもの", &*opened.borrow(), &expected);
    check(&mut failed, "再オープンの回数", &reopened.get(), &1);
    if launches.borrow().len() != 3 {
        println!("FAIL ... 後の起動が終わる前に畳まれた");
        failed = true;
    }
    if failed {
        std::process::exit(1);
    }
    println!("ok   ... 後の起動のファイルと再オープンが、動いているプロセスへ届く");
}

/// Runs a copy of this binary as a later launch in `dir`, and returns its exit
/// code (-1 if it could not be run or was killed).
fn launch_later(app_id: &str, dir: &Path, args: &[&str]) -> i32 {
    let exe: PathBuf = std::env::current_exe().expect("テストの exe");
    Command::new(exe)
        .args(args)
        .current_dir(dir)
        .env(LATER, app_id)
        .status()
        .ok()
        .and_then(|status| status.code())
        .unwrap_or(-1)
}

fn check<T: PartialEq + std::fmt::Debug>(failed: &mut bool, what: &str, actual: &T, expected: &T) {
    if actual == expected {
        println!("ok   ... {what}");
    } else {
        println!("FAIL ... {what}\n  実際: {actual:?}\n  期待: {expected:?}");
        *failed = true;
    }
}
