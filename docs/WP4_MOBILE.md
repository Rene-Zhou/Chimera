# WP4.0 移动宿主基线

> **状态更新（2026-12-19）**：本文件记录 WP4.0 的基础宿主架构。独立原生阅读视图、Android SAF `RandomAccess` 与 iOS/Android 端口均已实现，详见 [WP4_READER.md](WP4_READER.md) 与 [DEV_PLAN.md](DEV_PLAN.md)。移动端主窗口永久保持 `CONTENT_ENABLED = false`（主窗口 `chm://` 返回 501），书页仅通过独立原生阅读视图加载。

iOS/iPadOS 17+ 和 Android API 29+ 共用 [Rust 宿主](../app/src-tauri/src/lib.rs)，沿用[现有安全边界](../app/src-tauri/SECURITY.md)和 [IPC 契约](../app/ipc/commands.ts)。

## 原生工程接入

[Cargo 包](../app/src-tauri/Cargo.toml)名为 `chimera-app`。库名为 `chimera_app_lib`，同时生成 `staticlib`、`cdylib` 和 `rlib`。移动端由 `#[tauri::mobile_entry_point]` 生成平台入口，经 `mobile_main()` 启动同一个 `run()`。桌面二进制仍从 [main.rs](../app/src-tauri/src/main.rs) 调用该库，保留单实例、深链接、窗口状态和桌面冒烟。

| 平台 | Tauri CLI 2.13.0 模板与产物 | 平台配置 |
|---|---|---|
| iOS | `chimera-app_iOS` 的 `main.mm` 调用 `ffi::start_app()`。`ios xcode-script` 将 `libchimera_app_lib.a` 交给 Xcode，模板链接 `Externals/<arch>/<CONFIGURATION>/libapp.a` | `tauri.ios.conf.json` 设置 `bundle.iOS.minimumSystemVersion` 为 `"17.0"`。设备用 `aarch64-apple-ios`，Apple Silicon 模拟器用 `aarch64-apple-ios-sim` |
| Android | `android android-studio-script` 构建 Rust 库并生成 Kotlin 胶水。`Rust.kt` 通过 `System.loadLibrary("chimera_app_lib")` 加载 `libchimera_app_lib.so` | `tauri.android.conf.json` 设置 `bundle.android.minSdkVersion` 为 29。模板使用 SDK 37，arm64 验证使用 NDK r28c 和 `aarch64-linux-android29-clang` |

调试标识为 `io.github.rene.chimera.debug`，不声明 CHM 关联。Android 的 Kotlin 包名和 JNI 符号由同一标识生成。更改标识时须同步生成原生代码。CLI 通过 `pnpm dlx` 初始化时，模板中回调 CLI 的脚本可能省略版本号，平台工程应保持两处调用与初始化版本一致。不要提交生成的本机路径。

验证前在仓库根目录执行 `pnpm install --frozen-lockfile` 和 `pnpm build`。在各自的平台环境中用 Rust 1.98.1 执行 `cargo build --locked -p chimera-app --lib --target <目标>`，保留默认的 `custom-protocol` 和正常前端资源。Android 交叉编译还需为目标指定 NDK 的 C/C++ 编译器、归档器和链接器。平台工程由 Tauri 脚本传入项目路径和代码生成目录，包含 dialog 和 opener 插件。库构建、原生打包和设备运行分别验收。

## 窗口、生命周期与持久化

- 保留一个标签为 `main` 的本地主窗口，配置为 `create: false`。宿主在 `setup` 中先登记状态和导航规则，再创建 WebView。移动端移除桌面的 640×480 最小尺寸，实际边界由系统决定。主界面源在 iOS 为 `tauri://localhost`，Android 为 `http://tauri.localhost`。
- 移动端跳过桌面命令行、工作目录与聚焦操作。应用挂起和恢复不清空会话。主文档重新加载或主窗口销毁时，宿主撤销旧会话，取消关联检索并清理外链请求。退出时最多等一秒，限于已提交给宿主的会话写入。系统可能直接回收进程，前端应在状态变化时通过已有接口保存快照，重建后从持久化状态恢复。
- 每次启动用 Tauri 的 `app_data_dir()/store.sqlite` 和 `app_cache_dir()/indexes/<BookId>`。前者保存书库与阅读状态，后者只放可重建的索引。移动端忽略桌面的 `CHIMERA_STATE_DIR` 和 `CHIMERA_CACHE_DIR`，不读取 macOS v1 目录。原生层重新解析当前沙盒根目录，不把上次启动的容器根路径当作稳定标识。

## 文件交接

系统打开事件从 `RunEvent::Opened` 接入，主动选择从 `pick_book` 接入。平台工作包负责把授权的文件交给宿主，沿用 [OpenRequests](../app/src-tauri/src/open_requests.rs) 和 `take_open_requests`，不把原生授权信息交给 WebView。书籍身份仍由文件内容计算，重定位和恢复保留 `expectedBook` 校验。

- **iOS Copy 导入**。在系统授权有效期内完成复制，将普通 CHM 文件保存在应用沙盒的持久目录。复制成功后才交付沙盒内路径，失败或取消不登记半成品。外部 URL 和临时收件目录不作为书库的长期来源。
- **Android 只读句柄提案**。由原生层保管 SAF 的 `content://` 授权，用 UUID 标识文件句柄。宿主通过原生层取得只读描述符，在有效期内按偏移读取，使用完毕释放。不可随机读取时可复制到应用沙盒。UUID 不替代 `BookId`，描述符不持久化，重启后需重新取得可读来源。当前按路径打开文件的 Rust 接口不能直接消费 SAF URI，该提案尚未引入新的 IPC 或路径格式。
