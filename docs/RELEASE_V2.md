# Chimera v2 桌面打包与发布

## G2 发布清单

截至 2026-12-14，打包配置、工作流和 Cask 模板已就位，beta 尚未发布。下表列出目标产物和待验证的系统基线。发布前还需完成以下事项。

- [ ] 首要用户日常使用一周，确认 [F1–F12 和 C1–C10](PRD.md) 验收结果。
- [ ] 确认最低系统版本、WebView2 引导方式、Apple 签名与公证、Windows 签名及 beta 渠道，按决定配置凭证并批准三平台打包演练。
- [ ] 在 macOS、Windows、Linux 真机安装并启动演练包，验证文件关联、基准书和深链接。另测 Windows 覆盖安装、Linux 各包格式、macOS 从 v1 Cask 升级与重复导入。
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

调试包可在 `app/src-tauri` 用 `pnpm dlx @tauri-apps/cli@2.13.0 build --debug --bundles app --config '{"bundle":{"active":true}}' -- --locked` 构建，检查 `target/debug/bundle/macos/Chimera.app/Contents/Info.plist`。应为 `io.github.rene.chimera.debug`，且没有 `CFBundleDocumentTypes`、`UTImportedTypeDeclarations`、`UTExportedTypeDeclarations` 和 `CFBundleURLTypes`。Tauri CLI 会将清单中的 Tauri 依赖改写为等效的内联表，提交时保留原清单写法。

## v1 数据导入验收

v1 Cask 与 v2 Cask 都安装到应用目录。应用以同一 macOS 用户权限运行，v1 数据保存在 `~/Library/Application Support/Chimera/`，v2 默认写入 `~/Library/Application Support/io.github.rene.chimera/store.sqlite`。正式 DMG 采用 Developer ID 分发时使用 Hardened Runtime，App Sandbox 未开启。主窗口可由用户触发 `import_v1`。省略 `directory` 使用上述 v1 路径，传入绝对路径可指定模拟数据。迁移保留页级位置并重建 v2 索引。

在任意本地账号先执行已有的存储测试，测试会自行创建临时目录并使用可入库的 v1 JSON 夹具验证书库、书签、阅读位置、设置及重复导入。

```sh
cargo test -p chimera-store --test store v1_import_uses_swift_formats_and_can_be_repeated
```

在独立 macOS 测试账号或虚拟机验收默认路径与 Cask 替换。可先用 v1 打开下例复制出的 A 层样本，添加书签、翻页和调整设置，退出后升级稳定 Cask。也可在测试账号从仓库根目录用以下命令准备小型模拟数据，由当前用户将其临时放到测试账号默认路径。

```sh
scratch="$(mktemp -d)"
legacy="$scratch/home/Library/Application Support/Chimera"
mkdir -p "$legacy"
cp fixtures/chm-built/chmcmd/anchors.chm "$scratch/anchors.chm"
cp crates/chimera-store/tests/fixtures/v1/Settings.json "$legacy/Settings.json"
node -e 'const path = process.argv[1]; process.stdout.write(JSON.stringify({recents: [path], books: {[path]: {lastPath: "/index.htm", scrollPositions: {}}}}))' \
  "$scratch/anchors.chm" > "$legacy/ReadingState.json"
# 在独立测试账号执行。若默认位置已存在，请使用另一测试账号。
test ! -e "$HOME/Library/Application Support/Chimera" &&
  cp -R "$legacy" "$HOME/Library/Application Support/Chimera"
```

以该账号启动 v2 并在引导中确认导入。检查以下结果。

- 模拟数据应显示英文界面、深色外观、正文 19 px。已有的 v2 偏好优先。
- 用 v1 实际生成数据时还应核对书签、页级阅读位置和首次打开书后的目录展开状态。
- 修改 v2 字号，收起目录分支，保留一个已收藏页面。在设置中再次导入。确认字号和展开状态保持不变，页面工具栏仍显示“移除书签”，书签数量没有增加。
- 新 SQLite 数据写入 v2 目录，v1 JSON 保留。调试包的状态目录为 `~/Library/Application Support/io.github.rene.chimera.debug/`。
