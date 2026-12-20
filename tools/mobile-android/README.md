# Chimera Android 原生接入

工程基于 Tauri CLI 2.13.0 的 Android 模板。Gradle Wrapper 使用 9.9.2，AGP 使用 9.5.2。构建需要 JDK 21、Android SDK 37、Build Tools 37、NDK 28.2.13676358 和 Rust 的 `aarch64-linux-android` 目标。最低 API 29。应用图标由同版 CLI 的 `icon` 命令从 `app/src-tauri/icons/icon.png` 生成，保留启动器与自适应前景资源。

## 从仓库根目录构建

```sh
source ~/.local/share/chimera/dev-env/android.sh
pnpm install --frozen-lockfile
cd app
WRY_ANDROID_LIBRARY=chimera_app_lib pnpm dlx @tauri-apps/cli@2.13.0 android build --debug --target aarch64 --apk
cd src-tauri/gen/android
./gradlew --no-watch-fs :app:testArm64DebugUnitTest
```

首次构建由 Tauri 生成插件工程路径、Wry 源码和原生库链接。不要重新运行 `android init` 覆盖原生工程。单元测试在本机 JVM 上用 Robolectric 和 A 层 `basic-utf8.chm` 运行。API 29 和 35 的兼容性用例替换系统调用及 JNI 方法，保留实际的读取路径选择、授权和回滚逻辑。JVM 测试不验证设备上的原生库、真实提供方、系统文件选择器或折叠事件。

默认应用标识和 Kotlin/JNI 命名空间均为 `io.github.rene.chimera.debug`。默认构建不声明文件关联，显式发送的 VIEW 也会被忽略。仅正式发布流程可向 Gradle 传入 `-PchimeraDistribution=true`，仅 release 变体改用 `io.github.rene.chimera` 并合并 `src/distribution/AndroidManifest.xml`。保持 Wry 生成类的命名空间不变。关联限于 `content` 和 `application/vnd.ms-htmlhelp`，未知 MIME 用选择器打开。分发配置可用以下命令仅核对合并清单，不生成签名包。

```sh
./gradlew --no-watch-fs -PchimeraDistribution=true :app:processArm64ReleaseMainManifest :app:processArm64DebugMainManifest
```

## 外部应用请求打开 CHM

冷启动和 `onNewIntent` 都先向 Tauri 交付不含外部数据的 MAIN，再由原生层处理 VIEW。仅分发版 release 接受带临时读授权、明确 CHM MIME 和有效 `content` 地址的请求。历史启动和带实例状态的重建不重新解析启动请求。未确认的对象只保存在内存中的 `BookInbox`，配置重建后可以重新询问，进程重启后不会恢复。已有请求等待确认时忽略新请求，避免替换即将确认的文件。

宿主绑定且窗口恢复前台后显示系统确认框。确认前不访问提供方。取消、返回或过期窗口的回调不会启动复制。用户确认后，私有 JNI 只投递任务，由文件工作线程使用当次临时读授权调用 `AndroidBookFiles.stage`，即使传入持久授权标志也只复制，不申请持久读权限。正在复制或校验时，另一份确认请求返回 `busy`。

Rust 阻塞线程用 `Book::from_source` 解析副本并计算 BookId，成功才将 `android-saf:<UUID>.chm` 作为既有 File 请求交给 `take_open_requests`。失败只交付 Rejected 错误码。待领取句柄与本次 BookId 绑定，重新读取时核对内容。主窗口通过 `open_book` 打开会话，书页仅在独立阅读视图中显示。

非配置重建的 Activity 销毁会撤回本轮未消费的 VIEW 并使迟到结果失效。选择器和 VIEW 共用最多 8 个待处理句柄，复制完成起 120 秒到期。打开队列在入队和取出时独立核对原始期限。即使文件线程忙于另一份复制，过期请求也不会交给主窗口。文件线程恢复后清理副本，队列淘汰或取走后丢失回执也按原期限回收。到期和关闭只按精确句柄撤回，不影响其他请求和已登记来源。进程中断由下次文件服务初始化回收未提交副本。

普通 JVM 测试使用 `ComponentActivity`、真实确认框与合成提供方模拟生命周期。仓库根目录执行 `cargo test -p chimera-app --lib android` 覆盖文件线程、校验、队列和回收。两组测试分别覆盖原生与 Rust，两者之间的 JNI 调用尚需设备验证。

