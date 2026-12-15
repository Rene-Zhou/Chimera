#!/bin/bash
# 在仓库根目录检查 Tauri 刚输出的 debug APK，不读取或修改设备。
set -euo pipefail
mode=${1:?reader, chm or ordinary}
apk=app/src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
base=io.github.rene.chimera.debug
id=$(apkanalyzer manifest application-id "$apk")
manifest=$(apkanalyzer manifest print "$apk")
classes=$(apkanalyzer dex packages --defined-only "$apk" | awk '$1 == "C" {print $NF}')
entries=$(unzip -Z1 "$apk")
echo "applicationId=$id"
grep -Fqx "$base.MainActivity" <<< "$classes"
grep -Fq 'android:usesCleartextTraffic="false"' <<< "$manifest"
if grep -Eq 'android.permission.INTERNET|android.intent.action.VIEW' <<< "$manifest"; then
    echo '发现网络权限或文件打开入口' >&2
    exit 1
fi

# 直接检查实际 APK 的 ARM64 库，防止误用上一种构建遗留的库。
python3 - "$apk" "$mode" <<'PYTHON'
from pathlib import Path
import sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as apk:
    lib = apk.read('lib/arm64-v8a/libchimera_app_lib.so')
    samples = ['fixtures/chm-built/chmcmd/anchors.chm', 'tools/mobile-reader-host/fixtures/reader-css/reader-css.chm']
    chm = sys.argv[2] == 'chm'
    for blob in [b'Java_io_github_rene_chimera_debug_reader_ChmNative_register', *(Path(p).read_bytes() for p in samples)]:
        if (blob in lib) != chm:
            sys.exit('Rust JNI 或内嵌样本与验收模式不符')
    if chm:
        bridge = Path('app/bridge/dist/_chimera/bridge.js').read_bytes()
        if not bridge or bridge not in lib:
            sys.exit('Rust 未嵌入同版 bridge')
        for name in samples:
            if apk.read('assets/reader/' + Path(name).name) != Path(name).read_bytes():
                sys.exit('CHM 与 A 层产物不符')
PYTHON
case "$mode" in
    reader|chm)
        grep -Fq "android:name=\"$base.reader.ReaderSmoke\"" <<< "$manifest"
        for name in reader.ReaderSmoke reader.ReaderProbe reader.ReaderChannel composition.ReaderLayer; do
            grep -Fqx "$base.$name" <<< "$classes"
        done
        for name in index.android.html reader.js reader.css; do
            unzip -p "$apk" "assets/reader/$name" | cmp "app/mobile-reader/www/$name" -
        done
        if [[ $mode == reader ]]; then
            [[ $id == "$base.reader" ]]
            grep -Fqx "$base.reader.SampleResources" <<< "$classes"
            if grep -Eq 'ChmNative|ChmResources' <<< "$classes" || grep -Ei '[.]chm$' <<< "$entries"; then exit 1; fi
            unzip -p "$apk" assets/reader/bridge.js | cmp app/bridge/dist/_chimera/bridge.js -
            echo '合成响应包检查通过，父页及 bridge 一致，无 JNI 验收入口或 CHM 样本'
        else
            [[ $id == "$base.readerchm" ]]
            for name in ChmNative ChmResources; do grep -Fqx "$base.reader.$name" <<< "$classes"; done
            if grep -Fq 'SampleResources' <<< "$classes" ||
               grep -Eq '^assets/reader/(bridge.js|trail.css|ridge.svg)$' <<< "$entries"; then exit 1; fi
            [[ $(grep -Eic '[.]chm$' <<< "$entries") == 2 ]]
            echo 'CHM 包检查通过，父页、Rust 内嵌 bridge 与两份固定 CHM 一致，无合成响应类和资源'
        fi
        ;;
    ordinary)
        [[ $id == "$base" ]]
        if grep -Eq 'ReaderSmoke|Chimera Reader' <<< "$manifest" ||
           grep -Eq '\.debug\.(reader\.|composition\.ReaderLayer)' <<< "$classes" ||
           grep -Eq '^assets/reader/|[.]chm$' <<< "$entries"; then
            echo '普通 APK 混入验收入口、类或资源' >&2
            exit 1
        fi
        echo '普通 APK 检查通过，清单无验收入口，DEX 无阅读验收类和布局原型，assets 无验收资源'
        ;;
    *) exit 2 ;;
esac
