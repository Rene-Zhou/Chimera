# 移动端性能基线

按 [PRD §8 和 §6.3](../../docs/PRD.md) 汇总单次测试会话。使用 Python 3.10+ 标准库。脚本可以单独读取主进程 RSS、导入系统启动回执、汇总应用计时。它不会启动或停止应用、清理数据、读书库、抓取设备日志或向应用发送命令。

调试构建可导出首次建索引和宿主查询耗时。冷启动到可读和含 IPC 的端到端查询仍需测试驱动采集，缺少样本时保留未测状态。模拟器结果用于回归，A 层结果不能用于判定基准书达标。

## 先在本机验证

在仓库根目录运行。测试用合成回执和命令替身，以下命令均不访问设备。

```sh
python3 -B -m unittest discover -s tools/mobile-perf -v
python3 -B tools/mobile-perf/mobile_perf.py ios
python3 -B tools/mobile-perf/mobile_perf.py android
```

后两条应各输出四项 `unmeasured` 并退出 2。下例仅演示合成输入，搜索样本不足、内存缺失，也应退出 2。

```sh
python3 -B tools/mobile-perf/mobile_perf.py android --timings - <<'EOF'
CHIMERA_PERF cold_readable 2500000
CHIMERA_PERF first_index 30000000
CHIMERA_PERF indexed_search 120000
EOF
```

## 采集一次会话

为每个平台使用独立的测试模拟器、调试应用、空状态目录和空索引缓存。先用 [阶段三走查](../desktop-walkthrough/README.md) 同款 A 层样本 [p3-search.chm](../../fixtures/chm-built/chmcmd/p3-search.chm) 验证流程，可复用其中的单字、二字和拉丁词查询。正式测量时单独建立基准书会话，加 `--workload benchmark`。默认 `fixture`。该参数是驱动声明，脚本不读取文件验证书籍身份。

1. 由平台测试驱动绑定应用、目标书和目标页面，确认进程未运行。一次冷启动直接打开该页。记录可核验的启动请求、首次可读绘制和空缓存首次构建的起止事件。若只能到书库首页，就让可读时间保持未测。
2. 确认索引已成功发布。对同一本书串行执行至少 20 次本书查询，使用固定查询序列和相同选项。不要混入建索引、预热、跨书查询或盲测数据。失败的请求也必须计入。
3. 返回同一正文页，待索引、搜索和页面切换结束，确认正文持续可读。把本次会话的主进程 PID 和设备标识传给下列命令。采样期间保持前台静止。仅有 PID 不足以证明正在阅读，由驱动确认这一步。
4. 每个平台、应用版本、构建配置、设备和工作负载分别留存聚合报告。一个输入只对应一次会话，不拼接其他轮次。驱动仅传白名单计时行，禁止转存原始设备日志、书名、文件路径、查询、题目、结果、正文或截图。

### iOS Simulator

在装有 Xcode 的 macOS 上，将 `IOS_UDID` 和 `IOS_PID` 设为测试模拟器 UDID 和应用在宿主机上的 PID。应用标识默认 `io.github.rene.chimera.debug`，有差异时用 `--app` 指定。以下命令可独立采集阅读内存。

```sh
python3 -B tools/mobile-perf/mobile_perf.py ios \
  --device "${IOS_UDID:?}" --reading-pid "${IOS_PID:?}"
```

使用 `xcrun simctl get_app_container` 取得模拟器中该应用的包目录，再用宿主 `ps` 逐次核对可执行文件目录、取 RSS。若路径不可见或不匹配，返回未测。

五次 RSS 采样全部成功后，脚本额外运行一次 `vmmap -summary <PID>`。模拟器宿主 RSS 包含只读系统框架等共享映射，可结合以下可选诊断值判断进程自身的内存负担。两个值均按二进制单位换算为十进制 MB，例如 `77.9M` 约为 81.68 MB。

- `diagnostics.physical_footprint_mb` 是执行 `vmmap` 时的 Physical footprint。
- `diagnostics.physical_footprint_peak_mb` 是进程启动以来的峰值，可能出现在阅读采样窗口之前。

脚本仅输出能解析的数值，不保存原始摘要。命令不可用、权限不足、超过 5 秒或两项均无法解析时省略 `diagnostics`。诊断结果不参与 `main_rss` 的 300 MB 判定，也不影响 `input_error` 和退出码。

可选的 `--launch` 输入是驱动在 C 语言环境下用 `/usr/bin/time -p` 包裹一次成功的 `simctl launch` 所得的单次回执，仅含应用标识和 PID 行及 real、user、sys 三行。若同时采内存，PID 必须一致。`simctl_wall` 是宿主命令开始至回执返回的 real 耗时，包含工具开销，无法证明冷启动或首帧。

### Android AVD

将 `ANDROID_SERIAL` 设为 AVD 序列号（如 `emulator-5554`），`ANDROID_PID` 设为本次主进程 PID。确保 `adb` 在 PATH 中。可用 `--app` 指定实际调试包名。

