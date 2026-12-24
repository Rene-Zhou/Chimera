#!/bin/bash
# 在仓库根目录检查 Tauri 刚输出的 debug APK，不读取或修改设备。
set -euo pipefail
mode=${1:?reader, chm, runtime, network or ordinary}
apk=app/src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
base=io.github.rene.chimera.debug
id=$(apkanalyzer manifest application-id "$apk")
manifest=$(apkanalyzer manifest print "$apk")
classes=$(apkanalyzer dex packages --defined-only "$apk" | awk '$1 == "C" {print $NF}')
entries=$(unzip -Z1 "$apk")
echo "applicationId=$id"
grep -Fqx "$base.MainActivity" <<< "$classes"
python3 tools/mobile-android/reader/check-manifest.py "$mode" <<< "$manifest"
grep -Fqx "$base.AgentKeys" <<< "$classes"
keys=$(apkanalyzer dex code --class "$base.AgentKeys" "$apk")
grep -Fqx '.method public constructor <init>(Lio/github/rene/chimera/debug/MainActivity;)V' <<< "$keys"
grep -Fqx '.method public final perform(ILjava/lang/String;[B)[B' <<< "$keys"

# 直接检查实际 APK 的 ARM64 库，防止误用上一种构建遗留的库。
python3 - "$apk" "$mode" <<'PYTHON'
from pathlib import Path
import mmap, os, shutil, subprocess, sys, tempfile, zipfile

# 显式列出 test_host::Fixture::package 的全集。任何一份缺失都使普通包排除检查失败。
names = ['anchors', 'basic-utf8', 'cross-book-a', 'cross-book-b', 'path-tolerance']
paths = [Path('fixtures/chm-built/chmcmd') / (name + '.chm') for name in names]
paths.append(Path('tools/mobile-reader-host/fixtures/reader-css/reader-css.chm'))
samples = {p.name: p.read_bytes() for p in paths}
if len(samples) != 6 or any(not b.startswith(b'ITSF') for b in samples.values()):
    sys.exit('固定 A 层样本不完整')
mode = sys.argv[2]
chm = mode in ('chm', 'runtime')
nm, = Path(os.environ['NDK_HOME']).glob('toolchains/llvm/prebuilt/*/bin/llvm-nm')
with zipfile.ZipFile(sys.argv[1]) as apk, tempfile.TemporaryDirectory() as tmp:
    path = Path(tmp) / 'libchimera_app_lib.so'
    with apk.open('lib/arm64-v8a/' + path.name) as src, path.open('wb') as out:
        shutil.copyfileobj(src, out)
    symbols = subprocess.check_output([nm, '-D', '--defined-only', path], text=True)
    exports = {line.split()[-1] for line in symbols.splitlines() if line.strip()}
    old = 'Java_io_github_rene_chimera_debug_reader_ChmNative_register'
    new = 'Java_io_github_rene_chimera_debug_readerport_RuntimeFixture_register'
    if (old in exports) != chm or (new in exports) != (mode == 'runtime'):
        sys.exit('Rust 验收 JNI 导出与验收模式不符')
    if mode in ('ordinary', 'network') and any('ChmNative' in name or 'RuntimeFixture' in name for name in exports):
        sys.exit('普通 APK 混入测试宿主 JNI 导出')
    with path.open('rb') as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as lib:
        network = Path('tools/mobile-reader-host/fixtures/network/network.chm').read_bytes()
        if not network.startswith(b'ITSF') or (lib.find(network) >= 0) != (mode == 'network'):
            sys.exit('回环样本与验收模式不符')
        if (lib.find(b'CHIMERA_NETWORK') >= 0) != (mode == 'network'):
            sys.exit('回环测试入口与验收模式不符')
        for name, blob in samples.items():
            if (lib.find(blob) >= 0) != chm:
                sys.exit('Rust 内嵌样本与验收模式不符 ' + name)
        if chm:
            bridge = Path('app/bridge/dist/_chimera/bridge.js').read_bytes()
            if not bridge or lib.find(bridge) < 0:
                sys.exit('Rust 未嵌入同版 bridge')
    if mode == 'chm':
        for name in ['anchors.chm', 'reader-css.chm']:
            if apk.read('assets/reader/' + name) != samples[name]:
                sys.exit('CHM 与 A 层产物不符')
    count = sum(name.startswith('assets/reader/') for name in apk.namelist())
    if count != {'ordinary': 3, 'network': 3, 'reader': 6, 'chm': 5, 'runtime': 3}[mode]:
        sys.exit('阅读 assets 数量与验收模式不符')
    for name in ['index.android.html', 'reader.js', 'reader.css']:
        if apk.read('assets/reader/' + name) != (Path('app/mobile-reader/www') / name).read_bytes():
            sys.exit('阅读父页资源与源码不符 ' + name)
    print(f'ARM64 内嵌 CHM {6 if chm else 0}/6，旧 JNI {int(old in exports)}，新 JNI {int(new in exports)}，阅读 assets {count}')
PYTHON
if [[ $mode != runtime ]] && { grep -Fq '.readerport.' <<< "$manifest" ||
    grep -Fq '.debug.readerport.' <<< "$classes"; }; then
    echo '混入 Runtime 专用入口' >&2
    exit 1
fi
case "$mode" in
    runtime)
        [[ $id == "$base.readerport" ]]
        grep -Fq "android:name=\"$base.readerport.RuntimeSmoke\"" <<< "$manifest"
        for name in readerport.RuntimeSmoke readerport.RuntimeFixture mobileport.AndroidPort composition.ReaderLayer; do
            grep -Fqx "$base.$name" <<< "$classes"
        done
        if grep -Fq '.debug.reader.' <<< "$classes" || grep -Ei '[.]chm$' <<< "$entries"; then exit 1; fi
        echo 'Runtime 包检查通过，父页三文件一致，DEX 无旧阅读验收，Rust 双 feature 含既有测试宿主'
        ;;
    reader|chm)
        if grep -Fq '.debug.mobileport.' <<< "$classes"; then exit 1; fi
        grep -Fq "android:name=\"$base.reader.ReaderSmoke\"" <<< "$manifest"
        for name in reader.ReaderSmoke reader.ReaderProbe reader.ReaderChannel composition.ReaderLayer; do
            grep -Fqx "$base.$name" <<< "$classes"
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
    ordinary|network)
        [[ $id == "$base" ]]
        for name in mobileport.AndroidPort mobileport.ReadingFlow composition.ReaderLayer; do
            grep -Fqx "$base.$name" <<< "$classes"
        done
        if grep -Eq 'ReaderSmoke|RuntimeSmoke|Chimera Reader' <<< "$manifest" ||
           grep -Eq '\.debug\.reader\.|ReaderSmoke|RuntimeSmoke|ChmNative|RuntimeFixture' <<< "$classes" ||
           grep -Eiq '[.]chm$' <<< "$entries"; then
            echo '普通 APK 混入验收入口、类或资源' >&2
            exit 1
        fi
        echo "$mode APK 检查通过，DEX 含 AgentKeys、原生阅读端口、宿主与布局，父页三文件一致"
        ;;
    *) exit 2 ;;
esac
