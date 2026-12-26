# Chimera 主界面（app/ui）

React + TypeScript + Vite，Tailwind v4（`src/design/tokens.css` + `theme.css`，与 `tailwind-preset.ts` 等价），
Radix UI、TanStack Virtual、cmdk、Zustand、i18next。规格见 `docs/DESIGN.md`，原型见 `docs/design/prototype/`。

```sh
pnpm --filter @chimera/ui build      # 生成 dist/，Tauri 嵌入它（tauri.conf.json frontendDist）
pnpm --filter @chimera/ui test       # Vitest，再构建 bridge 与 ui，跑 Playwright（Chromium、WebKit）
pnpm --filter @chimera/ui lint       # oxlint
pnpm --filter @chimera/ui typecheck
```

先 `pnpm --filter @chimera/bridge exec playwright install chromium webkit`（与 bridge 共用同一版本的浏览器）。

**在应用中运行**：在仓库根目录执行 `pnpm build && cargo run -p chimera-app`；调试构建也可以在 `app/src-tauri` 用 `cargo tauri dev`
（只接受与 devUrl 完全一致的 origin）。屏幕锁定时的开发走查见 `src/dev/walkthrough.ts`（`VITE_CHIMERA_WALKTHROUGH=1`）。

## 桌面阅读

- 侧栏“关键词”来自 CHM 的 `.hhk`。全文搜索使用独立的本地索引，打开书时开始预建。目录按 `.hhc` 的 `ImageNumber` 绘制内置图标，保留作者指定的问号纸张等标记。
- macOS 顶栏与系统窗口按钮共用一行。设置使用独立窗口，侧栏上部给原生按钮留出空间。其他桌面平台在主窗口内打开设置，右上角关闭。
- 普通跨文档导航先关闭旧端口并禁用交互，新页完成首轮配色、定位和绘制后再显示。前台标签可保留上一份含 500 个及以上正文元素的文档。前进、后退和引用跳转只复用同一标签、同一会话、地址完全一致的备用文档。重连失败时新建 iframe。切换标签、备用页重载或换书会释放备用页。
- 在桌面同一标签内点击跨页引用，先在独立 iframe 中核对目标路径、查询串和定位回执，成功后才切换正文并写入历史。连续点击以最后一次为准。目标加载或定位失败时重试一次，仍失败则保留原页。普通页面不要求有引用定位回执。
- 待显示的 iframe 排在阅读区外，切换时移入，确保 WebKit 更新滚轮命中区域。历史切换后，焦点从标签或导航按钮回到可交互的正文，输入框和对话框保留焦点。
- 外壳与正文共用 `src/styles/scrollbars.css`。正文通过主题消息获取样式，滑块跟随墨色，WebKit 外层 iframe 的滚动条轨道跟随书页纸色。
- 触控板横滑达到阈值立即前进或后退。外壳消除跨文档的惯性滚轮事件，触摸屏仍在松手时确认。
- macOS 两个窗口串行提交各自的改动，`reading.defaults` 按子字段同步。设置窗口不参与书库、标签和阅读器的启动流程。

## 书库和搜索