```sh
python3 -B tools/mobile-perf/mobile_perf.py android \
  --device "${ANDROID_SERIAL:?}" --reading-pid "${ANDROID_PID:?}"
```

通过指定序列号的 `adb shell ps -p PID -o PID,RSS,NAME` 获取单个进程的 RSS，核对 PID 和完整主进程名。命令不支持、进程消失或名称被截断均为未测。

可选的 `--launch` 输入取自单次成功的 `am start -W` 启动回执，仅传 Status、LaunchState、Activity、TotalTime、WaitTime 和 Complete 行。要求状态 ok、启动类型 COLD、Activity 属于指定包。系统未提供 LaunchState 时省略此输入。`am_total_time` 使用 TotalTime 毫秒，不用 WaitTime，也不能证明书页可读。

### 合并同次会话的输入

在上述内存命令末尾追加 `--launch "$RECEIPT" --timings "$TIMINGS"` 即可。两个参数都可单独省略，也可将其中一个设为 `-` 通过标准输入传递。只导入系统回执的命令如下。

```sh
python3 -B tools/mobile-perf/mobile_perf.py ios --launch - < "${IOS_RECEIPT:?}"
python3 -B tools/mobile-perf/mobile_perf.py android --launch - < "${ANDROID_RECEIPT:?}"
```

系统启动诊断值只在 `system_launch` 下以 `observed` 呈现。两平台的起止点不同，不能相互换算或替代下表第一项。

## 宿主调试计时

仅在启用 Rust `debug_assertions` 的调试应用进程中显式设置环境变量 `CHIMERA_PERF_LOG=1` 时启用。宿主按下述格式写入标准错误，只输出白名单标签和微秒数或 `failed`。发行构建不编译计时代码，无新增 IPC。

- `first_index` 从 `index_for` 二次查缓存仍未命中开始，到构建发布返回为止。命中缓存不输出。测试驱动须确认目标书和空缓存条件。
- `indexed_search` 从宿主接受本书查询开始，到构造完查询报告为止，包含排队、索引打开和结果处理。仅计首次查缓存即命中的单书查询。等待建索引、触发构建和跨书查询均排除。已开始计量的操作失败或取消时记为 `failed`。

宿主的 `indexed_search` 不含客户端 IPC 往返和状态轮询，仅用于定位耗时。它与端到端测量使用相同标签，脚本无法辨别来源。请单独汇总并标明来源，正式判定只传下表定义的端到端查询样本，禁止混用或重复计数。

## 应用计时与判定

每行严格为 `CHIMERA_PERF <标签> <正整数微秒或 failed>`，数值为 1 至 15 位 ASCII 数字，无前导零。目标绑定和起止配对由同一测试会话的驱动完成。使用同一单调钟或已可靠校准到同一时间轴的事件，禁止直接相减不同钟源。不能确认起点、终点或目标时不填数值。超时、取消、错误、缺失预期回执都要给对应标签记一行 `failed`。

| 标签 | 计时或采样边界 | 本工具的最少样本与统计量 | 目标 |
| --- | --- | --- | --- |
| `cold_readable` | 已验证的进程冷启动请求到目标正文首次真实可读绘制。当前活动 ContentFrame 已收到目标页 ready、主题确认和位置消息，已可见且驱动确认绘制。排除外壳就绪、超时兜底、仅进程出现和仅收到 ready | 1，最大值 | < 3000 ms |
| `first_index` | 移动应用空缓存首次建索引，宿主 index_for 二次查缓存仍未命中后进入 build，至索引成功发布并返回。缓存复用、仅进度完成不计 | 1，最大值 | ≤ 30000 ms |
| `indexed_search` | 已确认索引可用，本书 search_start 调用前至同一任务首次收到成功完成的 search_status，含 IPC 和轮询。排除输入防抖和结果后续绘制 | 20，按 [search-eval](../search-eval/src/main.rs) 升序取第 ceil(0.95 × n) 项，从 1 起算 | < 300 ms |
| `main_rss` | 阅读稳定时由脚本直接采集主进程 RSS，不接受应用传入 | 5 次，每次间隔 1 秒，取最大值 | < 300 MB |

RSS 读取单位为 KiB，乘 1024 后除以 1,000,000 得十进制 MB。两端都包含主进程内的驻留共享页，均不合计独立的 WebKit、WebView 渲染、网络和 GPU 进程。iOS 为模拟器宿主进程，Android 为虚拟机内应用进程。该值只描述主进程采样窗口，不能推断整套应用的总占用、全程峰值或两平台等价开销。

标准输出只有 JSON 汇总。每项含有效样本数 `n`、失败数 `failed`、最低样本数、统计量、单位、阈值和判定。样本不足或有失败时该项为 `unmeasured` 且值为 null。计时格式错误使整批应用计时作废，文件不可读或指定的系统回执无效也会设置 `input_error`。退出码 1 表示至少一个完整指标超限，优先于缺测。2 表示有未测项或输入错误。0 表示当前工作负载四项采样均达到表中目标。后台构建是否阻塞阅读仍需另做交互验证。
