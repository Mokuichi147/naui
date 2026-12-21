#!/bin/sh
# 正方形の PNG から macOS のアイコン (.icns) を作る。
#
#   tools/macos-icns.sh icon.png icon.icns
set -eu

[ $# -eq 2 ] || { echo "使い方: $0 <PNG> <出力する .icns>" >&2; exit 2; }
png=$1
out=$2

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/icon.iconset"
for size in 16 32 128 256 512; do
    double=$((size * 2))
    sips -z "$size" "$size" "$png" \
        --out "$work/icon.iconset/icon_${size}x${size}.png" >/dev/null
    sips -z "$double" "$double" "$png" \
        --out "$work/icon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$work/icon.iconset" -o "$out"
