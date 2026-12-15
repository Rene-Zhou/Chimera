# iPhone 与 iPad 工程

要求完整 Xcode、arm64 的 iOS 与模拟器 Rust 目标、XcodeGen（本机验证 2.49.1）、pnpm 和 Python 3。工程与 Xcode 脚本固定使用 Tauri CLI 2.13.0。依赖下载发生在开发机准备或构建时，应用运行使用嵌入资源。

## 生成与未签名验收

从仓库根目录执行。工作树中的私有语料路径按仓库约定设置，导入测试只读取已入库的 A 层样本。每次选择一个新的空输出目录。

```sh
source ~/.local/share/chimera/dev-env/ios.sh
export CHIMERA_CORPUS_C="$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")/fixtures/corpus-c"
out="$(mktemp -d)"
export CARGO_TARGET_DIR="$out/cargo"
pnpm install --frozen-lockfile
tools/mobile-ios/prepare.sh
(
  set -e
  cd app/src-tauri
  pnpm dlx @tauri-apps/cli@2.13.0 ios build --ci --debug --no-sign --archive-only --target aarch64-sim
  mv gen/apple/build/chimera-app_iOS.xcarchive "$out/sim.xcarchive"
  pnpm dlx @tauri-apps/cli@2.13.0 ios build --ci --debug --no-sign --archive-only --target aarch64
  mv gen/apple/build/chimera-app_iOS.xcarchive "$out/device.xcarchive"
)
python3 tools/mobile-ios/check.py "$out/sim.xcarchive" "$out/device.xcarchive"
cargo test -p chimera-app --lib ios::
```

`prepare.sh` 将仓库的 1024 像素图标铺在同色底上，生成无透明通道的资源和 Xcode 工程。修改 `gen/apple/project.yml` 后重跑脚本。不要运行 `ios init` 覆盖本工程。两个目标共用 `Externals/arm64/debug/libapp.a` 和归档名，须串行构建并在下一次构建前移出归档。Tauri 在构建阶段传给 Xcode 的参数包含本次构建上下文，直接运行 Xcode 的脚本不能代替外层 CLI。

手机与平板共用 iOS 17+ 的单场景应用。Tao 管理场景和 URL 事件，Rust 创建主窗口，`main.mm` 在主窗口可见及场景激活时给 Wry 的根 WebView 加一次安全区布局约束。UIKit 负责旋转和 iPad 分屏后的更新。调试归档不附带证书、描述文件或文档声明。未签名真机归档只验证编译与链接。

## 文件路径与身份

- 现有 `pick_book` 使用系统 UIDocumentPicker 的 `FileAccessMode::Copy`。由 iOS 在用户授权期间交付沙盒副本，无需把有时效的 security-scoped URL 转交给 JS 或跨启动保存。为兼容未注册 CHM 类型的文件提供者，选择器允许浏览任意文件，导入时严格验证。重复发起选择返回忙，取消返回空。插件的 `blocking_pick_file` 对未返回文件的插件错误也返回空。
- 默认的 debug、release 优化构建都沿用调试标识。仅正式分发时从仓库根目录运行 `tools/mobile-ios/prepare.sh --distribution`，并在 Tauri CLI 显式传入 `--config gen/apple/distribution.json`（从 `app/src-tauri` 运行且不带 `--debug`）。分发工程仅给 release 配置合并 `Distribution.plist`，声明 CHM Viewer 和导入类型，要求“文件”提供副本。构建前检查阻止调试标识携带文档声明。切换回调试前重跑 `prepare.sh`。此工作包不申请签名或分发。
- 冷启动与已运行时的系统文件 URL 都由 Tao 交给 `RunEvent::Opened`。复用已有 URL 检查与请求队列，在后台检查当前容器 `tmp`、`Documents/Inbox` 下的普通 CHM，单次上限 4 GiB。只复制原始容器，按现有 `Book::open` 验证并计算内容 ID。暂存目录随失败清除，强退时系统可清理 tmp。成功将整目录原子移入当前应用数据目录 `imports/<BookId>/<首次文件名>`。同内容重用前复核哈希。应用不改动来源，不解压书页，不增加 IPC 或权限。
- 导入只返回路径。登记、重定位、检索仍由共享宿主按原有身份规则处理。移动正文仍禁用。可用“书库 → 添加”测试合成书，退出应用再启动确认库记录；从首页直接打开应提示内容不可用。取消后应能再次选择。
- 数据库存绝对路径。容器迁移后若旧路径失效，使用书库的重新定位选择原书，带 `expectedBook` 登记当前路径；若新容器保留了副本，重选同内容会复用。卸载清空数据不具备恢复保证。当前不在启动时遍历书库。后续自动重定位需涵盖标签恢复、检索和未打开书，按需解析或在后台复核登记版本和身份。
- 选错书、后续登记失败、移出书库时保留已成功导入的副本。现有选择契约没有提交或放弃通知，不能据一次失败删除可能正被引用的文件。后续回收需要在书库生命周期中核查登记版本、活动会话、检索任务和待处理请求。

## 后续独立阅读视图

原生接入点放在 `gen/apple/Sources/chimera-app/`，与当前根 WebView 的布局处理分开。建议在同一根视图下增加专用容器，只挂一个活动 WKWebView，使用独立配置、无 Tauri 消息处理器的固定父页和 sandbox iframe。当前工程没有创建此视图。

- 由可信外壳提供可见阅读矩形，转换为 UIKit 点坐标并裁剪到主视图安全区。弹层、抽屉、键盘或系统对话框覆盖时先隐藏阅读视图并关闭触摸和无障碍命中，避免原生视图压住 Web 层。恢复前核对当前会话和布局版本。
- 在旋转、分屏、后台、内存压力和 WebContent 进程重建时保留语义位置，撤销失效会话。重新激活时只为仍有效的书籍身份恢复一个阅读视图。以上需独立安全评审与设备验收。