- “添加书籍…”只登记文件。“打开 CHM 文件…”同时打开阅读标签。书库行的定位按钮可重新选择原书，文件不可用时会显示文字入口。重新定位使用原书 BookId，选错文件时保持原来的记录。
- 文件选择器和系统关联先按路径打开，再按宿主确认的 BookId 查找阅读位置，在同一会话解析目标。书库、恢复标签、书签和搜索按 ID 打开文件时都传入 `expectedBook`。已保存的位置失效时，只去掉定位和旧查询串，保留书籍身份。
- 同书的打开、移出和重新登记按顺序提交。移出保留阅读数据和已打开的标签。重启只恢复书库中仍可见的书，并使用重新定位后的路径。显式添加或按路径打开可重新登记。
- 精确跳转采用宿主返回的规范路径，目标失效时提示无法打开页面。书已打开时，跨书搜索从目标会话派生新标签。
- 搜索支持本书、章节和书库。章节默认跟随当前顶层章节，点路径后可筛选并固定任意目录节点及其子树。切换标签会重置指定的节点。没有打开标签时直接搜书库。
- “只计页数”使用 `limit: 0`。常规搜索每本书最多返回 200 页，汇总只统计已列页面的 `matches_total`。每页默认列出前三处，展开后最多列出 20 处，分别按各自的 Locator 跳转。页面总数和未列出的命中数单独显示。
- 搜索框中按 ↓ 进入结果，↑ 从首项返回输入框。展开更多命中时只在本次渲染交接一次焦点，随后 Enter 打开当前选中的位置，⌘/Ctrl+Enter 在新标签打开。搜索进行时可取消，修改搜索条件、切换来源会话或改变全库搜索所用的书库会让旧结果失效。

### 书库写入与宿主联调

- 主窗口按 BookId 协调写入。按路径打开、添加和跨书解析在宿主返回前都无法确定实际 BookId，期间会与可能冲突的写入串行。收到写入结果即放行后续操作，读取位置、采集离页位置时仍核对操作次序、实际书籍和规范路径。过期会话只关闭一次。用户主动重加等移出提交后才发起，不补发移出或登记。
- 宿主成功返回即表示登记已提交。界面先按 ID 和规范路径更新可见书与标签快照，再放行排队的写入。即使会话已过期，也要合并登记，关闭会话且不抢焦点或显示成功提示。列表返回后补齐元数据，读取期间确认的改动按 ID 和路径保留，其余书仍采用返回值。启动时暂时读不到列表就保留原快照，读取恢复后再按可见书核验。
- 同窗口联调时暂停第一次移出 P 的请求，从 Q 打开或添加同一本书，再从仍可见的书库行移出或定位到 R。放行后核对三次写入依次为移出、登记 Q、移出或按原书 ID 登记 R。刷新和重启后书应隐藏或位于 R。若末次操作失败，应仍显示 Q 并提示失败。
- 跨窗口、重载及已经进入宿主的请求依赖 WP3.1c 在哈希前记录版本，提交时按实际 BookId 和规范路径复核。按 ID 打开遇到 `not_found` 时先检查本次请求和最新书库。仅当原书仍在原路径且目标是保存的位置时，才允许保留 `expectedBook` 回退默认页。跨书链接始终只由 `resolve_open_book` 解析。
- 联调时在宿主暂停从 Q 打开或添加的请求。让另一个入口先移出已登记在 P 的同一本书，或将其定位到 R，再放行 Q。应返回 `not_found`，不留临时会话，刷新和重启后仍隐藏或位于 R。再检查同路径换书、其他书并行、用户主动重加，以及同路径按 ID 打开多个标签。主窗口内的相同时序由 UI 排队，Q 先完成写入，移出或定位只提交一次。

### 手机主页预载与首次阅读

进入书籍主页时，`open_book` 同时传入 `expectedBook` 和 `recordOpen: false`。重定位后用新路径预载，旧位置失效时只去掉 `locator`。预载会话保留原有阅读时间和位置，首次提交成功前不进入重启快照、最近页面或普通位置写入。

重新定位、原址重新登记和移出都会撤销受影响的预载会话及其在途操作。正式阅读的标签继续保留。重定位过程中点选章节，界面会等待登记结果，核对当前导航来源，再按最新登记打开。刷新书库或登记无关书籍不会重复打开原书。

查看已打开书籍的主页或搜索该书时，操作使用目标书的会话，继续阅读卡和重启快照保留原阅读选择。回到书库时结束临时切换。进入正文或在主页展开到宽屏时，阅读选择才随可见标签变化。恢复文档的首次就绪只建立历史起点，未导航就折回时保留原来的手机页面。

