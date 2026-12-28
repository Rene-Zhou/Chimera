# Chimera v2 桌面打包与发布

## G2 发布清单

截至 2026-12-14，打包配置、工作流和 Cask 模板已就位，beta 尚未发布。下表列出目标产物和待验证的系统基线。发布前还需完成以下事项。

- [ ] 首要用户日常使用一周，确认 [F1–F12 和 C1–C10](PRD.md) 验收结果。
- [ ] 确认最低系统版本、WebView2 引导方式、Apple 签名与公证、Windows 签名及 beta 渠道，按决定配置凭证并批准三平台打包演练。
- [ ] 在 macOS、Windows、Linux 真机安装并启动演练包，验证文件关联、基准书和深链接。另测 Windows 覆盖安装、Linux 各包格式、macOS 从 v1 Cask 覆盖升级。
- [ ] 核对候选版本的校验和与签名状态，验收 Release 草稿后公开，再核对对应的 Homebrew 渠道。

## 安装包

| 平台 | 产物 | 验收基线 |
|---|---|---|
| macOS | `Chimera.dmg`，CI 构建 arm64 / x86_64 通用包 | macOS 14 Sonoma。沿用 v1 的 bundle ID `io.github.rene.chimera` 和 CHM 类型标识 `io.github.rene.chimera.chm`，注册 `chimera://` |
| Windows | x64 NSIS `.exe` 与 WiX `.msi` | Windows 10 1809+、Windows 11。MSI 使用数字三段版本，同一版本的 beta 与正式版均须实测覆盖安装 |
| Linux | x86_64 AppImage、deb、rpm | Ubuntu 22.04 构建，验收 Ubuntu 22.04+ / Fedora 39+。deb 依赖 `libwebkit2gtk-4.1-0`，rpm 依赖 `webkit2gtk4.1` 和 `gtk3`，AppImage 随包携带 WebKitGTK 4.1 |

