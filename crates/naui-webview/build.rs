//! Windows only: places WebView2's `Microsoft.Web.WebView2.Core.dll` where exes go.
//!
//! WinUI 3's `WebView2` control loads its engine through the WinRT classes of
//! `Microsoft.Web.WebView2.Core.dll`. The Windows App SDK registers those classes
//! (both the installed framework package and the runtime naui's `self-contained`
//! bundles), but neither ships the DLL: it comes from the `Microsoft.Web.WebView2`
//! NuGet package, and an app is expected to carry it next to its exe. Without it the
//! control is placed but its engine never starts (`CoreWebView2Initialized` never
//! comes), so this script fetches the package and places the DLL next to the exes,
//! for the framework-dependent and the self-contained runtime alike.
//!
//! The way of fetching and placing follows naui-winui3's `build.rs` (the version and
//! SHA-512 are pinned, the `.nupkg` is cached in the build-dir, `NAUI_WINAPPSDK_PACKAGES`
//! can point to a directory of `.nupkg`s instead of downloading). It is a separate copy
//! because a build script cannot use another crate's build script.
//!
//! Where it is placed:
//!
//! - `<target-dir>/[<triple>/]<profile>/` and `examples/` below it (`cargo run`)
//! - `<build-dir>/[<triple>/]<profile>/deps/` (test exes, up to Cargo 1.99)
//! - `<build-dir>/[<triple>/]<profile>/naui-webview/` (from Cargo 1.100 each test exe
//!   has a directory of its own, which a build script cannot know; this crate's tests
//!   copy the DLL next to themselves from here)

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    #[cfg(windows)]
    if let Err(message) = core_dll::run() {
        eprintln!("error: cannot place WebView2's Microsoft.Web.WebView2.Core.dll: {message}");
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    println!(
        "cargo:warning=naui-webview: Microsoft.Web.WebView2.Core.dll is placed only when building on Windows; \
         place it next to the exe yourself, or WebView2 stays empty"
    );
}