## Kotlin 宿主接口

所有类型均在 `io.github.rene.chimera.debug`。这些方法仅供原生调用。Rust 文件宿主注册私有 JNI 方法，无新增 IPC。系统 UI 相关方法在主线程调用。

- `MainActivity.bindHost(picked: () -> Unit, view: (BookSelection) -> Unit, save: () -> Unit): Unit` 在可信壳就绪时绑定，分别通知选择完成、已确认的外部打开和停止前保存。每次新 Activity 都重新绑定，回调只投递工作。
- `MainActivity.pick(): Boolean` 发起单选。已有请求或未取结果时返回 false。`MainActivity.consumePicked(): BookSelection?` 在 picked 回调中调用一次，null 表示取消或无效结果。
- `MainActivity.setReaderBack(handler: (() -> Unit)?): Unit` 仅在主界面可消费系统返回时传入回调，按 DESIGN §5.3 优先返回引用会话、阅读历史或导航层。退到根层、壳重载或失去绑定时传 null，由系统处理。不要用 WebView 的 goBack 回退书页。

文件操作在宿主文件工作线程串行执行。进程内只创建一个 `AndroidBookFiles(context: Context)`，进程重启重新创建。它只保留 ContentResolver 和私有目录。

Android 11（API 30）起使用公开的 `Os.fcntlInt`。Android 10（API 29）在首次使用时通过 `BookFdNative.register` 注册私有 JNI 方法，独立于宿主绑定。适配器通过 NDK `fcntl` 检查打开模式和切换非阻塞位，同步借用当前描述符，不转移所有权。恢复时重新读取其他标志位。库尚不可用或注册失败时，本次操作按 I/O 失败回滚，后续访问可重试。SAF 验收包与普通包共用只读检查。

1. `stage(selection: BookSelection): String` 生成随机 UUID 句柄并预留来源。只尝试保留选择器授予的读取权。首次选择时遇到临时授权、管道、切片及不适合直接读取的描述符，会流式复制到 noBackupFilesDir 下，单份上限 512 MiB，检查实际长度并同步后原子改名。副本上限不限制可直接定位的来源。
2. `open(handle: String): ParcelFileDescriptor` 重新打开，只交付独占、只读、完整文件描述符。由宿主在出错时关闭，成功交接时只 detach 一次，Rust 接管后使用定位读取并负责最终关闭。持久授权被撤销时要求用户重新选择。每次打开按实际内容哈希验证 BookId 和 expectedBook，句柄不代表内容不变。
3. 校验失败、取消或错书调用 `discard(handle: String): Unit`。它只撤销未确认记录，删除失败时下一次调用会继续清理 `dropping` 记录，保留已登记的 `kept` 记录。启动自动回收未确认记录、中断写入和待回收记录。
4. 校验成功调用 `commit(handle: String): Unit`，然后由宿主登记句柄。宿主须协调两处存储的崩溃恢复，在登记失败或启动对账确认无引用后回收孤立句柄。
5. `forget(handle: String): Unit` 只供宿主在事务确认移出、替换或登记失败后调用。宿主须串行复核活跃标签、搜索、索引、重加等引用。重复选择使用独立句柄，最后一个同源引用才释放本模块持有的授权。仅删除应用自己的副本。文件服务关闭使用 `close(): Unit`。

已登记的 URI 在重开时变为不可定位的流，`open` 会沿用同一复制上限和长度检查。它以只读方式打开本次临时副本，在返回前删除目录项，保留原 URI、持久读取授权和登记记录。每次重开都重新访问提供方。多个读者可以同时持有不同快照，最后一个指向该快照的描述符关闭后，系统回收其空间。进程在删除目录项前中断，下次初始化清理残留的 `.part` 文件。

若提供方声明的长度与实际长度不符，复制会失败。若流没有声明长度，提前结束或错书仍须由宿主按内容哈希判定。拒绝时关闭描述符即可，不能对原登记句柄调用 `forget`。提供方恢复后可以用原句柄再次打开。

