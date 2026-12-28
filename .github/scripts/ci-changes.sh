#!/usr/bin/env bash
# 変わったファイルの一覧から、CI のどのジョブを走らせるかを決める。
#
# 標準入力に 1 行 1 パス (リポジトリの根からの相対パス) を受け取り、
# GITHUB_OUTPUT へそのまま足せる `キー=true|false` の行を出す。キーは
# fmt / macos / ios / windows / linux / web の 6 つで、ci.yml の各ジョブの if と
# CI 完了 (ci-ok) の突き合わせがこの名前を読む。
#
#   git diff --name-only --no-renames HEAD^1 HEAD | .github/scripts/ci-changes.sh
#   .github/scripts/ci-changes.sh --all   # 一覧を読まずに全部走らせる
#
# 絞るのは下に書いた対応だけで、知らないパスは全部走らせる。ファイルを
# 足したときに、ここを書き換え忘れても検査が抜けないようにするため。
set -euo pipefail

fmt=false
macos=false
ios=false
windows=false
linux=false
web=false

all() {
    fmt=true
    macos=true
    ios=true
    windows=true
    linux=true
    web=true
}

if [ "${1:-}" = --all ]; then
    all
else
    while IFS= read -r path; do
        [ -n "$path" ] || continue

        # 根にある Markdown (README.md など) は、どのクレートも取り込まない。
        # crates/naui/README.md は lib.rs が取り込むので、下の crates/naui/* に入る。
        if [[ $path != */* && $path == *.md ]]; then
            continue
        fi

        case "$path" in
            # シミュレータでテストを動かすランナー。下の tools/* より先に見る。
            tools/ios-sim-runner.sh) ios=true ;;

            # どのジョブも読まないもの。tools/ はワークスペースから外してあり
            # (Cargo.toml の exclude)、CI ではビルドしない。release.yml は
            # タグの push でだけ動き、このワークフローでは確かめられない。
            docs/* | LICENSE-* | .gitignore | tools/* | .github/workflows/release.yml) ;;

            # バックエンドのクレートは自分の環境のジョブでだけビルドされる
            # (naui の Cargo.toml が target ごとに依存を分けている)。
            # cargo fmt --all は全クレートを見るので、Rust のコードが変われば fmt も走らせる。
            crates/naui-macos/*)
                macos=true
                fmt=true
                ;;
            crates/naui-ios/*)
                ios=true
                fmt=true
                ;;
            crates/naui-windows/* | crates/naui-winui3/*)
                windows=true
                fmt=true
                ;;
            crates/naui-gtk/*)
                linux=true
                fmt=true
                ;;
            crates/naui-web/*)
                web=true
                fmt=true
                ;;

            # ジョブの中でだけ使う補助。
            .github/scripts/gallery-smoke.ps1) windows=true ;;
            .github/actions/apt-install/*) linux=true ;;
            examples/gallery/web/*) web=true ;;

            # それ以外 (naui-core / naui / naui-app / naui-charts / naui-markdown /
            # naui-webview / naui-code-editor / naui-extras、examples、
            # ルートの Cargo.toml と Cargo.lock、.cargo/、ci.yml、このスクリプト
            # 自身、知らないパス) は全部の環境に効きうるので、全部走らせる。
            *) all ;;
        esac
    done
fi

for key in fmt macos ios windows linux web; do
    echo "$key=${!key}"
done