#[cfg(windows)]
mod core_dll {
    use std::env;
    use std::fs;
    use std::io::{Cursor, Read};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, UNIX_EPOCH};

    use sha2::{Digest, Sha512};

    /// The modification time given to the extracted files (2000-01-01, in UNIX seconds).
    const PLACED_MTIME: u64 = 946_684_800;

    /// The `Microsoft.Web.WebView2` package the DLL comes from.
    ///
    /// The version is the one WinUI depends on: the `Microsoft.WindowsAppSDK.WinUI`
    /// 2.3.9 package naui-winui3 bundles (`crates/naui-winui3/build/packages.rs`) lists
    /// `Microsoft.Web.WebView2` 1.0.3719.77 among its dependencies, and naui-webview's
    /// hand-written projection (`src/windows.rs`) was written from the same version's
    /// `Microsoft.Web.WebView2.Core.winmd`. The SHA-512 is the `packageHash` in
    /// nuget.org's catalog.
    const ID: &str = "microsoft.web.webview2";
    const VERSION: &str = "1.0.3719.77";
    const SHA512: &str = "0a9abb1068228e208dd258354654d9b99711933ca8fd4494f5c1093123e1e851b83cb8e64c4a49e4d2ae26a434e8e36755501109c4cb7f7d488e3845254ac0a7";

    const DLL: &str = "Microsoft.Web.WebView2.Core.dll";

    /// Placed next to the DLL: the package's license (BSD-style, which asks for the
    /// notice to be carried with the binary) and third-party notices.
    const LICENSE: (&str, &str) = ("LICENSE.txt", "WebView2-LICENSE.txt");
    const NOTICE: (&str, &str) = ("NOTICE.txt", "WebView2-NOTICE.txt");

    /// Shared with naui-winui3: a directory of `.nupkg`s to use instead of downloading.
    const PACKAGES_ENV: &str = "NAUI_WINAPPSDK_PACKAGES";
    /// Shared with naui-winui3: the target-dir, when Cargo's build-dir is separate.
    const TARGET_DIR_ENV: &str = "NAUI_WINAPPSDK_TARGET_DIR";
    /// The directory below the profile that this crate's tests copy the DLL from.
    const STAGING_DIR: &str = "naui-webview";

    pub(crate) fn run() -> Result<(), String> {
        for name in [
            PACKAGES_ENV,
            TARGET_DIR_ENV,
            "CARGO_BUILD_BUILD_DIR",
            "CARGO_TARGET_DIR",
            "CARGO_BUILD_TARGET_DIR",
        ] {
            println!("cargo:rerun-if-env-changed={name}");
        }

        // The package has x64, arm64 and x86 builds (no arm64ec one).
        let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("x86_64") => "x64",
            Ok("aarch64") => "arm64",
            Ok("x86") => "x86",
            other => return Err(format!("unsupported architecture: {other:?}")),
        };

        let out_dir = PathBuf::from(env::var("OUT_DIR").map_err(|e| e.to_string())?);
        let unit = out_dir.parent().ok_or("OUT_DIR has no parent")?;
        // Up to Cargo 1.99 the unit's parent is `build`; from 1.100 its grandparent is.
        let build_dir = unit
            .ancestors()
            .skip(1)
            .take(2)
            .find(|path| path.file_name() == Some("build".as_ref()))
            .ok_or_else(|| {
                format!(
                    "cannot work out the output directory from OUT_DIR: {}",
                    out_dir.display()
                )
            })?;
        let build_profile = build_dir
            .parent()
            .ok_or("the build directory has no parent")?;
        let has_deps = unit.parent() == Some(build_dir);
        let artifact_profile = artifact_profile(build_profile)?;

        // 正本は OUT_DIR に置く (依存クレートのビルド結果として、CI のキャッシュの
        // 復元でも残る)。
        let staging = out_dir.join(format!("webview2-{VERSION}-{arch}"));
        if !staging.join(DLL).is_file() {
            let bytes = obtain(&build_dir.join("naui-webview-packages"))?;
            extract(&bytes, arch, &staging)?;
        }

        let mut destinations = vec![
            artifact_profile.clone(),
            artifact_profile.join("examples"),
            build_profile.join(STAGING_DIR),
        ];
        if has_deps {
            destinations.push(build_profile.join("deps"));
        }
        destinations.dedup();
        for destination in &destinations {
            place(&staging, destination)?;
        }

        // 並べた DLL が消えたら (CI のキャッシュの復元など)、走り直して並べ直す。
        println!(
            "cargo:rerun-if-changed={}",
            artifact_profile.join(DLL).display()
        );
        Ok(())
    }

    /// The profile directory where exes go (`<target-dir>/[<triple>/]<profile>`). The
    /// same as naui-winui3's `artifact_profile`.
    fn artifact_profile(build_profile: &Path) -> Result<PathBuf, String> {
        let profile = build_profile
            .file_name()
            .ok_or_else(|| format!("cannot tell the profile: {}", build_profile.display()))?;
        let mut relative = PathBuf::new();
        if let (Some(parent), Ok(target)) = (build_profile.parent(), env::var("TARGET")) {
            if parent.file_name() == Some(target.as_ref()) {
                relative.push(target);
            }
        }
        relative.push(profile);

        if let Some(root) = env::var_os(TARGET_DIR_ENV) {
            let root = PathBuf::from(root);
            if !root.is_absolute() {
                return Err(format!(
                    "{TARGET_DIR_ENV} must be an absolute path: {}",
                    root.display()
                ));
            }
            return Ok(root.join(relative));
        }
        if env::var_os("CARGO_BUILD_BUILD_DIR").is_some() {
            for name in ["CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR"] {
                if let Some(root) = env::var_os(name).map(PathBuf::from) {
                    if root.is_absolute() {
                        return Ok(root.join(relative));
                    }
                }
            }
            return Err(format!(
                "cannot tell where the exe is output, because Cargo's build-dir \
                 (CARGO_BUILD_BUILD_DIR) is separate. Set {TARGET_DIR_ENV} (or \
                 CARGO_TARGET_DIR) to the target-dir as an absolute path"
            ));
        }
        Ok(build_profile.to_path_buf())
    }

    fn file_name() -> String {
        format!("{ID}.{VERSION}.nupkg")
    }

    /// Obtains the `.nupkg`: from `NAUI_WINAPPSDK_PACKAGES`, the cache or nuget.org,
    /// in that order. Whatever it gets is used only after verifying its SHA-512.
    fn obtain(cache: &Path) -> Result<Vec<u8>, String> {
        let name = file_name();

        if let Some(directory) = env::var_os(PACKAGES_ENV) {
            let path = Path::new(&directory).join(&name);
            let bytes = fs::read(&path).map_err(|e| describe(&path, e))?;
            verify(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            return Ok(bytes);
        }

        let cached = cache.join(&name);
        if let Ok(bytes) = fs::read(&cached) {
            if verify(&bytes).is_ok() {
                return Ok(bytes);
            }
            let _ = fs::remove_file(&cached);
        }

        if env::var("CARGO_NET_OFFLINE").as_deref() == Ok("true") {
            return Err(format!(
                "cannot download {name} while offline. Set {PACKAGES_ENV} to a directory containing it"
            ));
        }

        fs::create_dir_all(cache).map_err(|e| describe(cache, e))?;
        let url = format!("https://api.nuget.org/v3-flatcontainer/{ID}/{VERSION}/{name}");
        let partial = cache.join(format!("{name}.partial"));
        let status = Command::new("curl")
            .args(["--fail", "--silent", "--show-error", "--location"])
            .args(["--retry", "3", "--retry-all-errors", "--output"])
            .arg(&partial)
            .arg(&url)
            .status()
            .map_err(|e| {
                format!("cannot start curl ({e}). Setting {PACKAGES_ENV} to a directory containing {name} avoids downloading")
            })?;
        if !status.success() {
            let _ = fs::remove_file(&partial);
            return Err(format!("cannot download {url} ({status})"));
        }
        let bytes = fs::read(&partial).map_err(|e| describe(&partial, e))?;
        if let Err(e) = verify(&bytes) {
            let _ = fs::remove_file(&partial);
            return Err(format!("{url}: {e}"));
        }
        fs::rename(&partial, &cached).map_err(|e| describe(&cached, e))?;
        Ok(bytes)
    }

    fn verify(bytes: &[u8]) -> Result<(), String> {
        let actual: String = Sha512::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if actual == SHA512 {
            Ok(())
        } else {
            Err(format!(
                "SHA-512 does not match (expected {SHA512}, actual {actual})"
            ))
        }
    }

    /// Takes the DLL for `arch` and the license texts out of the package into `staging`.
    fn extract(bytes: &[u8], arch: &str, staging: &Path) -> Result<(), String> {
        if staging.exists() {
            fs::remove_dir_all(staging).map_err(|e| describe(staging, e))?;
        }
        fs::create_dir_all(staging).map_err(|e| describe(staging, e))?;
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| format!("cannot open {}: {e}", file_name()))?;
        let dll = format!("runtimes/win-{arch}/native_uap/{DLL}");
        for (entry_name, file) in [(dll.as_str(), DLL), LICENSE, NOTICE] {
            let mut entry = archive
                .by_name(entry_name)
                .map_err(|e| format!("{} has no {entry_name}: {e}", file_name()))?;
            let mut contents = Vec::new();
            entry
                .read_to_end(&mut contents)
                .map_err(|e| format!("cannot read {entry_name}: {e}"))?;
            let target = staging.join(file);
            fs::write(&target, contents).map_err(|e| describe(&target, e))?;
            // 並べた DLL は再実行の条件 (rerun-if-changed) にしている。Cargo はこの
            // スクリプトが走り始めた時刻より新しいと「変わった」とみなすので、
            // 作った直後の時刻のままだと毎回走り直す。中身は同じなので過去へ戻す
            // (naui-winui3 のマニフェストと同じ扱い)。
            fs::File::options()
                .write(true)
                .open(&target)
                .and_then(|f| f.set_modified(UNIX_EPOCH + Duration::from_secs(PLACED_MTIME)))
                .map_err(|e| describe(&target, e))?;
        }
        Ok(())
    }

    /// Places the staged files into `destination`. A file of the same size is left
    /// alone (a running exe holds the DLL it loaded); otherwise hard links, or copies.
    fn place(staging: &Path, destination: &Path) -> Result<(), String> {
        fs::create_dir_all(destination).map_err(|e| describe(destination, e))?;
        for file in [DLL, LICENSE.1, NOTICE.1] {
            let source = staging.join(file);
            let target = destination.join(file);
            if let Ok(existing) = target.metadata() {
                let size = source.metadata().map_err(|e| describe(&source, e))?.len();
                if existing.len() == size {
                    continue;
                }
                fs::remove_file(&target).map_err(|e| {
                    format!(
                        "cannot replace {}. If an exe that uses it is running, quit it: {e}",
                        target.display()
                    )
                })?;
            }
            if fs::hard_link(&source, &target).is_err() {
                fs::copy(&source, &target).map_err(|e| describe(&target, e))?;
            }
        }
        Ok(())
    }

    fn describe(path: &Path, error: std::io::Error) -> String {
        format!("{}: {error}", path.display())
    }
}
