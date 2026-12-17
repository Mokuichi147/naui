# naui-ios

The iOS and iPadOS backend of [naui](https://crates.io/crates/naui).

It creates real UIKit controls (`UIButton` / `UILabel` / `UITextField` / `UISlider` /
`UITableView` …) and forwards target/action and delegates to Rust closures. Drawing,
IME, accessibility, and theme changes are all handled by UIKit. The layout containers
are views that place their children in `layoutSubviews`, because UIKit has no grid and
`UIStackView` has no weights; how big each control wants to be is UIKit's answer.

Apps do not need to depend on it directly; `naui` pulls this crate in when
building for iOS. For cases the common API does not cover, each widget
returns its UIKit object through `native_*`.

It needs iOS 17 or later, and Xcode to build. It uses `unsafe` to call into
Objective-C.

## Tests

The tests run in the iOS Simulator. UIKit shows its UI only inside an app and from
the main thread, so the integration tests do not use the standard harness
(`harness = false`), and the runner set in the repository's `.cargo/config.toml`
wraps them in an `.app`. Boot a device first.

```sh
rustup target add aarch64-apple-ios-sim
cargo test --target aarch64-apple-ios-sim -p naui-ios
```

## License

MIT OR Apache-2.0
