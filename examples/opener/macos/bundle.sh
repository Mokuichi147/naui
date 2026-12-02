#!/bin/sh
# opener を .app に包む。LaunchServices に登録すると、ファイルの関連付けと
# URL スキームが効く。
#
#   examples/opener/macos/bundle.sh            # target/opener.app を作る
#   examples/opener/macos/bundle.sh --register # 作って LaunchServices に登録する
#
# 一時ディレクトリ (/tmp など) に置いた .app は、登録しても URL スキームが
# 効かない。リポジトリの target/ のようにホームの下に置く。
set -eu
root="$(cd "$(dirname "$0")/../../.." && pwd)"
cargo build -p opener --manifest-path "$root/Cargo.toml"
app="$root/target/opener.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$root/target/debug/opener" "$app/Contents/MacOS/opener"
cp "$root/examples/opener/macos/Info.plist" "$app/Contents/Info.plist"
echo "作成: $app"
if [ "${1:-}" = "--register" ]; then
  lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
  "$lsregister" -f "$app"
  echo "登録しました。外すときは: $lsregister -u \"$app\""
fi