正文可见且页面就绪后，主界面主动采集位置，短页无需滚动。首次 `position_set` 带 `firstReadSession`，成功后只解除对应会话的预载标记，刷新书库并保存标签。每本书串行写入，普通写合并到最后一处可见位置。回到原标签继续阅读时，丢弃其他标签尚未提交的旧普通位置。后台采集只更新各自的历史和快照。

- 仅 `storage` 回滚允许用同一有效会话重试。延迟从 250 毫秒开始，每次增加 250 毫秒，含首次最多尝试五次。若已读到同书其他标签，停止旧重试，再次显示旧标签时才重新采集。终态错误和连续失败耗尽次数后，该会话仍保留预载标记。
- 主动关标签先采集位置，随后最多等待本书写入 1.5 秒。回滚等待中的提交立即再试一次，在途请求此时回滚也最多再试一次。会话撤销、标签已换书或书库路径变化后不重试。
- 重载时通过 `beforeunload` 和 `pagehide` 提前发送待写位置。页面卸载无法等待异步回执，系统强杀还可能不触发这两个事件。只有宿主已完成的事务可以保留，首次位置成功到标签快照提交之间退出时，重启可能只恢复书级位置。

### 触控与原生阅读恢复（WP4.2b）

- 触摸屏（iPad、Android 平板与折叠屏的宽屏外壳）没有悬停。靠 `:hover` 显隐的书库移除、书签编辑与删除、标签关闭按钮和悬停提示只写在 `@media (hover: hover) and (pointer: fine)` 中，触摸设备上按钮始终可见、首次点按直达。`src/styles/hover.test.ts` 静态检查这条规则，`tests/e2e/touch.spec.ts` 分别以触摸和鼠标验证。
- 手机页末卡片只在到达页末或键盘焦点（`:focus-visible`）进入时显示。点按后留下的焦点或返回时恢复的焦点不会让卡片停在新页面上。键盘显示卡片时同样登记遮挡区。
- 原生视图失败、意外关闭（渲染进程退出、系统回收）、布局确认超时或轮询失联时，阅读区显示“无法显示书页。”与“重试”，手机同时恢复工具栏。重试清除标签错误，由适配器重新挂载并回到最后记录的位置。宿主预检未通过（`chimeraReaderStartup` 为 `null`）时，本代主窗口不能再启用原生视图：阅读区显示“阅读器未能启动。”与“重新加载”，其他界面在安全区内保留悬浮入口。
- 宽窄切壳只重新测量阅读矩形与遮挡区，不重挂、不重载原生视图。手机横屏的正文、底部标题行在刘海或灵动岛一侧留出安全区。

## 目录

| 路径 | 内容 |
|---|---|
| `src/design/` | WP2.1b 设计令牌与配色方案（本包不修改） |
| `src/bridge/` | 主界面一侧的 bridge 协议：`connection.ts` 握手与端口绑定，`validate.ts` 消息结构校验，`navigation.ts` 授权规则 1–6（纯函数），`keys.ts` 组合键白名单，`rateLimit.ts` 限流 |
| `src/state/` | Zustand 状态与动作：`tabs`、`books`（内容会话与目录/索引缓存）、`layout`、`settings`、`search`、`bookmarks`、`library`、`toc`、`ui`；`actions.ts` 打开书与导航，`contentHost.ts` 处理内容消息（授权规则落地处），`readerHooks.ts` 阅读功能的接入点（另有 `resolveOpenLocator`：打开书时恢复位置） |
| `src/reader/` | 阅读功能（WP2.5），见下文“阅读功能” |
| `src/components/`、`src/shell-wide/` | 共用组件与宽屏外壳（手机外壳在第 4 阶段加入 `src/shell-phone/`） |
| `src/i18n/` | 中文与英文文案（键按位置命名；`i18n.test.ts` 检查两种语言键一致、源码用到的键都存在） |
| `src/dev/walkthrough.ts` | 开发走查：仅在构建时设置 `VITE_CHIMERA_WALKTHROUGH=1` 才打包，在真实应用中自动点击并把结果写入设置键 `dev.walkthrough` |
| `tests/e2e/` | Playwright：浏览器中模拟 IPC，书页用 A 层样本与真实 bridge.js |

