//! Windows の exe にアイコンを埋め込む。`self-contained` フィーチャーのときは、
//! 同梱する Windows App SDK ランタイムのマニフェストも埋め込む。
//!
//! アイコンは、エクスプローラーとタスクマネージャーが exe から読む分。起動中の
//! 窓の分は `Settings::icon` が渡す (docs/distribution/app-icon.md)。
//!
//! マニフェストは、埋め込まなくても Windows 10 1903 以降では動く。OS が reg-free WinRT を
//! 持たない 1809 では、Windows App SDK が exe に埋め込まれたマニフェストしか
//! 読まないので要る。naui を使うアプリが同じことをするときの見本も兼ねる
//! (docs/windows-self-contained.md の「マニフェストを exe に埋め込む」)。

/// packaging/icon.png から作ったもの。絵を変えたら作り直す。
const ICON: &str = "packaging/windows/icon.ico";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={ICON}");

    // Windows の上で Web などへ向けてビルドするときは埋め込まない。
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon(ICON)
            // タスクマネージャーなどは、この説明をアプリの名前として出す。
            .set("FileDescription", "naui UI gallery")
            .set("ProductName", "naui UI gallery")
            .compile_for("gallery")
            .expect("embed the icon");
    }

    let windows_msvc = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if !windows_msvc || std::env::var_os("CARGO_FEATURE_SELF_CONTAINED").is_none() {
        return;
    }

    // naui のビルドが target/<profile>/naui-winappsdk/ に置くマニフェスト。
    // OUT_DIR は target/[<triple>/]<profile>/build/ の下にあり、深さは Cargo の版で
    // 違う (1.99 までは gallery-<hash>/out、1.100 からは gallery/<hash>/out)。
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let manifest = out_dir
        .ancestors()
        .find(|path| path.file_name() == Some("build".as_ref()))
        .and_then(std::path::Path::parent)
        .unwrap()
        .join("naui-winappsdk")
        .join("naui-winappsdk.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );
}
