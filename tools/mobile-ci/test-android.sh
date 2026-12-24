#!/usr/bin/env bash
# 在临时目录运行真实入口和 JUnit 校验，其余命令一律用替身。
set -euo pipefail
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
mkdir -p "$root/tools/mobile-ci"
cp "$(dirname "$0")"/{android.sh,check-tests.py,maven-throttled.py,test-manifest.py} "$root/tools/mobile-ci/"
cp "$(dirname "$0")"/fixtures/{build,test}.txt "$root/"
mkdir -p "$root/tools/mobile-android/reader"
cp "$(dirname "$0")"/../mobile-android/reader/check-manifest.py "$root/tools/mobile-android/reader/"
cd "$root"
export JAVA_HOME_21_X64="$root/java" ANDROID_HOME="$root/sdk" TRACE="$root/trace"
bin=$JAVA_HOME_21_X64/bin
android=app/src-tauri/gen/android
python3 tools/mobile-ci/test-manifest.py "$android/app/build/intermediates/merged_manifest"
reports=$android/app/build/test-results/testArm64DebugUnitTest
mkdir -p "$bin" "$reports" tools/mobile-android/reader app/ui/dist app/bridge/dist/_chimera
for file in sdk/platforms/android-{36,37.0}/android.jar sdk/build-tools/{36,37}.0.0/aapt2 \
    sdk/ndk/28.2.13676358/source.properties app/ui/dist/index.html app/bridge/dist/_chimera/bridge.js; do
  mkdir -p "$(dirname "$file")"
  echo 'Pkg.Revision = 28.2.13676358' > "$file"
done
for suite in AndroidBookFilesTest AndroidFileHostTest ReaderLayerTest ReaderMemoryTest; do
  echo "<testsuite name='$suite'><testcase name='ok'/></testsuite>" > "$reports/TEST-$suite.xml"
done
for cmd in java apkanalyzer rustup; do
  printf '#!/bin/bash\nexit 0\n' > "$bin/$cmd"
done
cat > "$bin/sdkmanager" <<'EOF'
#!/bin/bash
echo license >> "$TRACE"
echo "License not accepted" >&2
exit 1
EOF
cat > tools/mobile-android/reader/check-apk.sh <<'EOF'
case "$1" in
  ordinary) echo apk >> "$TRACE" ;;
  network) echo probe-apk >> "$TRACE"; [[ $STEP != probe-apk ]] || exit 42 ;;
  *) exit 1 ;;
esac
EOF
cat > "$bin/unzip" <<'EOF'
#!/bin/bash
echo lib/arm64-v8a/libchimera_app_lib.so
EOF
cat > "$bin/sleep" <<'EOF'
#!/bin/bash
echo "sleep $1" >> "$TRACE"
EOF
cat > "$bin/pnpm" <<'EOF'
#!/bin/bash
set -eu
if [[ ${0##*/} == pnpm ]]; then
  if [[ $* == 'dlx @tauri-apps/cli@2.13.0 android build --debug --target aarch64 --apk --features reader-network-smoke' ]]; then
    echo probe >> "$TRACE"
    [[ $STEP != probe ]] || exit 42
    exit 0
  fi
  [[ $* == 'dlx @tauri-apps/cli@2.13.0 android build --debug --target aarch64 --apk' ]]
  step=build
  url=org/jetbrains/kotlin/kotlin-bom/2.4.21/kotlin-bom-2.4.21.pom
  context="A problem occurred configuring project ':buildSrc'."
  config=classpath
  cause="Could not resolve org.jetbrains.kotlin:kotlin-bom:2.4.21."
elif [[ $* == '--no-watch-fs -PchimeraDistribution=true :app:processArm64ReleaseMainManifest :app:processArm64DebugMainManifest :app:compileArm64ReleaseKotlin' ]]; then
  echo distribution >> "$TRACE"
  [[ $STEP != distribution ]] || exit 42
  exit 0
else
  [[ $* == '--no-watch-fs :app:testArm64DebugUnitTest' ]]
  step=test
  url=org/robolectric/nativeruntime-dist-compat/1.0.18/nativeruntime-dist-compat-1.0.18.jar
  context="Execution failed for task ':app:testArm64DebugUnitTest'."
  config=:app:arm64DebugUnitTestRuntimeClasspath
  cause="Could not download ${url##*/} (org.robolectric:nativeruntime-dist-compat:1.0.18)"
fi
echo "$step" >> "$TRACE"
[[ $step == "$STEP" ]] || exit 0
attempt=$(grep -c "^$step$" "$TRACE")
echo "attempt $attempt"
[[ $MODE == *recover && $attempt == 2 ]] && exit 0
exec >&2
if [[ $MODE == real-* ]]; then
  case "$MODE" in
    real-kotlin-recover) echo 'e: file:///src/Reader.kt:41:8 Unresolved reference: view' ;;
    real-junit-recover) echo 'ReaderTest > reload FAILED'; echo '    java.lang.AssertionError at ReaderTest.kt:12' ;;
    real-count-recover) echo '3 tests completed, 1 failed' ;;
  esac
  cat "${TRACE%/*}/$step.txt"
  if [[ $MODE == real-javac-recover ]]; then
    printf '\033[31mView.java:12: error: cannot find symbol\033[0m\n'
  fi
  if [[ $MODE == real-*-recover ]]; then exit 42; fi
  exit $((8 + attempt))