## 会话与授权（WP2.4 评审后）

- 每个标签独占一个内容会话：新标签（目录 ⌘/Ctrl+点击、书页请求的新标签、新建书籍首页、命令面板 ⌘↵）经
  `fork_session` 取得同一本书的新会话，凭证不在标签之间复用；标签关闭或换书时关闭它自己的会话（`closeSession`，
  失败时提示）。
- 异步动作（跨书、新标签 fork、外链凭证、klink 查询与选择）完成时用 `bindingCurrent()` 重新核对来源绑定
  （标签、会话、BookId、加载代次、连接实例），过期结果丢弃并关闭为它创建的会话。
- 限流：每个标签各自的预算加窗口级共享预算（`state/limits.ts`）；后台标签不能新开标签、弹出外链或 klink 列表。
- Rust 的 `resolve_page_target` 处理书内链接、路径编码与保留地址。界面按去掉锚点的规范地址判断同一文档，
  保留查询串，精确区分条目大小写。只改锚点时复用现有端口并发送 `reveal`。
- 默认主题、目录、关键词和关联主题链接保留查询串。路径、查询和锚点分别传递，重复键和已有转义保持原样，末尾的 `?` 与无查询分别匹配。
- `ready.query` 报告实际加载的查询串。书页脚本切换同一路径的查询时，历史和快照随之更新，
  旧锚点和待定位请求失效。未报告查询串或路径无法核对时，禁用同文档快捷跳转。

## 阅读功能（WP2.5，`src/reader/`）

`installReader()`（App 挂载时）经 `registerReaderHooks()` 接入外壳；`startReader(raw)` 在读取设置后、处理系统打开请求前运行。

| 文件 | 内容 |
|---|---|
| `history.ts` | 每标签历史（F8）按路径、查询串与锚点区分，导航确认后才移动指针。每项保存离开时的 Locator，换书时清空 |
| `swipe.ts`、`SwipeIndicator.tsx` | bridge `swipe`：负值后退、正值前进，阈值为 140px，触控板达到阈值即翻页，触摸屏松手时确认。该方向无历史时不反馈 |
| `zoom.ts` | ⌘+/⌘-/⌘0 调整正文字号（50–200%）。主界面保存全局 `reading.zoom`，书页转发的按键只改变当前会话的倍率，换书或重启后失效 |
| `theme.ts` | `buildThemePayload()` + 缩放 → bridge `theme`：每次 `ready` 与设置、方案、明暗、系统明暗变化时下发；`.doc` 上的 `--ch-page-*`、`--ch-frame-paper`（iframe 底色跟随书页，“书的原样”为白纸） |
| `tocSync.ts` | C8：激活标签的页面（`entryPath` 还原后与目录项精确比较）高亮；`autoReveal` 时展开祖先（不写回存储） |
| `positions.ts` | F11 按书串行提交前台标签位置，首次阅读立即提交，普通位置按秒节流，切换、关闭或重载时提前写入 |
| `restore.ts` | `session.tabs` 保存文件、BookId、标签类型、Locator 和原始查询串。重启后以 `open_book` 返回的新会话恢复页面，保留空查询与原始转义。失效位置回退到默认页时不带旧查询 |
| `find.ts`、`FindBar.tsx` | F6 支持 ⌘F、Enter/Shift+Enter、⌘G/⌘⇧G 与 Esc。普通换页后重新查找。跳到书签、搜索命中、历史位置或锚点时保留查找词，等用户再次查找才滚动。切换标签或换书立即撤销查询和待发请求 |
| `ReadingPopover.tsx` | Aa 弹层（DESIGN §4.12）：书页配色、字号、行距、字体、行宽、优化排版，“界面配色方案 ›”打开设置 |
| `migrate.ts` | 旧设置键 `bookmarks.notes` → `bookmark_update`，`toc.expanded` → `toc_expansion_set`，成功后清空 |

