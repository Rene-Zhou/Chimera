#!/usr/bin/env bash
# GitHub Ubuntu runner，仓库根目录。只使用镜像已经接受许可的 SDK 包。
set -euo pipefail

export JAVA_HOME="${JAVA_HOME_21_X64:?}"
export PATH="$JAVA_HOME/bin:${ANDROID_HOME:?}/cmdline-tools/latest/bin:$PATH"
java -version
command -v apkanalyzer
ndk=28.2.13676358
export NDK_HOME="$ANDROID_HOME/ndk/$ndk"
export ANDROID_NDK_HOME="$NDK_HOME" ANDROID_NDK_ROOT="$NDK_HOME" ANDROID_NDK="$NDK_HOME"

# Gradle 已禁用自动下载。API 37 的正式 SDK 包名带 .0。
ensure_package() {
  local package=$1 file=$2
  if [[ ! -s "$file" ]]; then
    if ! sdkmanager --sdk_root="$ANDROID_HOME" --install "$package" </dev/null || [[ ! -s "$file" ]]; then
      echo "::error::无法安装 ${package}，请核对镜像许可、写权限和下载日志。CI 不接受新许可。"
      exit 1
    fi
  fi
  echo "SDK 已就绪 $package"
}
ensure_package 'platforms;android-36' "$ANDROID_HOME/platforms/android-36/android.jar"
ensure_package 'platforms;android-37.0' "$ANDROID_HOME/platforms/android-37.0/android.jar"
for version in 36.0.0 37.0.0; do
  ensure_package "build-tools;$version" "$ANDROID_HOME/build-tools/$version/aapt2"
done
ensure_package "ndk;$ndk" "$NDK_HOME/source.properties"
grep -Fx "Pkg.Revision = $ndk" "$NDK_HOME/source.properties"

classifier="$PWD/tools/mobile-ci/maven-throttled.py"

retry_gradle() (
  local log delay status
  log=$(mktemp)
  trap 'rm -f "$log"' EXIT
  for delay in 30 60 0; do
    # tee 每轮覆盖判定用的临时文件，CI 控制台保留全部输出。
    if "$@" 2>&1 | tee "$log"; then
      return 0
    else
      status=("${PIPESTATUS[@]}")
    fi
    if (( status[0] == 0 )); then
      return "${status[1]}"
    fi
    if (( delay == 0 || status[0] >= 126 || status[1] != 0 )) || ! python3 "$classifier" < "$log"; then
      return "${status[0]}"
    fi
    echo "::warning::Maven Central HTTP 429，${delay} 秒后重试 $1"
    sleep "$delay"
  done
)

rustup target add aarch64-linux-android
export WRY_ANDROID_LIBRARY=chimera_app_lib
export GRADLE_OPTS="-Dorg.gradle.vfs.watch=false -Dorg.gradle.workers.max=2"
(
  cd app
  retry_gradle pnpm dlx @tauri-apps/cli@2.13.0 android build --debug --target aarch64 --apk
)
test -s app/ui/dist/index.html
test -s app/bridge/dist/_chimera/bridge.js
bash tools/mobile-android/reader/check-apk.sh ordinary
(
  cd app/src-tauri/gen/android
  apk=app/build/outputs/apk/universal/debug/app-universal-debug.apk
  unzip -Z1 "$apk" | grep -Fx 'lib/arm64-v8a/libchimera_app_lib.so'
  retry_gradle ./gradlew --no-watch-fs :app:testArm64DebugUnitTest
)
python3 tools/mobile-ci/check-tests.py jvm \
  app/src-tauri/gen/android/app/build/test-results/testArm64DebugUnitTest/TEST-*.xml
# 同时检查显式分发配置，保留调试清单并编译 release 原生阅读端口。
(
  cd app/src-tauri/gen/android
  retry_gradle ./gradlew --no-watch-fs -PchimeraDistribution=true \
    :app:processArm64ReleaseMainManifest :app:processArm64DebugMainManifest :app:compileArm64ReleaseKotlin
)
merged=app/src-tauri/gen/android/app/build/intermediates/merged_manifest
python3 tools/mobile-android/reader/check-manifest.py ordinary \
  "$merged/arm64Debug/processArm64DebugMainManifest/AndroidManifest.xml"
python3 tools/mobile-android/reader/check-manifest.py distribution \
  "$merged/arm64Release/processArm64ReleaseMainManifest/AndroidManifest.xml"
# 回环验收仍用完整包和普通网络权限，检查真实 DEX 及 ARM64 库中的探针。
(
  cd app
  retry_gradle pnpm dlx @tauri-apps/cli@2.13.0 android build --debug --target aarch64 --apk \
    --features reader-network-smoke
)
bash tools/mobile-android/reader/check-apk.sh network