fi
echo '* What went wrong:'
echo "$context"
if [[ $MODE == assertion || ($MODE == changed && $attempt == 2) ]]; then
  echo '> There were failing tests.'
  exit 42
fi
echo "> Could not resolve all files for configuration '$config'."
echo "   > $cause"
host=repo.maven.apache.org
code=429
method=GET
case "$MODE" in
  mixed) echo 'Unrelated HTTP 429'; code=403 ;;
  host) host=repo.maven.apache.org.example.org ;;
  upload) method=PUT ;;
esac
echo "      > Could not get resource 'https://$host/maven2/$url'."
echo "         > Could not $method 'https://$host/maven2/$url'. Received status code $code from server: Too Many Requests"
[[ $MODE != compile ]] || echo '> Compilation error. See log for more details'
echo '* Try:'
case "$MODE" in
  signal) kill -TERM "$$" ;;
  tool) exit 127 ;;
  multiple) echo '* What went wrong:'; echo 'Another task failed.' ;;
esac
exit $((8 + attempt))
EOF
chmod +x "$bin"/*
cp "$bin/pnpm" "$android/gradlew"

count=0
check() {
  export STEP=$1 MODE=$2
  local status=0
  : > "$TRACE"
  bash tools/mobile-ci/android.sh > log 2>&1 || status=$?
  if [[ $status != "$3" || $(tr '\n' ' ' < "$TRACE") != "$4 " ]]; then
    cat log "$TRACE" >&2
    echo "$STEP $MODE: exit $status (expected $3), expected $4" >&2
    exit 1
  fi
  count=$((count + 1))
}
check build real-recover 0 'build sleep 30 build apk test distribution probe probe-apk'
grep -Fq 'kotlin-gradle-plugins-bom-2.4.21.pom' log
grep -Fq 'JVM 通过 4 项' log
check test real-recover 0 'build apk test sleep 30 test distribution probe probe-apk'
grep -Fq 'nativeruntime-dist-compat-1.0.18.jar' log
grep -Fq 'JVM 通过 4 项' log
check distribution compile 42 'build apk test distribution'
check probe compile 42 'build apk test distribution probe'
check probe-apk compile 42 'build apk test distribution probe probe-apk'
check build real-persistent 11 'build sleep 30 build sleep 60 build'
check test real-persistent 11 'build apk test sleep 30 test sleep 60 test'
echo '实际日志重放：首次限流后成功 2/2，持续限流后返回 11 共 2/2'

# 混合失败的第二次调用会成功。必须保留第一次的 42，不能靠重试把结果变绿。
for mode in kotlin junit count javac; do
  check build "real-$mode-recover" 42 build
  check test "real-$mode-recover" 42 'build apk test'
done

# 每次只改临时副本。拒绝借用相邻请求、不同层级或不同失败段的状态码。
mv test.txt original.txt
reject_test() {
  awk "$1 { print }" original.txt > test.txt
  check test real-reject 9 'build apk test'
}
reject_test '/Could not GET/ { sub(/repo.maven.apache.org/, "repo1.maven.org") }'
reject_test '/Could not GET/ { print; sub(/repo.maven.apache.org/, "repo1.maven.org") }'
reject_test '/Received status/ { sub(/429 from server: Too Many Requests/, "403 from server: Forbidden") }'
reject_test '/Received status/ { print "               > Received status code 403 from server: Forbidden" }'
reject_test '/Received status/ { print "" }'
reject_test '/Received status/ { sub(/^   /, "") }'
reject_test '/Received status/ { print "* Try:"; print "* What went wrong:" }'
reject_test '/Failed to transform/ { sub(/nativeruntime-dist-compat-1.0.18.jar/, "other.jar") }'
reject_test '/Could not download/ { print "      > Execution failed for JetifyTransform" }'
reject_test '/^\* Try:/ { print "> There were failing tests." }'
# Kotlin 同段有三个 GET。即便另外两个返回 429，混入一个 403 也必须失败。
awk '/Received status/ && !seen++ { sub(/429 from server: Too Many Requests/, "403 from server: Forbidden") }
     { print }' build.txt > mixed.txt
mv mixed.txt build.txt
check build real-reject 9 build

check build recover 0 'build sleep 30 build apk test distribution probe probe-apk'
grep -Fq 'kotlin-bom-2.4.21.pom' log
grep -Fq 'attempt 2' log
grep -Fq 'JVM 通过 4 项' log
check test recover 0 'build apk test sleep 30 test distribution probe probe-apk'
grep -Fq 'nativeruntime-dist-compat-1.0.18.jar' log
grep -Fq 'JVM 通过 4 项' log
check test persistent 11 'build apk test sleep 30 test sleep 60 test'
check test changed 42 'build apk test sleep 30 test'
check test assertion 42 'build apk test'
check build mixed 9 build
check build host 9 build
check test upload 9 'build apk test'
check build compile 9 build
check build multiple 9 build
check build signal 143 build
check test tool 127 'build apk test'
rm "$reports/TEST-ReaderLayerTest.xml"
check test recover 1 'build apk test sleep 30 test'
grep -Fq '缺少通过记录' log
printf '#!/bin/bash\ncat\nexit 23\n' > "$bin/tee"
chmod +x "$bin/tee"
check test log-failure 23 build
check build log-failure 9 build
rm sdk/platforms/android-36/android.jar
check build license 1 license
grep -Fq 'License not accepted' log
echo "Android CI 离线测试通过 $count 项"