首次复制和重开复制遇到管道或套接字时，每次等待首字节、后续字节或流结束最多 **30 秒**。选择器只请求本地文件，取宿主待确认句柄 120 秒有效期的四分之一作为单次停滞预算，给慢提供方留出准备时间，也限制一条停滞流占用整个文件队列的时间。收到字节后重新计时，复制总时长可以超过 30 秒。未知长度读到 EOF，已声明的切片只取指定区间。流中跳过的前缀和实际副本各有 512 MiB 上限。普通文件切片仍由 Android 处理。

文件工作线程直接以非阻塞方式读取，用单调时钟计算 `poll` 的剩余时间。中断和虚假就绪不重置计时。超时沿原失败路径关闭读端、清理临时文件，首次选择回滚本次预留，重开保留原句柄和授权。没有后台复制任务。此时限不覆盖提供方返回描述符之前的调用、普通文件 I/O 或本地写入。JVM 测试用 `PipeOs` 模拟管道和套接字，覆盖写入 7 字节后停滞时同队列的下一本书、连续超时回收、授权归属、慢流、切片和长度检查。

不要将 URI、路径、描述符、平台异常原文或授权交给 WebView。错误由宿主转换为既有错误类别。Rust 已接入 `pick_book` 和随机读取。状态保存与返回分发另行接入。

## 折叠与独立阅读视图

当前 Activity 处理窗口尺寸、方向、密度、屏幕布局和键盘变化，支持分屏。配置变化优先保留现有壳，真正重建时沿用 Wry 的 Activity 标识，只从可信状态恢复书籍及语义位置。禁用 WebView 视图快照，不重放旧书页或会话凭证。

常规 Debug 与 Release 共用 [ReadingFlow](../../app/src-tauri/reading-flow-android/ReadingFlow.kt) 和 [AndroidPort](../../app/src-tauri/mobile-reader-android/AndroidPort.kt)。Rust 按固定的 Kotlin 命名空间连接 Wry 主视图，每代先做隐藏预检。独立系统 WebView 加载随包固定父页，正文放在 sandbox iframe 内，主窗口不加载正文。分屏、折叠或窗口大小变化时，[ReaderLayer](../../app/src-tauri/mobile-reader-android/composition/ReaderLayer.kt) 先隐藏失效布局，重新确认后恢复显示和输入。

宿主启动时向 Application 注册内存压力回调，收到 `TRIM_MEMORY_RUNNING_LOW` 及以上级别时通知当前 Rust 宿主，退役时注销。普通调试包用 `bash tools/mobile-android/reader/check-apk.sh ordinary` 核对阅读类、父页三文件与验收资源隔离。

## 专用模拟器验收

以上 `android build` 直接嵌入已构建的前端，不需要开发服务器。主清单过滤 Tauri 调试库附加的本地网络权限。不要使用依赖开发服务器的 `android dev` 验证离线包。

在专用模拟器上，可从 `app` 目录另建一次性验收包。只在设置以下属性时，Gradle 才将本目录的 smoke 源码、应用入口与单个合成样本加入 debug 变体，并启用选择器回归测试。

```sh
ORG_GRADLE_PROJECT_chimeraSafSmoke=true WRY_ANDROID_LIBRARY=chimera_app_lib \
  pnpm dlx @tauri-apps/cli@2.13.0 android build --debug --target aarch64 --apk
cd src-tauri/gen/android
./gradlew --no-watch-fs -PchimeraSafSmoke=true :app:testArm64DebugUnitTest
```

`MainActivity.bindHost` 只有一组回调，保留给 `AndroidFileHost`。验收入口在每次 Activity 创建后、启动前以专属键 `chimera.saf.smoke` 注册结果接收器，继续通过 `BookSelection.pickerIntent()` 和 `BookSelection.picked()` 请求系统选择并解析授权。JVM 用例检查两路结果分发、取消和缺少读授权后的重试。

点击“Chimera SAF”后，从下载目录按时间选择本轮生成的 `Chimera-basic-utf8.chm`（重名时系统可能添加序号）。取消后可重试。验收要求本次新取得持久读授权，在独立的 `noBackupFilesDir/smoke` 下登记句柄。首次及 Activity 重建后均检查直接读取、只读模式、长度、完整字节和非零偏移定位读取。按本次进程查看 `ChimeraSAF` 日志，第一条 PASS 表示首次选择及提交成功，第二条表示重开比对通过、句柄和授权已释放、样本已清理。清理仅使用本轮 MediaStore 插入返回的 URI。验收后覆盖安装无该属性的常规调试包。