启动和设置页面不提供 v1 导入。为兼容已写入 v2 的旧设置，`state/v1Settings.ts` 在缺少 v2 对应偏好时读取外观、界面语言、字号、行高和缩放。
字体按衬线与无衬线归类，行宽按原字号换算到最接近的档位。首次打开导入的书时，Rust 将目录索引路径换算成先序序号。

契约接入：目录展开 `toc_expansion_get/set`（`state/toc.ts`，C8 自动展开不写回）；书签备注 `bookmark_update`（`state/bookmarks.ts`，
列表区分加载失败与为空）；ALink `alink_lookup`，`available: false` 或失败时退回关键词索引（`contentHost.showKlink`）；
搜索每页列出前三处命中，其余可展开，超出 20 处时提示（`SearchPanel`）。

## 会话与导航的安全约束（WP2.4 复核后）

- 关闭中的标签（`Tab.closing`）不再接受导航、fork 与跨书结果；关闭完成时按标签此刻持有的会话释放。
- 书页转发的 ⌘T 与书页新标签请求共用敏感预算并带来源绑定；书页发起的请求返回时来源已在后台，新标签在后台打开，
  外链不弹确认框；过期的 fork、跨书结果经 `closeSession` 释放，失败统一提示。
- 主界面决定跨文档导航时同步 `FrameConnection.invalidate()`（递增加载代次），不等设置 src。
- 每次 `ready` 清空选区、滚动、位置与位置去重记录；跨书在原标签替换前先采集位置。
- 搜索结果保存完整上下文（书、会话、查询、范围、章节），查询、精确模式、范围、当前章或来源会话失效时在状态层取消任务并清除（`watchSearchContext`）。
- 书签按书、规范路径和原始查询串精确匹配，操作固定来源标签、会话与加载代次，每个异步边界后复核。查询串与 Locator 单独保存，不写入会话地址。旧书签没有查询串，空查询保留末尾的问号。

## 外壳留给阅读功能的接口（WP2.4）

- `registerReaderHooks()`（`state/readerHooks.ts`）：`onReady`（下发 theme、C8、F11）、`onPosition`、`beforeNavigate`（历史）、
  `onSwipe`、`onFindResult`、`onRevealResult`、`onShortcut`（历史、查找、缩放）、`canGo`；状态变化后调 `notifyReaderChanged()` 刷新工具栏按钮。
- `sendToTab(tabId, message)`、`revealInTab()`、`connectionFor(tabId).requestPosition()`（`state/actions.ts`）。
- `openPage(tabId, { path, fragment, reveal, newTab })`：先采集位置，再按文档身份决定用 `reveal` 定位或加载新文档。
- 目录同步：`setTocCurrent(book, node)`、`revealTocNode(book, node)`（`state/toc.ts`），开关为设置 `autoReveal`。
- 阅读设置：`readingSettings(useSettings.getState())` 与 `effectiveScheme()`、`resolvedMode()`，交给 `buildThemePayload()`。
- **位置持久化（F11）**：位置只经 `recordPosition(tabId, pageLocator)` 进入标签状态（补全 book、去重），每个新位置调用
  一次 `onPosition(tab)`，`tab.position` 即完整 Locator。来源包括书页上报的 `position`、跨文档导航前与关闭标签前
  有时限（150ms）的 `requestPosition`。WP2.5 在 `onPosition` 里节流写入 `position_set`，并在关闭标签时得到最后一次位置。
  切换文档时 `position`/`selection`/`scroll` 会清空。
- 搜索逐处命中、ALink：已接入，见上文“阅读功能”。
