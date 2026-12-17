#!/bin/sh
# iOS シミュレータ向けの cargo ランナー。
#
# cargo が作るのは裸の実行ファイルなので、最小の .app に包み、起動中の
# シミュレータへ入れて動かす。標準出力と標準エラーはそのまま流れる。
# .cargo/config.toml から呼ばれるので、普段は次のように使う。
#
#   cargo run -p counter --target aarch64-apple-ios-sim
#   cargo test -p naui --test actions --target aarch64-apple-ios-sim
#
# 環境変数
#   NAUI_IOS_DEVICE  使うシミュレータの UDID か名前 (既定は booted = 起動中のもの)
#   NAUI_IOS_PLIST   .app に入れる Info.plist (既定は最小のもの)
#   NAUI_IOS_DETACH  1 なら起動だけして戻る (終わりを待たない)
set -eu

binary=$1
shift
device=${NAUI_IOS_DEVICE:-booted}

# 単体テスト (libtest) は UIKit を使わず、終了コードも要るので、そのまま動かす。
# naui のテストと普通のアプリは UIApplicationMain を使うので .app にする。
if nm "$binary" 2>/dev/null | grep -q test_main_static; then
    exec xcrun simctl spawn "$device" "$binary" "$@"
fi

# テストの実行ファイルには ハッシュが付く (actions-0123456789abcdef)。
# 作り直すたびに別のアプリが増えないよう、名前からは落とす。
file=$(basename "$binary")
name=$(printf '%s' "$file" | sed -E 's/-[0-9a-f]{16}$//')
id="dev.naui.$(printf '%s' "$name" | tr '_' '-')"
app="$(dirname "$binary")/$name.app"

rm -rf "$app"
mkdir -p "$app"
cp "$binary" "$app/$name"
if [ -n "${NAUI_IOS_PLIST:-}" ]; then
    cp "$NAUI_IOS_PLIST" "$app/Info.plist"
    id=$(plutil -extract CFBundleIdentifier raw "$app/Info.plist")
    plutil -replace CFBundleExecutable -string "$name" "$app/Info.plist"
else
    cat >"$app/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>$id</string>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleLocalizations</key><array><string>en</string><string>ja</string></array>
    <key>CFBundleAllowMixedLocalizations</key><true/>
    <key>CFBundleExecutable</key><string>$name</string>
    <key>CFBundleName</key><string>$name</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>1.0</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>LSRequiresIPhoneOS</key><true/>
    <key>MinimumOSVersion</key><string>17.0</string>
    <key>UIDeviceFamily</key><array><integer>1</integer><integer>2</integer></array>
    <key>UILaunchScreen</key><dict/>
</dict>
</plist>
PLIST
fi

xcrun simctl install "$device" "$app"
if [ "${NAUI_IOS_DETACH:-}" = 1 ]; then
    exec xcrun simctl launch --terminate-running-process "$device" "$id" "$@"
fi

# simctl launch はアプリの終了コードを伝えない。テストの成否は、最後に出る集計で読む。
log=$(mktemp)
trap 'rm -f "$log"' EXIT
xcrun simctl launch --console-pty --terminate-running-process "$device" "$id" "$@" | tee "$log"

if [ "$file" != "$name" ]; then
    # テスト。--list のときは集計が出ない。
    for argument in "$@"; do
        [ "$argument" = --list ] && exit 0
    done
    grep -q '^test result: ok' "$log"
fi