Windows 默认选 `downloadBootstrapper`。系统已有 WebView2 时可直接安装，缺少才在安装期间联网获取微软引导程序和运行时。`embedBootstrapper` 把小型引导程序放进安装包，缺少运行时时仍需联网。`offlineInstaller` 可以在没有 WebView2 的断网机器上安装，代价是每个安装器增加约 127 MB。建议 G2 先验证默认方案，若需要支持无网环境的首次安装，再提供单独的离线安装器。以上选项仅涉及安装，Chimera 运行时默认离线。[Tauri Windows 安装器](https://v2.tauri.app/distribute/windows-installer/)

Linux 应分别实测包管理器安装、AppImage 启动及 `.chm` 文件打开。deb 的预发布版本采用 Tauri 生成的 SemVer 字符串，Debian 可能把 `2.0.0-beta.1` 排在 `2.0.0` 之后。从 beta deb 切换到同一数字版本的正式版时，可以卸载 beta 软件包再安装正式版，保留用户数据目录。[Tauri AppImage](https://v2.tauri.app/distribute/appimage/)

桌面 updater 保持关闭。当前无 updater 插件、更新端点或自动检查。后续接入时，设置中保存默认关闭的选项，由用户开启后才请求更新端点，并验证产物签名。Homebrew 用户通过 Homebrew 更新。

## GitHub Actions

通过资格检查后，`v2.*` tag push 进入 [Release v2](../.github/workflows/release-v2.yml)。支持 `v2.X.Y` 和 `v2.X.Y-{alpha,beta,rc}.N`。前端 lint、类型检查和测试通过后，矩阵在每台 runner 先跑 Rust workspace 测试，再打包。每个安装包附一个 `.sha256` 文件，可在同一目录用 `shasum -a 256 -c *.sha256` 校验。所有产物齐备后，工作流创建带签名状态的 GitHub Release 草稿，预发布版本同时标记 prerelease。维护者验收后再公开草稿。v1 工作流仍处理原有版本 tag，从其 `v*` 匹配中排除 `v2.*`。

### 只构建演练

当默认分支包含该工作流后，打开 GitHub **Actions → Release v2 → Run workflow**，选择包含待验收代码的分支，输入版本号，例如 `2.0.0-beta.1`。也可以执行：

```sh
gh workflow run release-v2.yml --ref "${RELEASE_REF:?请先设置待验收分支}" -f version=2.0.0-beta.1
```

演练只生成三个 `installers-*` Actions artifacts，使用无发布凭证的签名分支。下载后分别在 Sonoma、Windows 10 1809/11、Ubuntu 22.04 及 Fedora 上安装并启动。Windows 验收需覆盖有、无 WebView2 的环境以及 MSI 从 beta 覆盖到正式版的路径。Linux 验收需检查 deb/rpm 的运行时依赖及文件关联。

### 签名及发布 secrets

下表是工作流读取的仓库 Actions secrets。首要用户按 G2 决策配置所需的组。

| 用途 | Secrets | 配置方式 |
|---|---|---|
| macOS Developer ID | `APPLE_CERTIFICATE`、`APPLE_CERTIFICATE_PASSWORD` | Developer ID Application 的 PKCS#12 导出文件以 Base64 表示，另配导出密码 |
| macOS 公证 | `APPLE_API_ISSUER`、`APPLE_API_KEY`、`APPLE_API_KEY_P8_BASE64` | App Store Connect 团队密钥的 Issuer ID、Key ID 和 Base64 格式的 `.p8`，与 Developer ID 同时配置 |
| Windows Authenticode，G2 待选 | `WINDOWS_CERTIFICATE`、`WINDOWS_CERTIFICATE_PASSWORD` | 选用可导出私钥的代码签名证书时，配置 Base64 PFX 和密码。CI 将证书导入 runner 用户证书库，以 SHA-256 和 RFC 3161 时间戳签名。选用硬件密钥或云签名时，按选定方案替换 PFX 步骤 |
| Homebrew tap | `TAP_TOKEN` | 授权 `Rene-Zhou/homebrew-tap` 的 Contents 写权限，用于同步 `main`。GitHub Release 草稿使用当前仓库自动提供的 token |

没有 Developer ID 证书时，macOS 应用执行临时签名，DMG 不签名，均不公证。有 Developer ID 且配置公证凭证时，应用与 DMG 均须通过签名和公证票据验证。Windows 缺少 PFX 时生成未签名包。签名组齐全但签名或验证失败时，矩阵失败。Linux 产物不签名。[Tauri macOS 签名](https://v2.tauri.app/distribute/sign/macos/)

### Homebrew 渠道

- 预发布版公开后只同步 [`chimera@beta`](../Casks/chimera@beta.rb)。两条渠道安装的都是 `Chimera.app`，beta 用户先用 `brew uninstall --cask rene-zhou/tap/chimera` 移除稳定包，再用 `brew install --cask rene-zhou/tap/chimera@beta` 安装。
- 正式版公开后用 [v2 稳定模板](../Casks/v2/chimera.rb) 更新 tap 的 `Casks/chimera.rb`。v1 用户执行 `brew update` 和 `brew upgrade --cask chimera` 即可换包。
- 正式切换当天协调两个版本的发布顺序。v1 工作流仍可将 v1 版本同步到稳定 tap，切换后如需继续分发 v1 维护版，应先确定其独立渠道。
- 工作流在 Release 的 `published` 事件中验证公开 DMG 的 SHA256，再填入对应模板并推送 tap。模板里的占位校验和会被替换。默认分支须已包含此工作流；使用 GitHub UI 公开草稿可触发同步。缺少 `TAP_TOKEN` 时仅跳过同步。 [GitHub Release 事件](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#release)
- 升级或切换渠道保留用户数据。两个 v2 Cask 的 `zap` 均包含 v1 和 v2 路径，切换渠道时避免 `--zap`。

## macOS 本机打包和启动

从仓库根目录执行：

```sh
pnpm install --frozen-lockfile
(
  cd app/src-tauri
  CI=true APPLE_SIGNING_IDENTITY=- pnpm dlx @tauri-apps/cli@2.13.0 build \
    --ci --bundles dmg --config tauri.release.conf.json -- --locked
)
plutil -p target/release/bundle/macos/Chimera.app/Contents/Info.plist
ls -lh target/release/bundle/dmg/*.dmg
```

检查 `CFBundleIdentifier=io.github.rene.chimera`、`LSMinimumSystemVersion=14.0`、`CFBundleDocumentTypes` 的 `chm` 及 `CFBundleURLTypes` 的 `chimera`。启动冒烟可直接运行包内二进制，给 `CHIMERA_STATE_DIR` 和 `CHIMERA_CACHE_DIR` 指定临时目录，并传入仓库的 A 层 CHM 样本。避免在常用桌面会话把本地验收包注册为正式文档处理程序。

本机调试包从仓库根目录构建。

```sh
pnpm build:macos:debug
```

默认产物为 `target/debug/bundle/macos/Chimera.app`。设置 `CARGO_TARGET_DIR` 可更换输出根目录。打包时复用本机调试签名，校验签名和标识 `io.github.rene.chimera.debug`，拒绝声明文档类型、UTI 或 URL 协议的调试包。只将本机身份用于开发，正式分发使用上文的 Developer ID 流程。

第一次构建会在 `~/Library/Application Support/Chimera Debug Signing/` 创建该用户专用的签名材料。后续构建，包括其他 worktree 和切换输出目录时，均复用此目录。不要将它随构建缓存清理、提交或分发。材料不完整或证书指纹不符时，构建会停止，需恢复原目录。测试使用 `CHIMERA_DEBUG_SIGNING_DIR` 指向隔离的临时目录。

## macOS 升级验收

- 在同一台 Mac 上用 `pnpm build:macos:debug` 更新。临时签名的身份绑定单次构建，重新编译就可能触发钥匙串授权。首次切换到固定签名后，先前由其他身份保存的条目仍受原授权保护，macOS 可能要求重新授权。应用保留原条目和账号。参见 Apple [代码签名要求](https://developer.apple.com/documentation/technotes/tn3127-inside-code-signing-requirements)和[钥匙串如何识别应用](https://developer.apple.com/library/archive/documentation/Security/Conceptual/CodeSigningGuide/AboutCS/AboutCS.html)。
- 运行 `tools/macos-keychain-test/run.sh --adhoc-only` 复现旧签名行为，再运行 `tools/macos-keychain-test/run.sh` 验证修复。两次都应看到不同的 A、B 构建哈希。前者的 B 命中同一条目但读取被拒，后者的 B 应在无交互时读回完全相同的凭据。
- 首次读写打开书库会升级到数据库版本 010。应用与 CLI 应一起更新，最高支持 009 的旧版无法再打开升级后的库。用测试库检查既有问答服务、模型和 Key 关联原样保留，无需重新录入。
- 升级 Cask 后，v2 在空书库首次启动时直接显示打开文件入口，不探测 v1 目录，设置中没有旧版导入入口。
- 检查已有 v2 书签、阅读位置、目录展开状态和偏好仍可用，包括先前已导入的数据。v1 的 JSON 文件保持原样。
- 正式版使用 `~/Library/Application Support/io.github.rene.chimera/`，调试版使用 `~/Library/Application Support/io.github.rene.chimera.debug/`。
