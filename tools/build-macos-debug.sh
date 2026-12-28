#!/bin/bash
set -euo pipefail

fail() {
  echo "$*" >&2
  exit 1
}

[[ $(uname -s) == Darwin ]] || fail "请在 macOS 上构建调试包。"
root=$(cd "$(dirname "$0")/.." && pwd -P)
sign="$root/tools/macos-debug/sign.sh"
[[ -x "$sign" ]] || fail "找不到可执行的签名脚本 $sign"

target=${CARGO_TARGET_DIR:-target}
[[ $target == /* ]] || target="$root/$target"
export CARGO_TARGET_DIR="$target"
app="$target/debug/bundle/macos/Chimera.app"
plist="$app/Contents/Info.plist"

check_bundle() {
  local key
  [[ ! -L "$app" && $(plutil -extract CFBundleIdentifier raw "$plist") == io.github.rene.chimera.debug ]] ||
    fail "目标不是 Chimera 调试包，已停止处理 $app"
  for key in CFBundleDocumentTypes UTImportedTypeDeclarations UTExportedTypeDeclarations CFBundleURLTypes; do
    if plutil -type "$key" "$plist" &>/dev/null; then
      fail "调试包不能声明 $key"
    fi
  done
}

check_idle() {
  local executable output
  executable=$(plutil -extract CFBundleExecutable raw "$plist")
  # 按文件检查，避免把其他目录下的同名应用当成当前调试包。
  if output=$(lsof -t "$app/Contents/MacOS/$executable" 2>&1); then
    fail "请先退出正在使用的调试包 $app"
  elif [[ $? != 1 || -n $output ]]; then
    fail "无法检查调试包是否正在运行 $output"
  fi
}

if [[ -e "$app" || -L "$app" ]]; then
  check_bundle
  check_idle
fi
(
  cd "$root/app/src-tauri"
  pnpm dlx @tauri-apps/cli@2.13.0 build --debug --bundles app \
    --config '{"bundle":{"active":true}}' -- --locked
)
check_bundle
check_idle
"$sign" "$app"
check_bundle
codesign --verify --deep --strict "$app"
signature=$(codesign -dv --verbose=4 "$app" 2>&1)
grep -q '^Authority=.' <<<"$signature" || fail "调试包缺少证书签名。"
echo "已验证调试包 $app"
