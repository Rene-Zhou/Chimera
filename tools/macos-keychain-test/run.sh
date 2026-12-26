#!/bin/bash
set -euo pipefail
set +x
umask 077

if [[ $# -gt 1 || ( $# == 1 && $1 != --adhoc-only ) ]]; then
    echo "用法：$0 [--adhoc-only]" >&2
    exit 2
fi
[[ $(uname -s) == Darwin ]] || { echo "仅支持 macOS" >&2; exit 2; }

here=$(cd "$(dirname "$0")" && pwd -P)
work=$(mktemp -d /private/tmp/chimera-keychain.XXXXXXXX)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM
export CHIMERA_DEBUG_SIGNING_DIR="$work/signing"
cd "$work"

for build in A B; do
    app="$work/$build/Chimera.app"
    mkdir -p "$app/Contents/MacOS"
    cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
    <key>CFBundleIdentifier</key><string>io.github.rene.chimera.debug</string>
    <key>CFBundleExecutable</key><string>Chimera</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleVersion</key><string>1</string>
</dict></plist>
PLIST
    xcrun --sdk macosx clang -fobjc-arc -Wall -Wextra -Werror -Wno-deprecated-declarations \
        "-DBUILD=\"$build\"" "$here/probe.m" -o "$app/Contents/MacOS/Chimera" \
        -framework Foundation -framework Security -framework LocalAuthentication
    if [[ ${1-} == --adhoc-only ]]; then
        codesign --force --sign - --timestamp=none "$app"
    else
        "$here/../macos-debug/sign.sh" "$app"
    fi
    codesign --verify --strict "$app"
    hash=$(codesign -dv --verbose=4 "$app" 2>&1 | sed -n 's/^CDHash=//p')
    [[ $hash =~ ^[[:xdigit:]]{40}$ ]] || { echo "无法确认 $build 的 CDHash" >&2; exit 1; }
    echo "$build CDHash=$hash"
    if [[ $build == A ]]; then
        first=$hash
    elif [[ $hash == "$first" ]]; then
        echo "两个构建的 CDHash 相同" >&2
        exit 1
    fi
done

# 只通过管道传递本轮随机的钥匙串密码、账号和凭据，不写入参数、环境或日志。
sample=$(uuidgen && uuidgen && uuidgen)
probe() {
    printf '%s\n' "$sample" | ./Chimera.app/Contents/MacOS/Chimera "$1"
}

# 每次启动新进程，保持安装位置不变。
mv A/Chimera.app .
probe write
probe read
mv Chimera.app A/
mv B/Chimera.app .
result=0
probe read || result=$?
mv Chimera.app B/
mv A/Chimera.app .
probe read

case "${1-}:$result" in
    :0) echo "通过：稳定签名的 B 可非交互读取 A 的凭据" ;;
    --adhoc-only:3) echo "通过：ad-hoc 的 B 需要重新授权" ;;
    --adhoc-only:0) echo "本机 ad-hoc 的 B 也可非交互读取，未复现授权差异" >&2; exit 1 ;;
    *) echo "B 未达到预期，退出码 $result" >&2; exit 1 ;;
esac
