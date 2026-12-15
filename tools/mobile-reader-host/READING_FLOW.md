# 在移动调试包中用真实书库阅读 A 层样本

只用于独立标识 `io.github.rene.chimera.debug.readingflow`。主界面、系统选书、书库、位置与会话沿用应用本身。只选择仓库的 [basic-utf8.chm](../../fixtures/chm-built/chmcmd/basic-utf8.chm)，共 11,095 字节，SHA-256 为 `44f1b5a8f61208d14e7529651a1ed474f64e879aefe1785a0bf62087a1510279`。解析前将所选文件与随包样本逐字节核对，仅解析匹配的快照。不要使用个人文件、已有用户应用或共享书库。

按 [开发环境](../../docs/DEV_ENV.md) 准备移动工具链，在仓库根目录执行。两个平台分开构建。

```sh
pnpm install --frozen-lockfile
pnpm build
export CARGO_TARGET_DIR="$PWD/target/reading-flow" CARGO_BUILD_JOBS=2
```

## Android

```sh
(
  . ~/.local/share/chimera/dev-env/android.sh
  export WRY_ANDROID_LIBRARY=chimera_app_lib
  export GRADLE_USER_HOME="$PWD/target/gradle-home"
  export GRADLE_OPTS="-Dorg.gradle.vfs.watch=false -Dorg.gradle.workers.max=2"
  cd app
  ORG_GRADLE_PROJECT_chimeraReadingFlow=true pnpm dlx @tauri-apps/cli@2.13.0 \
    android build --debug --target aarch64 --apk --features mobile-reader-runtime \
    --config '{"build":{"beforeBuildCommand":""}}'
)
```

检查 APK 实际 applicationId 的 `.readingflow` 后缀。JNI 仍使用调试包的命名空间。只在独立测试设备上用系统选择器选取已准备好的上述公开样本，保留原有 SAF 读取授权流程。普通包构建时去掉 Gradle 开关，不能与其他验收模式或分发组合。

## iPad 模拟器

```sh
(
  . ~/.local/share/chimera/dev-env/ios.sh
  tools/mobile-ios/prepare.sh --reading-flow
  cd app/src-tauri
  pnpm dlx @tauri-apps/cli@2.13.0 ios build --ci --debug --no-sign --archive-only \
    --target aarch64-sim --features mobile-reader-runtime --config gen/apple/readingflow.json
)
```

核对归档内的包标识、设备族 2、无文档关联。只有此模拟器配置开启文件共享和原地打开，首次在应用自己的 Documents 中新建样本，不覆盖同名文件。在系统选择器的「我的 iPad」中进入「Chimera ReadingFlow」，选择 `basic-utf8.chm`，仍经 Copy 导入。样本不会自动加入书库。完成后运行 `tools/mobile-ios/prepare.sh` 恢复普通工程，下次构建省略联调配置。

## 阅读与隔离验收

1. 「书库」中添加并选择 Signal Station。手机先看书籍详情再开始阅读，平板在当前标签打开主页。确认正文中可点 Beacon，后退、前进切换页面，显示浮层时正文不能接收输入。
2. 在 Beacon 页关闭标签，重启后从最近书籍打开，核对上次页面。再保留标签重启，核对自动恢复。搜索 `shutter` 并点选结果，核对正文命中位置。
3. 同一目标和 feature 切回普通包，检查实际包标识、授权和资源。普通包的 main 不含四项 reader 权限，不能携带专用阅读资源、预检脚本、样本或 iPad 文件共享开关。四项授权只加到联调包 OUT_DIR 中的本地 main，不允许开发地址、其他窗口、固定父页或书页。

移动主窗口保持内容协议关闭。固定父页在独立离线视图中先用没有资源权限的绑定完成握手并确认移除。本代宿主就绪后，首次成功的 `reader_poll` 保留整批事件，顶层只读标记在应用选择渲染器前设置。预检超过 12 秒只显示书库和重试入口，重试重载主窗口并重新预检。没有主窗口正文 iframe 回退。
