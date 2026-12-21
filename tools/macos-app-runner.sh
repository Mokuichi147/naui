#!/bin/sh
# macOS 向けの cargo ランナー。アイコンのあるアプリを .app に包んで動かす。
#
# Dock とアプリのダイアログのほか (アクティビティモニタ、Mission Control など) は、
# アプリが実行中に設定したアイコンではなく .app のアイコンを見る。cargo が作る
# 裸の実行ファイルのままだと、そこには汎用の「exec」の絵が出る。
# .cargo/config.toml の別名から呼ばれ、`cargo app -p gallery` で使う。
#
# .app の中の実行ファイルをそのまま exec するので、標準入出力・引数・作業
# ディレクトリ・終了コードは、裸で動かしたときと変わらない。
#
# アイコンは、パッケージの packaging/icon.png、assets/icon.png、icon.png の順に
# 探す。環境変数 NAUI_MACOS_ICON で PNG を指定することもできる。無ければ包まない。
# テストも包まない。
set -eu

binary=$1
shift

# テストの実行ファイルにはハッシュが付く (appkit-0123456789abcdef)。
if basename "$binary" | grep -Eq -- '-[0-9a-f]{16}$'; then
    exec "$binary" "$@"
fi

icon=${NAUI_MACOS_ICON:-}
if [ -z "$icon" ]; then
    for candidate in packaging/icon.png assets/icon.png icon.png; do
        if [ -f "${CARGO_MANIFEST_DIR:-.}/$candidate" ]; then
            icon="${CARGO_MANIFEST_DIR:-.}/$candidate"
            break
        fi
    done
fi
[ -n "$icon" ] || exec "$binary" "$@"

name=$(basename "$binary")
app="$binary.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"
if [ ! -f "$contents/Resources/icon.icns" ] || [ "$icon" -nt "$contents/Resources/icon.icns" ]; then
    "$(dirname "$0")/macos-icns.sh" "$icon" "$contents/Resources/icon.icns"
fi
cat >"$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>dev.naui.$(printf '%s' "$name" | tr '_' '-')</string>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleAllowMixedLocalizations</key><true/>
    <key>CFBundleExecutable</key><string>$name</string>
    <key>CFBundleIconFile</key><string>icon</string>
    <key>CFBundleName</key><string>$name</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>1.0</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
# 動いている前の実行ファイルに上書きしないよう、消してから置く。
rm -f "$contents/MacOS/$name"
cp "$binary" "$contents/MacOS/$name"
codesign --force --sign - "$app" 2>/dev/null
exec "$contents/MacOS/$name" "$@"
