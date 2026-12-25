# Vundabar Web Shell — Material Design 3 设计 / 尺寸复核

- **日期：** 2026-12-24（America/Recife）
- **基线：** `db5b863`（Before = 本分支 web/** 改动前的 `web/`）；After = 当前 `web/**` + `server/target/debug/vundabar-server`（22:47 构建，内嵌最新 `web/`）
- **测量工具：** headless Chromium 154（CDP）/ Node 24 / 真实 `vundabar-server` + fixtures/audit seed
- **产物：** `.nix-state/design-review/`（Before/After 截图、`metrics.json`、全量 audit `summary.json`）
- **结论：** 修复 4 项 P1 + 9 项 P2 + 若干 P3；全量 visual audit **10,190 checks / 0 failed / 0 skipped**（284 matrix runs + 166 interaction runs）；Before/After 各 142 次真实页面加载测量，0 页面错误、0 文档横向溢出、0 导航/按钮/标签截断（除有意省略的卡片副标题与路径单元格）。残留项见 §7。

---

## 1. 方法与证据

### 1.1 实测环境与手段

| 项 | 内容 |
| :--- | :--- |
| 浏览器 | 真实 headless Chromium `Chrome/154.0.8037.97`（nix dev shell，`--no-sandbox`，CDP） |
| 服务端 | 真实 `vundabar-server` 0.1.0 + `tests/fixtures`（fixture 库、AO3/translation loopback mock、admin/bob/carol、collections、translation job）；全量 audit 与测量都走真实 seed，不使用静态 HTML mock |
| 视口 | `320x568`、`360x800`、`640x360`、`768x1024`、`1280x800`、`1600x900`（与 `tests/visual/audit.config.json` 一致）；测量为 dark 主题（light 由 audit 覆盖对比度与 dark/light 配对） |
| 覆盖 | **39 条路由全部** @ `1280x800` + `360x800`；16 条 `core` 路由追加 `320x568`、`640x360`、`768x1024`、`1600x900`；共 **142 次加载/轮**（Before / After 各一轮）。另用 `details3` 轮补测非 core 的 `read-series`/`read-work-cbz` 在 320/640 下的详情 Hero |
| 测量脚本 | `/tmp/design-review/measure.mjs`（草稿脚本，**未入库**；复用 `scripts/lib/audit-{server,browser,seed,expectations}.mjs` 启动真实服务与浏览器，只读 DOM 测量；副本见 `.nix-state/design-review/measure.mjs`）。未修改 `scripts/**`、`tests/**`、`server/**` |
| 数据产物 | `.nix-state/design-review/{before,after}/metrics.json`、`.nix-state/design-review/after/hero-details-metrics.json`、Before/After PNG（见 §8 截图索引）、`.nix-state/design-review/audit/{summary.json,full-audit.log}` |

每轮测量在真实导航 + 对应路由 readiness 表达式（`scripts/lib/audit-expectations.mjs`）+ 550ms settle + 图片加载等待后，采集：

- **排版**：`h1`、`h2`、`.shelf-title`、`.section-title`、`.page-title`/`.page-subtitle`、正文 `p`、`.btn`、`.chip`、`.tab`、`label`、`table th/td`、`nav-label`、`brand`、eyebrow 的 computed `font-size` / `line-height` / `font-weight` 与 rect；
- **布局**：`header`/`.hero` 的 rect、内部“空带”（header 内可见文本/按钮区间按 y 合并后的最大间隙）、top-level 子块 y/高度、`h1` 首屏 y；
- **壳层**：`#app-bar` 高度、`#global-search-input` 的 rect/clientWidth 与占位符是否放下（`canvas.measureText` + padding）、`#space-switcher`/brand/account 宽度、`#nav-bar`/`#nav-rail`/`#nav-drawer` 每项宽度与标签 `clientWidth`/`scrollWidth`/字体/粗细；
- **触控**：可见 `button`、`.btn`、`.icon-btn`、`.chip`、`.tab`、`.nav-link`、表单控件、卡片链接、`.media-card-favorite`、reader/player 按钮的 `getBoundingClientRect` 最小边；
- **溢出/截断**：`documentElement/body.scrollWidth` 与内部横向滚动器（`.shelf-track`、`.tabs`、`.table-wrap`）；自身含文本且 `scrollWidth > clientWidth` 且 `overflow-x: hidden/clip` 或 `text-overflow: ellipsis` 的元素；
- **组件**：`a.media-card` 海报比例与标题字号、library tile、admin `.admin-stat`、`.table-wrap`、`input/select`、reader HUD（`#reader-*`）、player（`#player-*`）。

### 1.2 局限（如实说明）

- 仅在 **Linux + Chromium 154 + 系统 sans（DejaVu 系，偏宽）** 实测；未在 Firefox/Safari、Android WebView、iOS Safari 真机验证。字体更窄时（Roboto/SF）空间只会更宽松；更宽字体下 320 的导航标签余量会缩小（见 §7）。
- 截图人工观感只覆盖本文列出的 viewport 与关键路由（§8），不是全量 296 张逐张放大审阅；全量 296 张由 audit 重新生成于 `/tmp/design-audit-full/`。
- 200% 文字缩放只在 audit 的 8 条路由 × 3 视口自动验证（72 checks），未覆盖全部 39 路由；其余路由为 CSS 同类规则，未逐页手测。
- 未做屏幕阅读器/键盘全流程人工走查（audit 已有每路由 5 个 Tab stop 的 focus-visible / focus-not-obscured 检查、dialog focus trap/restore、`/` 快捷键、offline、reduced-motion、成员 ACL、reader/player/AO3/admin 交互流）。
- 未测真实移动端 IME、safe-area notch、浏览器地址栏动态高度、触控手势（edge-pull 等由 audit 交互与单元测试覆盖）。
- 设计判断中“官方指南”与“经验法则”已分开标注（§2）。

---

## 2. M3 选型参考：官方指南 vs 生产经验法则

| 主题 | 官方指南 / 标准（M3 规范、WCAG 2.2） | 生产经验法则（本仓库既有实践 + 常见 Web 取舍） | 本次采用/结论 |
| :--- | :--- | :--- | :--- |
| 排版角色 | M3 typescale：body-medium 14/20、body-large 16/24、title-large 22/28、title-medium 16/24、title-small 14/20、label-large 14/20、**label-medium 12/16**、label-small 11/16、headline-small 24/32、headline-medium 28/36、headline-large 32/40 | Web 上正文 14–16px 可读；正文行高 1.4–1.6 比 M3 紧行高更耐读；紧凑导航/表头不应低于 12px；11px 仅用于 badge/overline 等 label-small | 保留 `body` 14/22、正文 16/25.6、`h1` 32/38.4（1280）/24/32（≤360）、shelf 22/28、section 20/28；把**交互标签**统一到 ≥12px：nav bar/rail 12（320 例外 11）、drawer 14、tab/button/chip 14、table th 12、reader byline/pct 12、reader title 16；11px 仅保留 badge/overline/页脚 note 等 label-small 用途 |
| 导航 | M3 navigation bar：3–5 destinations，label-medium 12sp，active 用 secondaryContainer indicator pill + 颜色；nav rail 80dp，label 12sp；drawer label-large 14sp；compact height 可隐藏底栏 | 320px 上 5 个目的地每项仅 64px；DejaVu 12px “Collections”≈65.5px、bold≈74px，物理上放不下；保留 5 个目的地与同一标签优先于强行 12px bold；active 以填充 pill + 颜色 + 图标共同表达（非仅颜色） | 底栏项改为满宽（去掉左右 margin/padding），360+ 用 12px/500（M3 label-medium，active 不再加粗，由 pill + 颜色 + 图标承担非颜色线索）；≤359 降为 11px；rail 同步 12px/500 并把 rail 横向 padding 收到 2px，使 “Translations” 12px=72px 放得进 76px 内容宽；drawer 14px 不变 |
| 触控目标 | WCAG 2.2 AA：≥24×24 或满足间距例外；M3 Android 48dp；`docs/web-shell.md`：主触控 ≥44×44，WCAG 最低 ≥24 | Web 触控舒适区 44px；紧凑工具条可 40px 但需保证间距与可点性；复选框/单选框可用“小图形 + 整行 label 命中区” | 按钮/图标按钮/chip/tab/输入/卡片/导航项均 ≥44（tab 48、底栏 56、rail 64、drawer 48）；把 `.read-tag-chip` 40→44、`.reader-text-btn` 40→44；player 仅在 compact-height（`max-height: 480`，如 640x360）保留 40px 图标/文字按钮（间距充足，audit 最低 24 满足，属有意压缩）；checkbox/radio 20px 图形位于 ≥44px label 行内（`.settings-theme-option`、`.admin-check-row`、`.admin-check--bare`、`.read-check-row`、`.toggle-row` 均 44） |
| 间距/节奏 | 8dp 基准 + 4dp 半步；紧凑起始边距 16dp | 页面块间距 16–20px；卡片/网格 gap 12–16px；表单 44px 行高；不为凑网格牺牲命中区 | 未改既有 4/8 节奏；页面 gap 20px、header→content 20px、shelf 间距 20–28px、网格 gap 12–16px；主内容 padding 16（compact）/24–32（expanded），`--vnd-page-max: 90rem`、settings 780px、正文 68ch 约束保留 |
| 自适应导航 | M3 窗口宽度类别：compact <600、medium 600–840、expanded ≥840（本仓库沿用 600/1024 断点）；compact-height 隐藏底栏 | 640–767（rail 可见）若保留品牌文字 + 图标段控，appbar 会折成两行；Web 顶栏 64px 单行更稳；320 隐藏品牌文字、用纯图标品牌 mark | 保留 3 档导航（compact 底栏/compact-height drawer、medium rail、expanded drawer）；≤359 隐藏 `.brand-text`；600–767 隐藏品牌文字与 switcher 图标、`.app-bar-center{flex:1 1 0}`，使 640/768 顶栏回到单行 67px；360 顶栏仍两行 119px（保留品牌文字 + 完整搜索框） |
| 容器/层级 | 避免巨大浮动圆角外壳、避免卡片内嵌卡片、避免每区描边/阴影；色调表面优先；密集操作屏保持扫视 | 详情 Hero 用 1 张 cover 色调卡片；stats 用轻描边 tonal 卡；同一屏只保留一个主 CTA | 未新增容器/阴影/圆角；移除 Watch Home 重复 CTA 后每屏主操作唯一（Resume/Next Up/New collection 等）；admin 保留紧凑卡，不改视觉语言 |
| 类型与展示 | 卡片/对话框/仪表盘避免 display 级大字；按角色选型而非按尺寸凑 | 详情标题可到 32–40px；列表/设置标题 24–32；admin 24–32；统计数值 19–22；卡片标题 14 | 实测：`h1` 最大 39.68（watch 详情 1280）、32（标准页 1280）、24（360 标准页）、23.08（360 admin）；admin stat value 19–22、label 12；无“仪表盘大标题”或卡片内展示字；dialog title 22；未改 |
| 200% 文字缩放 | WCAG 1.4.4 / 1.4.10：320 CSS px 重排、无二维滚动 | 小屏 + 200% 字号时，图文并排会挤压文字列；用**相对字号的条件**退回堆叠布局比字符级断行更可读 | 移动详情 Hero 的“海报 + 标题/元信息并排、正文/操作占满行”布局通过 **container query `(min-width: 15em)`** 启用：正常 320/360 生效；200% 字号下容器 <15em 自动退回“海报在上、全宽正文”的 flex 堆叠（见 §5.4） |
| 触控/对比度审计 | audit 已覆盖文本 ≥4.5:1、UI 边界 ≥3:1、焦点可见、focus-not-obscured、reduced-motion、offline | audit 的 `minTapTarget: 24` 配置项目前**未被 `audit-checks.mjs` 实际断言**（只检查溢出/对比度/导航数量/focus）；触控尺寸由本次 CDP 测量补足 | 未改 `scripts/lib/audit-*`；建议 qa/lead 决定是否把 §6 的尺寸测量固化为回归检查（见 §7） |

> 说明：M3 当前官网不再把“Expressive”与 Web 组件 API 一一对应；本项目是零构建 Vanilla ES Modules + CSS token 实现，采用 **M3 语义 token + 组件解剖 + 自适应原则**，不声称使用 `@material/web`。以上“官方”仅指 M3 规范/WCAG 文本；“经验法则”是本仓库约定与 Web 生产常见取舍。

---

## 3. Before / After 关键测量表

> Before = 本分支 web 改动前（HEAD `db5b863`）；After = 最终 `web/`。均为真实 Chromium 154 实测；数值为 CSS px。截图见 §8。

### 3.1 `/read/library/:id` — P1 巨空白（数据来自 `read-library-manga`，`read-library-novels` 同构）

| 视口 | header 高 | header 内空带 | `h1` x（viewRoot x） | tabs 顶部 y | 首卡/结果区 y | 结论 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 1280x800 | 312 → **68** | 200 → **0** | 973 → **292**（=292） | 423 → **179** | 572 → **328** | 标题回到左列；首屏可见 4 张卡 |
| 1600x900 | 312 → **68** | 200 → **0** | 1293 → **292**（=292） | 423 → **179** | 572 → **328** | 同上 |
| 768x1024 | 312 → **64** | 204 → **0** | 500 → **104**（=104） | 473 → **171** | 622 → **320** | 首屏完整卡片 |
| 640x360 | 312 → **62** | 206 → **0** | 374 → **104**（=104） | 471 → **169** | 620 → **318** | 首屏出现 tab + sort + 卡片顶部 |
| 360x800 | 312 → **115** | 209 → **12** | 102 → **16**（=16） | 467 → **270** | 668 → **471** | 首屏出现首卡（Before 首卡在 668，超出 800 屏） |
| 320x568 | 312 → **115** | 209 → **12** | 66 → **12**（=12） | 467 → **268** | 668 → **469** | 首卡顶在首屏露出；Before 完全在首屏外 |

根因（已确认）：`.read-library-header` 同时带 `.page-header` 与 `flex-direction: column`，叠加 `.page-header-main { flex: 1 1 16rem }` 后 basis 256px 变成**高度**；`justify-content: space-between` 又把 title 推到顶部、`All libraries` 推到 312px 高的底部，`align-items: flex-end` 把主列推到右侧。修复：`.read-library-header` 不再覆盖布局，只保留 `align-items: flex-end; min-width: 0`（与 `/watch/library/:id` 的 `.page-header` 行向布局一致）。已全库检索 `page-header`：只有该处存在 column 覆盖，其余页面（watch/read lists、settings、account、admin、auth、not-found）均未受影响。

### 3.2 Watch Home / Read Home — 库 tile 与重复 CTA

| 视口 | Watch tile（前 → 后） | Read tile（前 → 后） | Watch header 高 | Watch 首内容 y | 说明 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| 1280x800 | 272×190 → **228×74** | 221/213×74 → **228×74** | 68 → 68 | 179 → 179 | Watch/Read 同规格紧凑行式 tile（52×52 art、15/20 600 名称、12/16 元信息、min-height 72/74） |
| 1600x900 | 272×190 → **228×74** | 221/213×74 → **228×74** | 68 → 68 | 179 → 179 | index 网格：Watch 227×170 → **311×84**，Read 311×84（统一 `minmax(16rem,1fr)`、min-height 84） |
| 768x1024 | 200×158 → **228×74** | 221/213×74 → **228×74** | 88 → **64** | 249 → **171** | 去掉 CTA 后 header 只剩标题/副标题 |
| 640x360 | 192×155 → **228×74** | 221/213×74 → **228×74** | 118 → **62** | 277 → **169** | 叠加 appbar 单行化，共上移 108px |
| 360x800 | 192×155 → **228×74** | 221/213×74 → **228×74** | 115 → **59** | 270 → **214** | Libraries tile 不再独占一行大块 |
| 320x568 | 192×155 → **228×74** | 221/213×74 → **228×74** | 191 → **83** | 346 → **236** | 首屏从“标题+两个 CTA+大 tile”变为“标题+Libraries tile+Continue Watching 标题+卡片顶” |

- 去掉的重复 CTA：`/watch/home` 头部的 `Libraries`（tonal）与 `Search Watch`（outlined）；`/watch/libraries` 的 `Watch home`（tonal）；`/watch/library/:id` 的 `Search Watch`（outlined），并把 `All libraries` 从 tonal+library 图标改为 text+back 图标，与 `/read/library/:id` 对齐。入口仍可达：sidebar/rail/底栏 `Libraries`、顶栏搜索框、shelf 的 `See all`、库页 `All libraries`。
- 未删任何 audit 依赖选择器/路由：`#watch-home`、`.shelf-title`、`a.media-card`、`a.watch-library-tile`、`#watch-library-tabs`、`#watch-library-title`、`/watch/libraries` 等全部保留。

### 3.3 紧凑/中等壳层 — 顶栏与底栏

| 指标 | 320x568 | 360x800 | 640x360 | 768x1024 | 1280x800 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `#app-bar` 高度 | 119 → **117** | 119 → 119 | 119 → **67** | 121 → **67** | 67 → 67 |
| 品牌文字可见 | 是（86px）→ **否（仅 mark）** | 是 → 是 | 是 → **否（仅 mark）** | 是 → 是 | 是 → 是 |
| `#space-switcher` 宽 | 124 → **106** | 124 → 124 | 195 → **147**（隐藏图标） | 195 → 195 | 195 → 195 |
| 顶栏搜索输入宽 | 124 → **144** | 156 → 156 | 213 → 207 | 258 → **194** | 432 → 432 |
| 占位符 “Search Watch” 文本宽 / 可用内容宽 | 96 / 94（**截断**）→ 96 / **112（完整）** | 96 / 124（完整） | 96 / 175（完整） | 96 / 162（完整） | 96 / 400（完整） |
| account 行位置 | 第 1 行 | 第 1 行 | 第 2 行 → **第 1 行** | 第 2 行（孤立）→ **第 1 行** | 第 1 行 |
| 底栏 “Collections” 标签（内容宽 / 文本宽） | 54 / 60（**截断**）；active 68 → **64 / 60（完整，11px/500）** | 60 / 60（normal）；active 62 / 68（**截断**）→ **66 / 66（完整，12px/500）** | rail：68 / 60（11px）→ **76 / 66（12px）** | rail：68 / 60 → **76 / 66** | drawer 14px 不变 |
| rail “Translations”（Read） | — | — | 68 / 72（12px 会截断）→ **76 / 72（完整）** | 同左 | drawer 14px 完整 |
| 底栏/rail 标签字号 | 11px（原 10px 截断） | 12px（原 11px） | rail 12px（原 11px） | rail 12px | drawer 14px |

- 根因：底栏 `.nav-link` 原来 `margin: 4px 2px; padding: 4px 2px`，320 时内容宽仅 54px；且 `.nav-link[aria-current]` 把 active 加粗到 600（“Collections” 68px），连 360（内容 62px）也会截断。修复：底栏项满宽（`padding:0` on `.nav-bar` + `margin:4px 0; padding:4px 0`），标签 12px/500（active 由 indicator pill + 颜色 + 图标表达），≤359 降 11px；rail 横向 padding 收到 2px、链接 padding-inline 0，使内容宽 76px 容纳 12px “Translations” 72px。
- 768 顶栏原为 brand+switcher+search 占满第 1 行、avatar 单独掉到第 2 行（appbar 121px）；640 顶栏两行（brand+avatar / switcher+search）。修复：≥600 `.app-bar-center{flex:1 1 0}`；600–767 隐藏品牌文字与 switcher 图标，使 640/768 单行 67px；≥768 恢复品牌文字与 switcher 图标。1280/1600 搜索宽度保持 432px。
- 320 搜索占位符：品牌文字隐藏（lead 建议）+ switcher 压到 106px + 搜索框 `padding-inline: 0.5rem`，输入宽 124→144，占位符 96px 完整落入 112px 内容宽。`#global-search-input` 在 320/360 仍可见、`/` 快捷键与 `#global-search-form` 行为不变（audit shortcut 6/6 通过）。

### 3.4 移动 / compact-height 详情 Hero（watch item/series、read work/series）

Before：`≤599` 时 Hero 为 flex 行，但 body 的 `flex-basis`（15–18rem）放不下 → 海报独占一行、右侧约 160px 空带；`read-hero` 的 `align-items: stretch` 还会把 2:3 海报拉伸到正文高度（1280 下 200×348，比例 0.58）。After：`≤599` 用“海报 + eyebrow/title/meta 并排（前 3 行），overview/badges/tags/actions 占满整行”的 grid；`600–767` 且高度 ≤479 用同一 grid（compact-height）；启用条件为 container query `min-width: 15em`，200% 字号自动退回堆叠。

| 路由 / 视口 | h1 首屏 y（前 → 后） | Hero 高（前 → 后） | 海报（前 → 后） | 后续首块 y（前 → 后） |
| :--- | :--- | :--- | :--- | :--- |
| `watch-item` 320x568 | 394 → **260** | 910 → **832** | 104×156（独占行）→ **80×120（0.67）** | — |
| `watch-item` 360x800 | 415 → **260** | 906 → **777** | 104×156 → **90×135** | — |
| `watch-item` 640x360 | 276 → **223** | 781 → **604** | 128×192 → **104×156** | — |
| `watch-item` 768/1280 | 305→251 / 302→302 | 611→611 / 526→526 | 154×230 / 168×252（2:3） | — |
| `watch-series` 320x568 | 394 → **263** | 565 → **470** | 80×120 | Episodes 720 → **623** |
| `watch-series` 360x800 | 415 → **268** | 590 → **485** | 90×135 | Episodes 745 → **640**（首屏可见） |
| `watch-series` 640x360 | 276 → **245** | 460 → **422** | 104×156 | Episodes 619 → **529** |
| `read-work-epub` 320x568 | 398 → **258** | 754 → **606** | 108.8×163（独占行）→ **80×120** | — |
| `read-work-epub` 360x800 | 415 → **260** | 746 → **582** | → **90×135** | — |
| `read-work-epub` 640x360 | 234 → **187** | 569 → **450** | → **104×156** | — |
| `read-work-epub` 1280x800 | 150 → 150 | 390 → 390 | 200×348（0.58，被拉伸）→ **200×300（0.67）** | — |
| `read-series` 320x568 | （Before 未测 320） | — → **210** | → 80×120 | works 363 |
| `read-series` 360x800 | 369 → **193** | 374 → **225** | → 90×135 | works 529 → **380** |
| `read-series` 640x360 | — → 155 | — → 254 | → 104×156 | works 361 |
| `read-series` 1280x800 | 140 → 140 | 342 → 342 | 200×300（2:3） | works 453 → 453 |

- 320 首屏（可见区 0–503，底栏 503–568）：`read-work-epub` Before 只能看到海报 + eyebrow（h1 在 398），After 可见 eyebrow、h1（258）、meta、overview 与 Resume/Liked 顶部；`watch-series` Before 首屏只到海报/标题，After 可见标题、meta、overview 与主 CTA 顶部。Actions 在 320 仍可能需微滚动（内容较多，属正常滚动，不是异常空带）。
- 200% 字号回归：最初直接用 `@media (max-width:599px)` 的 grid，audit 抓到 `zoom:read-work-epub @320` 在 200% 下 `docScrollWidth=323`（`a.read-pill.read-pill--link` 溢出 3px，因为 5rem 海报列随根字号变成 160px，正文列只剩 22px）。改为 **container query**：`.read-detail/.read-series/.watch-hero { container-type: inline-size }`（仅 ≤599），`@container (min-width: 15em)` 才启用并排 grid；200% 下容器 <15em，退回 flex 堆叠（海报 160×240 在上、正文全宽 206），`docScrollWidth=320`，Hero 高 2304（此前 4699），无溢出。正常 320 下 296px/16px=18.5em ≥15em，仍为并排 grid（实测 320 正常 `docSW=320`、hero 606、h1 y=258）。zoom-only audit 404/404 通过，全量 audit 72/72 zoom checks 通过。

### 3.5 Header / 列表页一致性

| 路由 | 1280 header 高 | 360 header 高 | 320 header 高 | 首块 y 360（前→后） | 变更 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `watch-library` | 90 → **68** | 137 → **115** | 189 → **115** | 292 → **270**（320：344 → **268**） | 去 `Libraries /` eyebrow；去 `Search Watch`；`All libraries` 改 text+back，与 Read 对齐 |
| `watch-libraries` | 68 → 68 | 139 → **83** | — | 294 → **238** | 去 `Watch home` 按钮（与 Read libraries 对齐；Home 在导航） |
| `watch-collections` | 90 → **68** | 161 → **139** | — | 316 → **294** | 去 `WATCH` eyebrow；`+ New collection` 保留 |
| `watch-collection` | 90 → **68** | 137 → **115** | — | 292 → **270** | 去 eyebrow；`Collections` 返回链接进 `.page-actions`（与 Read 一致） |
| `watch-likes` / `watch-history` | 90 → **68** | 105 → **83** | — | 260 → **238** | 去 `WATCH` eyebrow（与 Read likes/history 对齐） |
| `read-collections` / `read-collection` / `read-likes` / `read-history` | 68 / 68 / 68 / 68 | 139 / 115 / 83 / 83 | — | 不变 | 仅统一返回图标为 `back`（原 `chevron-left`） |
| `read-libraries` 标题 | “Read Libraries” → **“Libraries”**（`document.title` 同步） | — | — | — | 与 Watch “Libraries” 一致；仅改文案，链接/筛选不变 |
| `settings` / `account` 头部（1280） | h1 (380,103)，副标题 (684/804,117) | — | — | — | 改为 `page-header-main` 包裹：副标题 (380,147) 与标题左对齐；1600 同样 (540,103)/(540,147) |

> 说明：Watch 列表页原有的 eyebrow/breadcrumb 被移除，是本次**产品文案/结构一致性取舍**（Read 从未有这些 eyebrow；`All libraries`/返回链接 + 导航已提供回退路径），如 lead 更偏好保留 breadcrumb，可在 Read 侧补同款并恢复，成本约 5 处 JSX + 每页 20–30px 高度。已记录为可选决策（§7）。

### 3.6 Admin 概览 / 表格 / 设置

| 指标 | Before | After |
| :--- | :--- | :--- |
| `admin-overview` stat 卡 @1280 | 5 列 + 3 列孤儿（183×67） | **4×2（232×67）** |
| `admin-overview` stat 卡 @1600 | 7 列 + 1 列孤儿、标签折行（165×82） | **4×2（297×67），无折行** |
| `admin-overview` stat 卡 @360 | 2 列（159×60） | 2 列（159×60）不变 |
| `admin-overview` stat 卡 @320 | **1 列 × 8 = 784px 长列**（296×98） | **2 列 × 4 行**（144×56 / 144×71，合计 ≈270px） |
| admin 表头 `th` | 11px（覆盖了共享 `.data-table th` 的 12px） | **12px**（与共享表格一致）；td 13px 不变 |
| `read-translations` 审计表 @360 | 内部横向滚动（292→593） | 不变（table-wrap 内部滚动，见 §7 R2） |
| 设置/账户表单控件 | 输入 44 高；320 宽 294、1280 宽 544；标签 14 | 不变；主题单选行 44 高、输入 44 高 |

### 3.7 全局排版 / 触控 / 截断 / 溢出

**排版（after，1280 / 360）：**

| 角色 | 实测 | M3 参考 | 判定 |
| :--- | :--- | :--- | :--- |
| body / `p` | 14px/22；正文段落 15/24（`page-subtitle` 15/24、`hero-overview` 15/23.25、`content-prose` 16/25.6） | body-medium 14/20；body-large 16/24 | 可读；保持既有比例 |
| `h1` 标准页 | 32/38.4（1280）；24/32（360）；admin 32/36.8（1280）、23.08（360） | headline-large 32/40；headline-small 24/32 | 合适 |
| 详情 `h1` | watch 39.68/45.2（1280）、26.4（360）、25.6（320）；read 34.56/39.7（1280）、24（≤360） | headline-medium/large | 合适（仅详情 Hero） |
| `h2` / `.shelf-title` | 22/28；`.section-title` 20/28；read detail/admin `h2` 18/24；AO3 panel 15/22 | title-large 22/28；title-medium 16/24 | 层级精简，可接受 |
| `.btn` / `.chip` / `.tab` | 14/20；14/20；14/20（tab 高 48） | label-large 14/20；title-small 14/20 | 合适 |
| 表单 label / 输入 | label 14；input 16/44h；admin 输入 14–16 | body-large / label-large | 合适 |
| 表格 | td 13/22；th **12/16**（Before 11） | body-small 12 / label-medium 12 | 修正后 ≥12 |
| 导航标签 | bar/rail **12**（320：11）；drawer 14；active weight 500 | label-medium 12；label-large 14 | 修正后基本符合；320 例外见 §7 |
| 阅读器 | `.reader-title` 16/20（原 15）；`.reader-byline` 12/16（原 11）；`.reader-pct` 12/16（原 11）；`.reader-indicator` 13/18 | title-medium 16 / body-small 12 | 修正 |
| breadcrumb/eyebrow | watch eyebrow 12/16 大写；admin eyebrow 12；read-meta-label 11 大写；badge 11 | label-small 11（overline 类） | 保留 11px 作 label-small 用途 |
| 品牌 | title 16/20；tagline 11（<600 隐藏） | — | 保留 |

**触控目标（after，全路由可见控件抽样）：**
- `.btn`：全部 44 高（含 320 下 `Resume · 0:20`、`Mark played`、`Read locally` 等自动换行按钮）；`.icon-btn`/`.icon-button` 44×44；`.media-card-favorite` 44×44；`.chip` 44；`.read-tag-chip` **44**（原 40）；`.tab` 48；`input/select` 44；底栏链接 56+（项宽 64/72）；rail 64；drawer 48；`#reader-*` 图标按钮 44，`#reader-translate-toggle` **80×44**（原 80×40）；player 非紧凑视口全部 44（`#player-back/#player-play/#player-mute/#player-track-picker/#player-stats-toggle/#player-fullscreen` 等），320 下控件换成 3 行仍为 44。
- 例外（有意/已评估）：① player 在 `max-height: 480px`（实测 640x360）图标/文字按钮 44×40、`#player-speed` 68×40——为紧凑高度让出画面；间距 ≥2px，audit 最低 24 满足；② checkbox/radio 视觉 20×20，但命中区为整行 label（`.settings-theme-option` / `.admin-check-row` / `.admin-check--bare` / `.read-check-row` / `.toggle-row` 均 ≥44 高），CDP 以 input 自身 rect 计为 20；③ 内联正文链接未作为触控目标统计（WCAG 内联例外）。

**截断（`scrollWidth > clientWidth` 且 hidden/ellipsis）：**

| 类型 | Before | After | 处理 |
| :--- | :--- | :--- | :--- |
| 底栏 `Collections` | 320 正常 60>54；360 active 68>62（**截断**） | 无（320：60≤64；360：66≤66） | 已修 |
| rail `Translations`（Read） | 12px 若启用会 72>68 | 无（72≤76） | 已修（缩小 rail 横向 padding） |
| 顶栏搜索占位符 | 320 文本 96>94 内容宽（**截断**） | 无（96≤112） | 已修 |
| 卡片副标题 `.media-card-subtitle` | 320/360 多条（如 “Riley Writer · Test Novel · Novel” 189>152） | 仍存在（有意单行 ellipsis） | 保留（P3/有意；标题 2 行 clamp 完整显示） |
| admin 路径 `code.admin-path` | 320：515>160（10rem 省略 + 表格横向滚动） | 仍存在（有意） | 保留（P3/有意；见 §7 R6） |
| 按钮/标签/tab/nav/标题 | — | **0** | — |

**横向溢出**：Before/After 各 142 次加载，`documentElement.scrollWidth` 与 `body.scrollWidth` 均 ≤ viewport（**0 溢出**）。内部横向滚动器（均为有意/标准）：
- `.shelf-track`（Watch Home 600→间隙、Read Home 464/1664；横向卡片架）；
- 库页 tabs：read `#tabs-1` 296/328→363；watch `#watch-library-tabs` 296/328→406；admin `#admin-tabs` 266/298/482→843（M3 scrollable primary tabs；见 §7 R1）；
- `.table-wrap`（admin 表格、`#translation-audit`；WCAG 2.2 数据表允许二维滚动；see §7 R2）；
- 其它（正文、卡片、设置、表单、Hero、reader、player）无内部横向滚动。

### 3.8 Reader / Player / 搜索

| 项 | Before | After |
| :--- | :--- | :--- |
| `watch-search` 输入宽 @360 | **118px**（Search 文字按钮 117 + clear 44 + icon 20） | **195px**（≤599 Search 仅图标 44px，`aria-label="Search"`，标签 span `.btn-label` 视觉隐藏） |
| `watch-search` 输入宽 @1280 | 746 | 746（按钮保留文字 “Search”，117px） |
| `read-search` 输入宽 @360 / 1280 | 328 / 831 | 不变（原本独占一行） |
| Reader HUD 图标按钮 | 44×44 | 44×44；`#reader-next/#reader-prev/#reader-back` 44；文本按钮 80×40 → **80×44** |
| Reader HUD 字号 | title 15 / byline 11 / pct 11 | title **16** / byline **12** / pct **12**；`reader-indicator` 13 |
| Reader 舞台 | 全视口 320×568 / 360×800 / 1280×800 | 不变；320 顶部 HUD 仍单行放下全部按钮（隐藏 `.reader-pct`） |
| Player 控件 | 非紧凑视口 44；640x360 图标/文字 40（`#player-big-play` 56，timeline 36 高）；320 控件换 3 行 44 | 不变（有意 compact-height 40px；P3/见 §7 R7） |
| Player 舞台/timeline | `#player-timeline` 44 高（compact-height 36）、`#player-volume` 独立、`#player-stage` 全屏 | 不变；audit player 5/5 通过 |

---

## 4. 发现清单（P1 / P2 / P3 + 状态）

> 级别定义：**P1** 明显错位/巨空白/截断/溢出/触控过小/字号过小；**P2** 不一致/层级过大/首屏利用差；**P3** 微调/可接受项/低风险观察。证据均为上表实测值。

| ID | 级别 | 发现（Before 证据） | 处理 | 状态 |
| :--- | :--- | :--- | :--- | :--- |
| D1 | P1 | `/read/library/:id` header 312px 高、空带 200–209px、h1 右对齐（1280 x=973）、tabs y=423/467、首卡 y=572/668 | `.read-library-header` 去 column/space-between/align-end 覆盖，恢复行向 page-header | **已修**（§3.1） |
| D2 | P1 | 320 底栏 `Collections` 60>54 截断；active 加粗 68>54；360 active 68>62 也截断 | 底栏项满宽 + 12px/500（≤359 11px）+ 去 active 加粗 | **已修**（§3.3） |
| D3 | P1 | 320 顶栏搜索框 client 122 / 内容宽 94，占位符 96px 截断；品牌+switcher 占比高 | ≤359 隐藏 brand 文本、switcher 106px、搜索 padding 收窄 → 输入 144、内容宽 112；占位符完整 | **已修**（§3.3） |
| D4 | P1 | 768 顶栏 avatar 孤立掉到第 2 行（appbar 121px）；640 顶栏两行 119px | ≥600 `app-bar-center{flex:1 1 0}`；600–767 隐藏 brand 文本 + switcher 图标 → 单行 67px | **已修**（§3.3） |
| D5 | P2 | Watch tile 272×190 / 192×155 vs Read 221×74；index 227×170 vs 311×84 | Watch tile 重做为紧凑行式（52 art、15/12 字、72 高；index 84 高、16rem 网格）；两侧 home tile 统一 228×74 | **已修**（§3.2） |
| D6 | P2 | Watch Home 重复 CTA（Libraries/搜索框已有入口）；`/watch/libraries` 重复 Watch home；`/watch/library` 重复 Search Watch；Watch back 按钮 tonal/library 与 Read text/back 不一致 | 删除重复 CTA；`All libraries` 统一 text+back | **已修**（§3.2/§3.5） |
| D7 | P2 | ≤599 Hero 海报独占一行、右侧 ~160px 空带；320 h1 y=394–415；actions 远在首屏外；`read-hero` stretch 使 1280 海报 200×348（0.58） | 容器查询 `@container (min-width:15em)` 并排 grid + 全宽下块；`align-items:flex-start`；compact-height 同步 grid；200% 退回堆叠 | **已修**（§3.4） |
| D8 | P2 | `watch-search` @360 输入仅 118px（Search 文字按钮占 117px） | ≤599 Search 改 44px 图标按钮 + `aria-label`；输入 195px | **已修**（§3.8） |
| D9 | P2 | Settings/Account 1280/1600 标题与副标题被 `space-between` 拆到两端（h1 x=380，subtitle x=684/804/844） | 包进 `.page-header-main`，副标题回到标题下方（x=380/540, y=147） | **已修**（§3.5） |
| D10 | P2 | admin stats 1280 5+3、1600 7+1 孤儿且标签折行；320 单列 8×98=784px | ≥1200 固定 4 列；≤359 保持 2 列（144×56/71，4 行 ≈270px） | **已修**（§3.6） |
| D11 | P2 | 交互标签/表格/reader 小字号：admin th 11、reader title 15、byline/pct 11、nav rail/bar 11 | th 12、reader title 16、byline/pct 12、bar/rail 12（320 11）；nav active 500 | **已修**（§3.7/§3.8） |
| D12 | P2 | `.read-tag-chip` 40 高、`.reader-text-btn` 40 高，与全站 44 触控尺度不一致 | 均改 44（reader 80×44） | **已修**（§3.7） |
| D13 | P2 | Watch/Read 列表/库页头结构不一致：Watch 有 eyebrow、Read 无；返回图标/按钮变体不同；“Read Libraries” vs “Libraries”；Watch libraries 多 Watch home | 统一为 Read 的简洁 header；Watch 去 eyebrow 与多余 CTA；返回统一 text+`back`；标题统一 “Libraries”；collection 返回链接进 `.page-actions` | **已修**（§3.5；产品文案取舍见 §7 R12） |
| R1 | P3 | 库页 4 个 M3 primary tabs 在 320/360 超出（read 363、watch 406 > 296/328），第 4 个 tab 仅露边；admin 6 tabs 843 需横向滚动 | 保留 M3 可滚动 tabs（无页面溢出，可滑动/键盘可达）；未改文案 | **保留 / 可接受**（如需 360 全显，可缩 `.tab` padding 至 6px 或把 “Genres & Filters”/“Unwatched” 缩短——需产品/文案决策） |
| R2 | P3 | admin 表格、translations 审计表在 320/360 需 `.table-wrap` 内部横向滚动（296→832 等） | 保留（WCAG 2.2 对数据表的二维滚动例外）；未外溢到文档 | **保留 / 可接受** |
| R3 | P3 | admin 头部在 320/360 高 298px（eyebrow+title+subtitle+meta+Back to Media+tabs），320 首屏只显示头部+第一行 stats | 保留（工具页信息密度高；stats 2 列后首屏已能见 2 行 stats）；未折叠 meta/back | **保留 / 可接受** |
| R4 | P3 | 640x360 下 Read rail 7 个目的地（含 AO3/Translations）在 360px 高内纵向滚动（overflow-y auto） | 保留既有断点行为（640 属 medium 宽度显示 rail；audit 通过） | **保留 / 可接受** |
| R5 | P3 | 媒体卡副标题单行 ellipsis（如 “Riley Writer · Test Novel · Novel”）；标题 2 行 clamp 不截断 | 有意（M3 卡片紧凑元信息）；未改 | **保留 / 有意** |
| R6 | P3 | admin 路径单元格 `max-width:10rem` + ellipsis，长路径显示不全（表格可横向滚动） | 有意（避免路径撑爆表格）；未改 | **保留 / 有意** |
| R7 | P3 | player compact-height（640x360）图标/文字按钮 44×40（`#player-speed` 68×40）；其余视口/320 全 44 | 有意（让出 360px 画面高度；间距 2px+，audit 触控最低 24 满足） | **保留 / 需 lead 确认**（若要求 Web 全 44 可去掉该 media rule，控制条会约 +4px） |
| R8 | P3 | 复选框/单选图形 20×20（实测 rect），命中区为 44px 整行 label | 已在 §2/§3.7 说明；不改图形（避免表单变重） | **保留 / 有效命中区 44** |
| R9 | P3 | Watch collection 详情 header 有 Delete collection，Read collection 详情 Delete 仅在列表卡上 | 未动（功能差异，非尺寸问题） | **保留 / 后续产品决策** |
| R10 | P3/决策 | 320 下底栏标签 11px（低于 M3 label-medium 12）；12px 的 “Collections” 在 64px 槽内放不下（DejaVu 65.5px；加粗 74px） | 采用 11px/500 + 满宽 64px；active 由 pill/color/icon 表达 | **保留 / 需 lead 决策**：如严格要求 320 全 12px，需把目的地文案 “Collections” 改为更短词（如 “Lists”）并同步 drawer/rail/页面标题/docs |
| R11 | P3/决策 | 320 与 600–767 隐藏品牌文字（仅 mark；`aria-label="Vundabar home"` 保留）；640–767 隐藏 switcher 图标 | 换取 320 搜索完整 + 640/768 顶栏单行 | **保留 / 需 lead 确认**（若品牌文字必须常显，640–767 顶栏会回到 2 行 / 搜索变窄） |
| R12 | P3/决策 | 移除 Watch 列表/库页 eyebrow（WATCH/LIBRARIES 面包屑）；“Read Libraries” 改名 “Libraries” | 统一两 Space 的 header 结构与标题，320/360 更省高度 | **保留 / 需 lead 确认**（可低成本恢复/镜像到 Read） |
| R13 | P3/工具 | `tests/visual/audit.config.json` 有 `thresholds.minTapTarget: 24`，但 `audit-checks.mjs` 未实际断言触控尺寸；本次测量脚本在 `/tmp`（未入库） | 未改 `scripts/**`/`tests/**`；建议 qa/lead 评估把关键尺寸（nav 标签不截断、header 空带、tile 尺寸、触控 ≥40/44、320 搜索占位符）固化进 audit 或新 `scripts/design-metrics.mjs` | **待 lead/qa 决策** |
| R14 | P3 | 200% zoom 验证仅 audit 的 8 条路由 × 3 视口；Hero 在 200% 下 320/360 走堆叠（容器 <15em），768/1280 保持并排 | 已通过 zoom checks；未逐页手测全部 39 路由 | **未全量验证 / 低风险** |
| R15 | P3 | 320 底栏 11px “Collections” 在 DejaVu 下 60/64（余 4px）；若用户系统字体更宽可能再截断 | 已用满宽 64；可加 `letter-spacing:-0.01em` 或短标签作为兜底 | **观察项** |
| R16 | P3 | 仅 Chromium + DejaVu 系渲染；未验证 Safari/Firefox、真机字体、IME、safe-area、屏幕阅读器 | 未做 | **未验证** |

---

## 5. 逐项修复说明（文件 / 类名 / 行为）

### 5.1 `web/css/read.css`

- `.read-library-header`：移除 `display:flex; flex-direction:column; gap`，改为 `align-items: flex-end; min-width: 0`；`.read-library-header .page-header-main { flex: 1 1 16rem }`。与 `.page-header` 行向布局叠加后标题在左、`All libraries` 在右，tabs 紧随。
- `.read-tag-chip`：`min-height: 40px` → `44px`。
- `.read-home-body .shelf-item > .read-library-tile { width: 14.25rem }`：Home 的 library tile 与 Watch 统一为 228×74，避免 “Manga Fixtures” 在 220px 时被 ellipsis。
- `.read-hero { align-items: flex-start }`：不再把 2:3 海报拉伸到正文高度（1280 下 200×348 → 200×300）。
- `@media (max-width:599px)` + `@container (min-width:15em)`：移动 Hero 两轨 grid（见 §3.4）；`.read-detail, .read-series { container-type: inline-size }` 只在 ≤599 启用。
- `@media (min-width:600px) and (max-height:479px)`：640x360 等 compact-height 也启用同一 Hero grid（不依赖容器查询，纯媒体查询）。
- `.read-hero-main { flex: 1 1 12rem }` 作为 200% 字号/极窄时的堆叠回退。

### 5.2 `web/css/watch.css`

- `.watch-library-tile` 由竖向大卡改为行式紧凑卡：`display:flex; align-items:center; gap:.75rem; min-height:72px; padding:.625rem .75rem`；`.watch-library-tile-media` 52×52；monogram 1rem/700；name 15/20 600 ellipsis；meta 12/16；hover `surface-container-high`；focus-visible 2px primary。`.watch-library-grid` 改 `minmax(16rem,1fr)` + `gap .75rem`，`.watch-library-grid .watch-library-tile { min-height:84px }`；`.watch-home .shelf-item > .watch-library-tile { width: 14.25rem }`。
- Hero：`@media (max-width:599px)` 基础 flex 堆叠（200% 回退）+ `.watch-hero { container-type: inline-size }`；`@container (min-width:15em)` 覆盖为 grid（poster col1 row1/span3；`.watch-hero-body { display:contents }`；前 3 项 col2；`nth-child(n+4)` 占满行）；`@media (min-width:600px) and (max-height:479px)` 同步 grid（640x360）。
- `@media (max-width:599px)` 搜索：`.watch-search-submit .btn-label { display:none }`、`.watch-search-submit { width:44px; padding:0; min-width:44px }`、`.watch-search-field { padding-left:.5rem }`（原先仅在 ≤359 生效且 span 无 `.btn-label` 类）。
- 合并重复的 `@media (max-width:599px)`/`(max-width:359px)` 搜索规则，删除旧 ≤359 重复块。

### 5.3 `web/css/shell.css` / `web/css/layout.css`

- 底栏：`layout.css` `.nav-bar { padding: 0 0 env(safe-area-inset-bottom) }`；`shell.css` `.nav-bar .nav-link { margin: 4px 0; padding: 4px 0; font-size: .75rem }`、`.nav-bar .nav-label { font-size: .75rem }`、active 规则 `.nav-bar .nav-link[aria-current="page"], .nav-bar .nav-link.is-active { font-weight: 500 }`；≤359 标签与链接 11px（移除旧 10px/22px 图标规则）。
- rail：`layout.css` rail `padding-inline: .125rem`；`shell.css` `.nav-rail .nav-link { padding: .375rem 0; font-size: .75rem }`、`.nav-rail .nav-label { font-size: .75rem }`、active 500。
- 顶栏：≤359 `.brand-text{display:none}`、`.space-switcher{gap:0;padding:2px}`、`.space-switch{padding:0 .5rem;font-size:.6875rem}`、`.app-bar-center{gap:.375rem}`、`.search-input{padding-inline:.5rem}`；600–767 `.brand-text{display:none}` + `.space-switch .icon{display:none}`；`layout.css` ≥600 `.app-bar-center { flex: 1 1 0 }`。

### 5.4 `web/css/admin.css` / `web/css/views_shared.css` / `web/css/reader_manga.css`

- `admin.css`：`.admin-shell .admin-table th` 11 → 12px；`@media (min-width:1200px) { .admin-stats { grid-template-columns: repeat(4, minmax(0,1fr)) } }`；≤359 去掉 `admin-stats` 单列与 `admin-stat` 竖排，改为 `gap:.5rem; padding:.5rem`（保留 2 列）。
- `views_shared.css`：≤599 `.hero-poster` 5rem/25vw/7rem、`.hero-body` basis 10rem（与 read/watch 移动 Hero 协同；`.watch-hero-body`/`.read-hero-main` 各自覆盖）。
- `reader_manga.css`：`.reader-title` 15→16；`.reader-byline` 11→12（line-height 16）；`.reader-pct` 11→12；`.reader-text-btn` min-height 40→44。

### 5.5 JS（仅文案/结构，无路由/选择器改名）

| 文件 | 变更 |
| :--- | :--- |
| `web/js/spaces/watch/home.js` | `homeHeader()` 去掉 `page-actions`（Libraries/Search Watch）；`mountLibrariesIndex` 去掉 `Watch home`；删除不再使用的 `icon` 导入 |
| `web/js/spaces/watch/library.js` | header 去掉 eyebrow + `Search Watch`；`All libraries` 改 `btn btn--text` + `icon('back')` |
| `web/js/spaces/watch/lists.js` | `pageHeader({title, subtitle, actions, back})`（与 Read 同构，`back` 用 `icon('back')` + text button）；collections/likes/history 去 eyebrow；collection 详情返回链接进 `.page-actions`（与 Delete 并列）；错误态同样带返回 |
| `web/js/spaces/read/lists.js` | `back` 图标 `chevron-left` → `back` |
| `web/js/spaces/read/library_grid.js` | 索引页 `h1`/`document.title` “Read Libraries” → “Libraries” |
| `web/js/core/settings_shared.js` | `makePage` 的 `h1` + `page-subtitle` 包进 `.page-header-main` |
| `web/js/core/views_account.js` | 同上（Account header） |
| `web/js/spaces/watch/search.js` | `#search-submit` 加 `aria-label="Search"`，文字 span 加 `.btn-label`（供 ≤599 视觉隐藏，保留可访问名） |

未改动：`index.html`、路由表、`#*` 关键 ID、`.shelf-title`/`a.media-card`/`#watch-library-tabs`/`#read-library-tabs`/`#read-library-toolbar`/`#read-library-results`/`#watch-sort`/`#player-*`/`#reader-*`/`#global-search-input`/`#space-switcher`/`#nav-*`、DOM 语义与 ARIA 结构。

---

## 6. 已执行验证

| 检查 | 命令 | 结果 |
| :--- | :--- | :--- |
| JS 语法 | `node --check` 全部改动 JS（15 个文件中 8 个 JS） | **通过** |
| Web 单元测试 | `nix develop .# --command bash -c 'node --test tests/web/*.test.mjs'` | **27 tests / 27 pass / 0 fail** |
| 模块化 | `bash scripts/check-modularity.sh` | **PASS（0 failure / 0 warning）**。**web/** 全部 <800（最大 `web/js/admin/settings.js` 797、`admin_shell.js` 797、`novel.js` 795、`watch/lists.js` 793；CSS 最大 `shell.css` 754、`admin.css` 715）。过程备注：复核期间曾因并行 metadata 队友新增的 `server/crates/vundabar-server/tests/read_metadata_ingest.rs`（833 LOC）短暂 FAIL 1 项，与 `web/**` 无关；最终复跑时对方已拆分，脚本恢复 PASS |
| Server 构建 | `nix develop .# --command bash -c 'cd server && cargo build -p vundabar-server'` | 通过（22:47 构建；`grep -a` 确认内嵌最终 `container-type`/`15em`/`admin-stats gap` CSS）；并在 `/tmp/design-review/snap` 保留 `git archive HEAD server` + 当前 `web/` 的 clean 备份构建（metadata 编辑期间曾用其测量/探针） |
| 全量 visual audit | `nix develop .# --command node scripts/visual-audit.mjs --server-bin "$PWD/server/target/debug/vundabar-server" --artifact-dir /tmp/design-audit-full` | **PASS**：matrix **284/284 runs, 0 failures**；interactions（shortcut 6、dialog 15、theme 4、player 5、reader 9、ao3 4、admin 8、offline 15、zoom 72、reduced-motion 7、members 11）全部 PASS；**checks 10,190 / passed 10,190 / failed 0 / skipped 0**；`summary.json`：`totals.failures=[]`、`totals.skipped=0`、`totals.runs=450`（matrix 284 + interaction 166）、119 个 dark/light 配对；0 console errors / CSP / 4xx-5xx（audit 内建断言）；296 张截图 20,082 KiB；耗时 3m07s。产物：`.nix-state/design-review/audit/summary.json`、`full-audit.log` |
| 200% zoom 定向 | `... visual-audit.mjs --only-interactions --only-groups zoom --artifact-dir /tmp/design-audit-zoom` | **PASS**：404/404 checks（72 zoom checks + 其余交互组预算）；`zoom-200-reflow-read-work-epub` 由 FAIL 转 PASS |
| Before/After 测量 | 142 loads × 2（+ details3 补测）| Before：142/142，0 errors；After：142/142，0 errors；文档横向溢出 0；nav 裁剪 0；截断仅 R5/R6 有意项（24 条，均为 `.media-card-subtitle` 或 `code.admin-path`） |
| 对比度 / 焦点 / 语义 | 全量 audit 内建 | 0 failures（未因本次改动回归）；`/` 快捷键 6/6；dialog focus 15/15；离线 15/15；reduced-motion 7/7；成员 ACL 11/11 |

### 6.1 为什么 audit 检查数从 10,252 → 10,190（−62）

`summary.json` 的 `runs` 仍为 450（matrix 284 + interaction 166），`skipped=0`、`failures=[]`；**没有跳过任何检查**。逐 check-id 对比旧基线 `.nix-state/visual-audit/summary.json`（rev `4fbd740`）与新全量结果，差值 62 项 = 4 个**条件性对比度采样**（`addContrast(..., {allowMissing:true})` 仅在找到对应可见元素时才记一条）：

| 消失的 check id | 数量 | 原因 |
| :--- | :--- | :--- |
| `contrast-button-tonal` | 28 | Watch Home 的 `Libraries` tonal CTA、`/watch/libraries` 的 `Watch home` tonal CTA、`/watch/library` 的 `All libraries` tonal 按钮被移除/改为 text 按钮（watch-home 12 runs + watch-library 12 runs + watch-libraries 4 runs） |
| `contrast-button-outlined` | 12 | Watch Home 的 `Search Watch` outlined CTA 被移除（watch-library 仍有 outlined 的 Sort 按钮，故其采样保留） |
| `contrast-inline-link` | 20 | Watch 列表/库页的 eyebrow 面包屑链接被移除（watch-collections 4 + watch-library 12 + watch-likes 4） |
| `contrast-button-filled` | 2 | `watch-search` @320/@360：compact 下 Search 文字 span 视觉隐藏（`.btn-label{display:none}`），仅保留图标 + `aria-label="Search"`；填充按钮的文本对比采样不再适用；图标沿用 `on-primary`（与之前文字同色），按钮/图标对比未降低 |
| **合计** | **62** | 10,252 − 62 = **10,190**；新增 check id：无 |

其余 check 数量不变（逐 run 对比无新增/无缺失）。旧基线为 `4fbd740`，本次 Before 为 `db5b863`；`contrast-button-filled` 的 2 项完全由 `watch-search` compact 标签隐藏解释，无其它差异。

---

## 7. 残留 / 未验证 / 需 lead 决策

**需 lead/产品决策（非 bug，改动成本低）：**

1. **R10 — 320 底栏 11px**：若要求 320 也严格 12px，需要把目的地文案 “Collections” 缩短（如 “Lists”）并在 drawer/rail/页面标题/文档同步；或接受 11px。当前选择 11px + 满宽 64px + active pill，实测不截断（60/64）。
2. **R11 — 品牌文字在 ≤359 与 600–767 隐藏**：保留 mark + `aria-label="Vundabar home"`；若品牌名必须常显，640–767 顶栏会回到两行或搜索变窄；320 搜索占位符会重新截断。
3. **R12 — Watch eyebrow 移除 / “Read Libraries”→“Libraries”**：如更喜欢面包屑，可在 Read 侧补齐并恢复 Watch；不影响 audit。
4. **R7 — player compact-height 40px**：如坚持 Web 所有触控 ≥44，可去掉 `player.css` `@media (max-height:480px)` 的 `min-height:40px`，代价是紧凑横屏控制条 +4px 高；当前按“紧凑图标按钮可 40px”保留。
5. **R14/工具 — design regression 护栏**：本次测量脚本只在 `/tmp`；建议后续由 qa/lead 决定是否把关键断言（320 nav 标签不裁剪、320 搜索占位符可容纳、read-library header 空带 ≤24px、home tile 尺寸一致、tap target ≥40/44、200% zoom）固化到 `scripts/lib/audit-*` 或新建 `scripts/design-metrics.mjs`。**本次未改 `scripts/**`、`tests/**`**。
6. **check-all 的模块化波动（已恢复）**：复核期间 `check-modularity.sh` 曾因 metadata 队友新增的 `server/crates/vundabar-server/tests/read_metadata_ingest.rs`（833 LOC）失败 1 项，非 web；最终复跑已 PASS。lead 跑最终 `check-all.sh` 时若该文件或其它并行改动再次超限，请以当时输出为准（`web/**` 最大 797 LOC，安全）。

**已知保留 / 观察：**

- R1 库页 4 tabs 在 320/360 横向滚动（M3 scrollable tabs；无页面溢出；第 4 个 tab 露边作为滚动提示）。如希望在 360 全部可见：read 可把 `.tab` padding 缩到 6px（280px 内），watch 需缩到 6px 仍 325px（勉强）或缩文案；320 上 read 6px 可全显（280≤296），watch 仍不行。
- R2 `.table-wrap` 内部横向滚动：admin 各表 + `#translation-audit` @320/360；仅内部滚动，文档不溢出；WCAG 数据表例外。
- R3 admin 头部 298px @320/360；R4 640x360 Read rail 7 项纵向滚动；R6 路径省略；R9 Watch/Read collection 删除入口不一致。
- R15 字体宽度差异：320 “Collections” 11px 实测 60/64px；若用户字体更宽（>64px）可能再截断；可加 `letter-spacing: -0.01em` 或短标签兜底。
- 320 详情页（`watch-item` / `read-work-epub`）Hero 仍高 832 / 606：标题/概览/Resume 已在首屏（h1 y=260/258，Resume 在 320 可见区底部附近），其余 actions 需轻微滚动；这是内容长度与 320 宽度共同决定，非空白 bug。
- `watch-series` @320 的 Episodes 区块 y=623（首屏 568 之下约 55px）；标题/概览/主 CTA 在首屏；360 下 Episodes y=640（首屏 800 内可见）。
- `read-library` @320 首卡 y=469（底栏 503 起），仅露出卡片顶部；sort+Downloaded 两行工具栏占 96px；如需要可进一步压 toolbar（合并为一行图标/短标签），属 P3 优化。

**未验证（诚实声明）：**

- 非 Chromium 浏览器、真机 Android/iOS、系统字体差异、IME 键盘遮挡、safe-area/刘海、动态地址栏高度。
- 屏幕阅读器/键盘全流程人工走查（audit 自动 focus/dialog/快捷键/ACL/offline/zoom 已过，但未人工听读）。
- 全 39 路由的 200% zoom 与 light 主题尺寸（light 只由 audit 做对比度/配对截图；尺寸同 CSS，未单独测量）。
- 截图人工观感仅覆盖 §8 列出的关键组合；其余 296 张全量截图在 `/tmp/design-audit-full/`（原始审计产物目录，未拷贝；如需长期留档可复制）。
- 320 下 admin stats 4 行 ×（56/71）已实测无溢出、标签折行 2 行属于预期（“Watch libraries” 等）；未逐卡核对每个标签文案在 144px 内是否折行（截图确认 Watch libraries 两行）。

---

## 8. 截图与产物索引（`.nix-state/design-review/`，gitignored）

| 内容 | 路径 |
| :--- | :--- |
| Before 指标（142 runs，HEAD 改动前） | `.nix-state/design-review/before/metrics.json` |
| After 指标（142 runs，最终 web） | `.nix-state/design-review/after/metrics.json` |
| Hero 详情补测（`details3`，含 read-series/read-work-cbz 320/640） | `.nix-state/design-review/after/hero-details-metrics.json` |
| 测量脚本副本（草稿，未入库） | `.nix-state/design-review/measure.mjs` |
| 全量 audit summary / 日志 | `.nix-state/design-review/audit/summary.json`、`audit/full-audit.log` |
| Before 截图（40 张，含下表；`admin-overview--1600x900` 取自旧基线 `.nix-state/visual-audit/`） | `.nix-state/design-review/before/*.png` |
| After 截图（45 张，含下表；`admin-overview--1600x900/320` 取自全量 audit 产物） | `.nix-state/design-review/after/*.png` |

关键对比（同名文件分别在 `before/` 与 `after/`）：

- `read-library-manga--1280x800--dark.png`、`read-library-manga--360x800--dark.png`、`read-library-manga--320x568--dark.png`、`read-library-manga--1600x900--dark.png`、`read-library-manga--640x360--dark.png`、`read-library-manga--768x1024--dark.png`
- `watch-home--1280x800--dark.png`、`watch-home--320x568--dark.png`、`watch-home--360x800--dark.png`、`watch-home--640x360--dark.png`、`watch-home--768x1024--dark.png`
- `read-home--1280x800--dark.png`、`read-home--320x568--dark.png`、`watch-libraries--1280x800--dark.png`、`read-libraries--1280x800--dark.png`
- `watch-library--1280x800--dark.png`、`watch-library--360x800--dark.png`、`watch-collections--1280x800--dark.png`、`watch-collections--360x800--dark.png`
- `watch-item--320x568--dark.png`（after 有 / before 无）、`watch-item--360x800--dark.png`、`watch-item--640x360--dark.png`（after）、`watch-item--1280x800--dark.png`
- `watch-series--320x568--dark.png`（after）、`watch-series--640x360--dark.png`（after）、`read-work-epub--320x568--dark.png`、`read-work-epub--360x800--dark.png`、`read-work-epub--640x360--dark.png`（after）、`read-work-epub--1280x800--dark.png`
- `read-series--320x568--dark.png`（after）、`read-series--640x360--dark.png`（after）
- `watch-search--360x800--dark.png`、`settings--1280x800--dark.png`、`settings--360x800--dark.png`、`admin-overview--360x800--dark.png`、`admin-overview--1280x800--dark.png`
- `read-open-epub--1280x800--dark.png`、`read-open-cbz--1280x800--dark.png`、`watch-play--1280x800--dark.png`、`read-ao3--1280x800--dark.png`、`read-translations--1280x800--dark.png`

> `admin-overview--1600x900--dark.png` 的 Before 图取自旧基线 `.nix-state/visual-audit/`（rev `4fbd740`，布局与本次 Before 一致；数值来自 `before/metrics.json`：7+1、165×82），After 图取自本次全量 audit；`admin-overview--320x568` 仅 After（Before 为单列 8×98 长列，见 §3.6 数值）。

### 复现命令

```sh
# 1) 构建内嵌最新 web 的 server（metadata 并行编辑时若遇波动可重试；或使用 /tmp/design-review/snap 的 clean 备份）
nix develop .# --command bash -c 'cd server && cargo build -p vundabar-server'

# 2) 全量 visual audit（独立 artifact dir，避免与 lead 的 .nix-state/visual-audit 锁冲突）
rm -rf /tmp/design-audit-full
nix develop .# --command node scripts/visual-audit.mjs \
  --server-bin "$PWD/server/target/debug/vundabar-server" \
  --artifact-dir /tmp/design-audit-full

# 3) 定向 200% zoom（约 35s）
nix develop .# --command node scripts/visual-audit.mjs \
  --server-bin "$PWD/server/target/debug/vundabar-server" \
  --artifact-dir /tmp/design-audit-zoom --only-interactions --only-groups zoom

# 4) Before/After 尺寸测量（脚本在 /tmp，副本见 .nix-state/design-review/measure.mjs；
#    参数：tag=mode 输出到 /tmp/design-review/<tag>/；all=全部 39 路由 1280+360 且 core 加 320/640/768/1600）
cp .nix-state/design-review/measure.mjs /tmp/design-review/measure.mjs
SERVER_BIN="$PWD/server/target/debug/vundabar-server" \
  nix develop .# --command node /tmp/design-review/measure.mjs after all

# 5) 单元测试 / 语法 / 模块化
nix develop .# --command bash -c 'node --test tests/web/*.test.mjs'
for f in $(git diff --name-only -- 'web/js/**/*.js'); do node --check "$f"; done
bash scripts/check-modularity.sh
```

---

*报告由 design-web 于 2026-12-24 生成；所有数值来自真实 Chromium CDP 测量与全量 audit 输出，未凭截图猜测。*
