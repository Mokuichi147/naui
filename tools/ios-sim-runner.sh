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

# .app に包むのは UIApplicationMain を呼ぶもの (naui のテストと普通のアプリ) だけ。
# それ以外はそのまま動かす。spawn なら終了コードも伝わる。
#
# すぐ終わるプロセスを .app で起動すると、simctl launch は起動を見届ける前に
# 相手を見失う。「起動したが、もう終わった」で失敗する、pid の行だけで出力が
# 届かない、何も返さず止まる、のどれかになる。CI で naui の単体テスト
# (0.01 秒で終わる) がときどき落ちていたのはこれ。
#
# 単体テスト (libtest) は、ハーネスの入口が入っているかでも見分ける。入口の名前は
# Rust の版で変わる (test::test_main_static、1.100 では test::test_main_env_args) ので、
# 共通する `4test<長さ>test_main` を探す。名前の符号化が v0 でも旧式でも含まれる。
# nm が読めないときは、これまでどおり .app にする。
if undefined=$(nm -u "$binary" 2>/dev/null) &&
    { ! printf '%s\n' "$undefined" | grep -qx _UIApplicationMain ||
        nm "$binary" 2>/dev/null | grep -Eq '4test[0-9]+test_main'; }; then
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

if [ "$file" = "$name" ]; then
    # 普通のアプリ。終わるまで出力を流す。
    exec xcrun simctl launch --console-pty --terminate-running-process "$device" "$id" "$@"
fi

# テスト。--list のときは集計が出ない。
for argument in "$@"; do
    if [ "$argument" = --list ]; then
        exec xcrun simctl launch --console-pty --terminate-running-process "$device" "$id" "$@"
    fi
done

# simctl launch はアプリの終了コードを伝えない。テストの成否は、最後に出る集計で読む。
#
# それでも起動に失敗して、テストの出力が何も届かないことがある。テストが 1 つも
# 始まっていないので、そのときに限って起動し直す。始まってから落ちたものは
# 繰り返さない。
log=$(mktemp)
started=$(mktemp)
trap 'rm -f "$log" "$started"' EXIT

# 集計を出さずにアプリが消えたときに、理由の手がかりを出す。simctl launch は
# クラッシュもシステムによる終了も伝えないので、テストの出力だけでは見分けられない。
explain_disappearance() {
    echo "ios-sim-runner: 集計の前にアプリが消えました。システムの記録:" >&2
    # simctl launch は、アプリが終わると「<アプリの ID>: <pid>」を出す。同じ ID の
    # ほかのテストの記録と混ざらないよう、pid で絞る。
    pid=$(tr -d '\r' <"$log" | sed -n "s/.*$id: \([0-9][0-9]*\)\$/\1/p" | tail -1)
    reason=$(xcrun simctl spawn "$device" log show --last 2m --style compact --predicate \
        "process == 'runningboardd' AND eventMessage CONTAINS '[app<$id(' AND eventMessage CONTAINS '>:$pid]'" 2>/dev/null |
        grep -E 'Terminating with context|that process \[app<.* exited with context' | tail -4) || true
    printf '%s\n' "${reason:-(見つかりません)}" >&2
    case "$reason" in
        *domain:signal*) ;;
        *) return 0 ;;
    esac
    # クラッシュの記録は Mac 側に、30 秒ほど遅れて書かれる。
    waited=0
    while [ "$waited" -lt 60 ]; do
        report=$(find "$HOME/Library/Logs/DiagnosticReports" -maxdepth 1 \
            -name "$name-*.ips" -newer "$started" 2>/dev/null | head -1)
        if [ -n "$report" ]; then
            echo "ios-sim-runner: クラッシュの記録 $report" >&2
            cat "$report" >&2
            echo >&2
            return 0
        fi
        sleep 1
        waited=$((waited + 1))
    done
    echo "ios-sim-runner: クラッシュの記録は見つかりませんでした" >&2
}
attempts=3
attempt=1
while :; do
    touch "$started"
    xcrun simctl launch --console-pty --terminate-running-process "$device" "$id" "$@" | tee "$log"
    if grep -q '^test result: ok' "$log"; then
        exit 0
    fi
    if grep -Eq '^test result:|^running [0-9]+ tests?' "$log"; then
        grep -q '^test result:' "$log" || explain_disappearance
        echo "ios-sim-runner: テストが失敗したか、途中で終わりました" >&2
        exit 1
    fi
    if [ "$attempt" -ge "$attempts" ]; then
        echo "ios-sim-runner: $attempts 回起動しても、テストの出力が届きませんでした" >&2
        exit 1
    fi
    echo "ios-sim-runner: テストの出力が届かないまま終わったので、起動し直します ($attempt/$attempts)" >&2
    attempt=$((attempt + 1))
    sleep 2
done
